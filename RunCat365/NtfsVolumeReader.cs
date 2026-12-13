// Copyright 2026 RunCat365 contributors
//
//    Licensed under the Apache License, Version 2.0 (the "License");
//    you may not use this file except in compliance with the License.
//    You may obtain a copy of the License at
//
//        http://www.apache.org/licenses/LICENSE-2.0
//
//    Unless required by applicable law or agreed to in writing, software
//    distributed under the License is distributed on an "AS IS" BASIS,
//    WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//    See the License for the specific language governing permissions and
//    limitations under the License.

using Microsoft.Win32.SafeHandles;
using System.Buffers.Binary;
using System.ComponentModel;
using System.Runtime.InteropServices;

namespace RunCat365
{
    internal readonly record struct UsnChange(long FileReference, long ParentFileReference, string Name, bool IsDirectory, uint Reason);

    internal sealed class NtfsVolumeReader : IDisposable
    {
        private const uint GENERIC_READ = 0x80000000;
        private const uint FILE_SHARE_READ = 0x1;
        private const uint FILE_SHARE_WRITE = 0x2;
        private const uint FILE_SHARE_DELETE = 0x4;
        private const uint OPEN_EXISTING = 3;
        private const uint FILE_FLAG_BACKUP_SEMANTICS = 0x02000000;
        private const uint FSCTL_QUERY_USN_JOURNAL = 0x000900F4;
        private const uint FSCTL_CREATE_USN_JOURNAL = 0x000900E7;
        private const uint FSCTL_ENUM_USN_DATA = 0x000900B3;
        private const uint FSCTL_READ_USN_JOURNAL = 0x000900BB;
        private const int ERROR_HANDLE_EOF = 38;
        private const int ERROR_JOURNAL_NOT_ACTIVE = 1179;
        private const uint FILE_ATTRIBUTE_DIRECTORY = 0x10;
        private const int BUFFER_SIZE = 1 << 20;
        private const int USN_JOURNAL_DATA_SIZE = 56;
        private const ulong JOURNAL_MAXIMUM_SIZE = 32UL * 1024 * 1024;
        private const ulong JOURNAL_ALLOCATION_DELTA = 8UL * 1024 * 1024;

        internal const uint USN_REASON_FILE_CREATE = 0x00000100;
        internal const uint USN_REASON_FILE_DELETE = 0x00000200;
        internal const uint USN_REASON_RENAME_OLD_NAME = 0x00001000;
        internal const uint USN_REASON_RENAME_NEW_NAME = 0x00002000;

        private readonly SafeFileHandle volumeHandle;
        private readonly byte[] buffer = new byte[BUFFER_SIZE];

        internal string DriveName { get; }

        internal ulong JournalID { get; private set; }

        internal long NextUsn { get; private set; }

        internal long RootFileReference { get; }

        private NtfsVolumeReader(string driveName, SafeFileHandle handle, long rootFileReference)
        {
            DriveName = driveName;
            volumeHandle = handle;
            RootFileReference = rootFileReference;
        }

        internal static NtfsVolumeReader? TryOpen(string driveName)
        {
            var letter = driveName.TrimEnd('\\', ':');
            var handle = CreateFile($@"\\.\{letter}:", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, IntPtr.Zero, OPEN_EXISTING, 0, IntPtr.Zero);
            if (handle.IsInvalid)
            {
                handle.Dispose();
                return null;
            }
            var rootFileReference = GetRootFileReference($@"{letter}:\");
            if (rootFileReference is null)
            {
                handle.Dispose();
                return null;
            }
            var reader = new NtfsVolumeReader($"{letter}:", handle, rootFileReference.Value);
            if (!reader.QueryJournal())
            {
                reader.Dispose();
                return null;
            }
            return reader;
        }

        private static long? GetRootFileReference(string rootPath)
        {
            using var handle = CreateFile(rootPath, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, IntPtr.Zero, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, IntPtr.Zero);
            if (handle.IsInvalid) return null;
            if (!GetFileInformationByHandle(handle, out var information)) return null;
            return (long)(((ulong)information.FileIndexHigh << 32) | information.FileIndexLow);
        }

        private unsafe bool QueryJournal()
        {
            var output = new byte[USN_JOURNAL_DATA_SIZE];
            fixed (byte* outputPointer = output)
            {
                if (!DeviceIoControl(volumeHandle, FSCTL_QUERY_USN_JOURNAL, null, 0, outputPointer, output.Length, out _, IntPtr.Zero))
                {
                    if (Marshal.GetLastWin32Error() != ERROR_JOURNAL_NOT_ACTIVE) return false;
                    if (!CreateJournal()) return false;
                    if (!DeviceIoControl(volumeHandle, FSCTL_QUERY_USN_JOURNAL, null, 0, outputPointer, output.Length, out _, IntPtr.Zero)) return false;
                }
            }
            JournalID = BinaryPrimitives.ReadUInt64LittleEndian(output.AsSpan(0));
            NextUsn = BinaryPrimitives.ReadInt64LittleEndian(output.AsSpan(16));
            return true;
        }

        private unsafe bool CreateJournal()
        {
            Span<byte> input = stackalloc byte[16];
            BinaryPrimitives.WriteUInt64LittleEndian(input, JOURNAL_MAXIMUM_SIZE);
            BinaryPrimitives.WriteUInt64LittleEndian(input[8..], JOURNAL_ALLOCATION_DELTA);
            fixed (byte* inputPointer = input)
            {
                return DeviceIoControl(volumeHandle, FSCTL_CREATE_USN_JOURNAL, inputPointer, input.Length, null, 0, out _, IntPtr.Zero);
            }
        }

        internal unsafe void EnumerateAll(Action<UsnChange> onEntry, CancellationToken cancellationToken)
        {
            Span<byte> input = stackalloc byte[24];
            long startFileReference = 0;
            while (!cancellationToken.IsCancellationRequested)
            {
                BinaryPrimitives.WriteInt64LittleEndian(input, startFileReference);
                BinaryPrimitives.WriteInt64LittleEndian(input[8..], 0);
                BinaryPrimitives.WriteInt64LittleEndian(input[16..], NextUsn);
                int bytesReturned;
                bool succeeded;
                fixed (byte* inputPointer = input)
                fixed (byte* outputPointer = buffer)
                {
                    succeeded = DeviceIoControl(volumeHandle, FSCTL_ENUM_USN_DATA, inputPointer, input.Length, outputPointer, buffer.Length, out bytesReturned, IntPtr.Zero);
                }
                if (!succeeded)
                {
                    var error = Marshal.GetLastWin32Error();
                    if (error == ERROR_HANDLE_EOF) return;
                    throw new Win32Exception(error);
                }
                if (bytesReturned <= 8) return;
                startFileReference = BinaryPrimitives.ReadInt64LittleEndian(buffer);
                ParseRecords(buffer.AsSpan(8, bytesReturned - 8), onEntry);
            }
        }

        internal unsafe List<UsnChange> ReadChanges()
        {
            var changes = new List<UsnChange>();
            Span<byte> input = stackalloc byte[40];
            while (true)
            {
                BinaryPrimitives.WriteInt64LittleEndian(input, NextUsn);
                BinaryPrimitives.WriteUInt32LittleEndian(input[8..], 0xFFFFFFFF);
                BinaryPrimitives.WriteUInt32LittleEndian(input[12..], 0);
                BinaryPrimitives.WriteUInt64LittleEndian(input[16..], 0);
                BinaryPrimitives.WriteUInt64LittleEndian(input[24..], 0);
                BinaryPrimitives.WriteUInt64LittleEndian(input[32..], JournalID);
                int bytesReturned;
                bool succeeded;
                fixed (byte* inputPointer = input)
                fixed (byte* outputPointer = buffer)
                {
                    succeeded = DeviceIoControl(volumeHandle, FSCTL_READ_USN_JOURNAL, inputPointer, input.Length, outputPointer, buffer.Length, out bytesReturned, IntPtr.Zero);
                }
                if (!succeeded) throw new Win32Exception(Marshal.GetLastWin32Error());
                if (bytesReturned < 8) return changes;
                var nextUsn = BinaryPrimitives.ReadInt64LittleEndian(buffer);
                if (bytesReturned == 8 || nextUsn == NextUsn)
                {
                    NextUsn = nextUsn;
                    return changes;
                }
                NextUsn = nextUsn;
                ParseRecords(buffer.AsSpan(8, bytesReturned - 8), changes.Add);
            }
        }

        private static void ParseRecords(ReadOnlySpan<byte> data, Action<UsnChange> onRecord)
        {
            var offset = 0;
            while (offset + 60 <= data.Length)
            {
                var recordLength = BinaryPrimitives.ReadInt32LittleEndian(data[offset..]);
                if (recordLength <= 0 || offset + recordLength > data.Length) return;
                var record = data.Slice(offset, recordLength);
                var majorVersion = BinaryPrimitives.ReadUInt16LittleEndian(record[4..]);
                if (majorVersion == 2)
                {
                    var fileReference = BinaryPrimitives.ReadInt64LittleEndian(record[8..]);
                    var parentFileReference = BinaryPrimitives.ReadInt64LittleEndian(record[16..]);
                    var reason = BinaryPrimitives.ReadUInt32LittleEndian(record[40..]);
                    var attributes = BinaryPrimitives.ReadUInt32LittleEndian(record[52..]);
                    var nameLength = BinaryPrimitives.ReadUInt16LittleEndian(record[56..]);
                    var nameOffset = BinaryPrimitives.ReadUInt16LittleEndian(record[58..]);
                    if (nameOffset + nameLength <= record.Length)
                    {
                        var name = new string(MemoryMarshal.Cast<byte, char>(record.Slice(nameOffset, nameLength)));
                        onRecord(new UsnChange(
                            fileReference,
                            parentFileReference,
                            name,
                            (attributes & FILE_ATTRIBUTE_DIRECTORY) != 0,
                            reason
                        ));
                    }
                }
                offset += recordLength;
            }
        }

        public void Dispose()
        {
            volumeHandle.Dispose();
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct ByHandleFileInformation
        {
            public uint FileAttributes;
            public long CreationTime;
            public long LastAccessTime;
            public long LastWriteTime;
            public uint VolumeSerialNumber;
            public uint FileSizeHigh;
            public uint FileSizeLow;
            public uint NumberOfLinks;
            public uint FileIndexHigh;
            public uint FileIndexLow;
        }

        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        private static extern SafeFileHandle CreateFile(
            string fileName,
            uint desiredAccess,
            uint shareMode,
            IntPtr securityAttributes,
            uint creationDisposition,
            uint flagsAndAttributes,
            IntPtr templateFile
        );

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern unsafe bool DeviceIoControl(
            SafeFileHandle device,
            uint ioControlCode,
            void* inputBuffer,
            int inputBufferSize,
            void* outputBuffer,
            int outputBufferSize,
            out int bytesReturned,
            IntPtr overlapped
        );

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern bool GetFileInformationByHandle(SafeFileHandle file, out ByHandleFileInformation information);
    }
}
