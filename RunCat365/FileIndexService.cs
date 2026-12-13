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

using System.IO.Enumeration;
using System.Security.Principal;

namespace RunCat365
{
    internal enum FileIndexMode
    {
        None,
        NtfsJournal,
        DirectoryScan,
        Mixed,
    }

    internal sealed class FileIndexService : IDisposable
    {
        private const int JOURNAL_POLL_INTERVAL = 1000;
        private const int PROGRESS_REPORT_STEP = 20000;
        private const int MAXIMUM_NTFS_VOLUMES = 15;
        private const long VOLUME_KEY_MASK = 0x07FF_FFFF_FFFF_FFFF;
        private const int VOLUME_KEY_SHIFT = 59;
        private const string CACHE_FILE_NAME = "file_index.bin";
        private const ulong FNV_OFFSET_BASIS = 14695981039346656037UL;
        private const ulong FNV_PRIME = 1099511628211UL;
        private const long SCAN_KEY_FLAG = 1L << 62;

        private readonly string cacheFilePath;
        private readonly Lock serviceLock = new();
        private readonly List<FileSystemWatcher> watchers = [];
        private readonly List<NtfsVolumeReader> journalReaders = [];
        private readonly Dictionary<NtfsVolumeReader, int> journalSlots = [];
        private CancellationTokenSource? buildCancellation;
        private System.Threading.Timer? journalTimer;
        private bool isPollingJournal;
        private bool disposed;

        internal FileIndex? Current { get; private set; }

        internal bool IsBuilding { get; private set; }

        internal int BuildProgress { get; private set; }

        internal FileIndexMode Mode { get; private set; } = FileIndexMode.None;

        internal event Action? IndexChanged;

        internal event Action? StatusChanged;

        internal static bool IsElevated
        {
            get
            {
                using var identity = WindowsIdentity.GetCurrent();
                return new WindowsPrincipal(identity).IsInRole(WindowsBuiltInRole.Administrator);
            }
        }

        internal FileIndexService()
        {
            var directory = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                "RunCat365"
            );
            Directory.CreateDirectory(directory);
            cacheFilePath = Path.Combine(directory, CACHE_FILE_NAME);
        }

        internal void Start()
        {
            Task.Run(() =>
            {
                var cached = FileIndex.Load(cacheFilePath);
                if (cached is not null && Current is null)
                {
                    Current = cached;
                    Mode = FileIndexMode.DirectoryScan;
                    IndexChanged?.Invoke();
                    StatusChanged?.Invoke();
                }
                Rebuild();
            });
        }

        internal void Rebuild()
        {
            CancellationTokenSource cancellation;
            lock (serviceLock)
            {
                if (disposed) return;
                buildCancellation?.Cancel();
                buildCancellation = new CancellationTokenSource();
                cancellation = buildCancellation;
            }
            var thread = new Thread(() => BuildIndex(cancellation.Token))
            {
                IsBackground = true,
                Priority = ThreadPriority.BelowNormal,
                Name = "FileIndexBuilder"
            };
            thread.Start();
        }

        private void BuildIndex(CancellationToken cancellationToken)
        {
            IsBuilding = true;
            BuildProgress = 0;
            StatusChanged?.Invoke();
            var index = new FileIndex();
            var newReaders = new List<NtfsVolumeReader>();
            var newSlots = new Dictionary<NtfsVolumeReader, int>();
            var scannedRoots = new List<string>();
            try
            {
                var drives = DriveInfo.GetDrives()
                    .Where(d => d.IsReady && (d.DriveType == DriveType.Fixed || d.DriveType == DriveType.Removable))
                    .ToList();
                var elevated = IsElevated;
                var slot = 0;
                foreach (var drive in drives)
                {
                    if (cancellationToken.IsCancellationRequested) break;
                    var driveName = drive.Name.TrimEnd('\\');
                    NtfsVolumeReader? reader = null;
                    if (elevated && slot < MAXIMUM_NTFS_VOLUMES && string.Equals(drive.DriveFormat, "NTFS", StringComparison.OrdinalIgnoreCase))
                    {
                        reader = NtfsVolumeReader.TryOpen(driveName);
                    }
                    if (reader is not null)
                    {
                        var volumeSlot = slot++;
                        try
                        {
                            IndexNtfsVolume(index, reader, volumeSlot, cancellationToken);
                            newReaders.Add(reader);
                            newSlots[reader] = volumeSlot;
                            continue;
                        }
                        catch (Exception exception)
                        {
                            Console.WriteLine($"NTFS indexing failed for {driveName}: {exception.Message}");
                            reader.Dispose();
                        }
                    }
                    IndexByDirectoryScan(index, drive.Name, cancellationToken);
                    scannedRoots.Add(drive.Name);
                }

                if (cancellationToken.IsCancellationRequested)
                {
                    foreach (var reader in newReaders) reader.Dispose();
                    return;
                }

                index.GetNameOrder();
                lock (serviceLock)
                {
                    StopLiveUpdates();
                    Current = index;
                    Mode = (newReaders.Count, scannedRoots.Count) switch
                    {
                        ( > 0, 0) => FileIndexMode.NtfsJournal,
                        (0, > 0) => FileIndexMode.DirectoryScan,
                        ( > 0, > 0) => FileIndexMode.Mixed,
                        _ => FileIndexMode.None,
                    };
                    journalReaders.AddRange(newReaders);
                    foreach (var pair in newSlots) journalSlots[pair.Key] = pair.Value;
                    StartLiveUpdates(index, scannedRoots);
                }
                IsBuilding = false;
                IndexChanged?.Invoke();
                StatusChanged?.Invoke();
                SaveCache();
            }
            catch (Exception exception)
            {
                Console.WriteLine($"BuildIndex failed: {exception.Message}");
                foreach (var reader in newReaders) reader.Dispose();
            }
            finally
            {
                IsBuilding = false;
                StatusChanged?.Invoke();
            }
        }

        private void ReportProgress(int count)
        {
            if (count % PROGRESS_REPORT_STEP != 0) return;
            BuildProgress = count;
            StatusChanged?.Invoke();
        }

        private static long ToVolumeKey(long fileReference, int volumeSlot)
        {
            return (fileReference & VOLUME_KEY_MASK) | ((long)(volumeSlot + 1) << VOLUME_KEY_SHIFT);
        }

        private void IndexNtfsVolume(FileIndex index, NtfsVolumeReader reader, int volumeSlot, CancellationToken cancellationToken)
        {
            var rootKey = ToVolumeKey(reader.RootFileReference, volumeSlot);
            index.AddOrUpdate(rootKey, 0, reader.DriveName, true, isRoot: true);
            reader.EnumerateAll(entry =>
            {
                var key = ToVolumeKey(entry.FileReference, volumeSlot);
                if (key == rootKey) return;
                index.AddOrUpdate(key, ToVolumeKey(entry.ParentFileReference, volumeSlot), entry.Name, entry.IsDirectory);
                ReportProgress(index.Count);
            }, cancellationToken);
        }

        internal static long ToPathKey(ReadOnlySpan<char> path)
        {
            path = Path.TrimEndingDirectorySeparator(path);
            var hash = FNV_OFFSET_BASIS;
            foreach (var character in path)
            {
                var normalized = character == '/' ? '\\' : char.ToUpperInvariant(character);
                hash ^= normalized;
                hash *= FNV_PRIME;
            }
            return (long)(hash & 0x3FFF_FFFF_FFFF_FFFF) | SCAN_KEY_FLAG;
        }

        private void IndexByDirectoryScan(FileIndex index, string rootPath, CancellationToken cancellationToken)
        {
            var rootName = Path.TrimEndingDirectorySeparator(rootPath);
            index.AddOrUpdate(ToPathKey(rootName), 0, rootName, true, isRoot: true);
            ScanDirectory(index, rootPath, cancellationToken, true);
        }

        private void ScanDirectory(FileIndex index, string directoryPath, CancellationToken cancellationToken, bool reportProgress)
        {
            var options = new EnumerationOptions
            {
                RecurseSubdirectories = true,
                IgnoreInaccessible = true,
                AttributesToSkip = 0,
                ReturnSpecialDirectories = false,
            };
            var enumerable = new FileSystemEnumerable<int>(
                directoryPath,
                (ref FileSystemEntry entry) =>
                {
                    var key = ToPathKey(Path.Join(entry.Directory, entry.FileName));
                    var parentKey = ToPathKey(entry.Directory);
                    var isDirectory = entry.IsDirectory;
                    return index.AddOrUpdate(
                        key,
                        parentKey,
                        entry.FileName.ToString(),
                        isDirectory,
                        isDirectory ? -1 : entry.Length,
                        entry.LastWriteTimeUtc.UtcTicks
                    );
                },
                options
            )
            {
                ShouldRecursePredicate = (ref FileSystemEntry entry) => (entry.Attributes & FileAttributes.ReparsePoint) == 0
            };
            foreach (var _ in enumerable)
            {
                if (cancellationToken.IsCancellationRequested) return;
                if (reportProgress) ReportProgress(index.Count);
            }
        }

        private void StartLiveUpdates(FileIndex index, List<string> scannedRoots)
        {
            foreach (var root in scannedRoots)
            {
                try
                {
                    var watcher = new FileSystemWatcher(root)
                    {
                        IncludeSubdirectories = true,
                        InternalBufferSize = 64 * 1024,
                        NotifyFilter = NotifyFilters.FileName | NotifyFilters.DirectoryName | NotifyFilters.Size | NotifyFilters.LastWrite,
                    };
                    watcher.Created += (sender, e) => HandleCreated(index, e.FullPath);
                    watcher.Deleted += (sender, e) => HandleDeleted(index, e.FullPath);
                    watcher.Renamed += (sender, e) =>
                    {
                        HandleDeleted(index, e.OldFullPath);
                        HandleCreated(index, e.FullPath);
                    };
                    watcher.Changed += (sender, e) => HandleChanged(index, e.FullPath);
                    watcher.Error += (sender, e) => Rebuild();
                    watcher.EnableRaisingEvents = true;
                    watchers.Add(watcher);
                }
                catch (Exception exception)
                {
                    Console.WriteLine($"FileSystemWatcher failed for {root}: {exception.Message}");
                }
            }
            if (journalReaders.Count > 0)
            {
                journalTimer = new System.Threading.Timer(_ => PollJournals(index), null, JOURNAL_POLL_INTERVAL, JOURNAL_POLL_INTERVAL);
            }
        }

        private void StopLiveUpdates()
        {
            foreach (var watcher in watchers)
            {
                watcher.EnableRaisingEvents = false;
                watcher.Dispose();
            }
            watchers.Clear();
            journalTimer?.Dispose();
            journalTimer = null;
            foreach (var reader in journalReaders) reader.Dispose();
            journalReaders.Clear();
            journalSlots.Clear();
        }

        private void PollJournals(FileIndex index)
        {
            if (isPollingJournal) return;
            isPollingJournal = true;
            try
            {
                List<(NtfsVolumeReader Reader, int Slot)> readers;
                lock (serviceLock)
                {
                    if (!ReferenceEquals(Current, index)) return;
                    readers = journalSlots.Select(pair => (pair.Key, pair.Value)).ToList();
                }
                var changed = false;
                foreach (var (reader, slot) in readers)
                {
                    List<UsnChange> changes;
                    try
                    {
                        changes = reader.ReadChanges();
                    }
                    catch (Exception exception)
                    {
                        Console.WriteLine($"ReadChanges failed for {reader.DriveName}: {exception.Message}");
                        Rebuild();
                        return;
                    }
                    if (changes.Count == 0) continue;
                    changed = true;
                    ApplyJournalChanges(index, changes, slot);
                }
                if (changed) IndexChanged?.Invoke();
            }
            catch (ObjectDisposedException)
            {
            }
            finally
            {
                isPollingJournal = false;
            }
        }

        private static void ApplyJournalChanges(FileIndex index, List<UsnChange> changes, int slot)
        {
            index.Lock.EnterWriteLock();
            try
            {
                foreach (var change in changes)
                {
                    var key = ToVolumeKey(change.FileReference, slot);
                    if ((change.Reason & NtfsVolumeReader.USN_REASON_FILE_DELETE) != 0)
                    {
                        index.MarkDeleted(key);
                    }
                    else if ((change.Reason & (NtfsVolumeReader.USN_REASON_FILE_CREATE | NtfsVolumeReader.USN_REASON_RENAME_NEW_NAME)) != 0)
                    {
                        index.AddOrUpdate(key, ToVolumeKey(change.ParentFileReference, slot), change.Name, change.IsDirectory);
                    }
                    else if ((change.Reason & NtfsVolumeReader.USN_REASON_RENAME_OLD_NAME) == 0 && index.TryGetIndex(key, out var existing))
                    {
                        index.InvalidateMetadata(existing);
                    }
                }
            }
            finally
            {
                index.Lock.ExitWriteLock();
            }
        }

        private void HandleCreated(FileIndex index, string fullPath)
        {
            try
            {
                var information = new FileInfo(fullPath);
                var isDirectory = (information.Attributes & FileAttributes.Directory) != 0;
                var parent = Path.GetDirectoryName(fullPath);
                if (parent is null) return;
                index.Lock.EnterWriteLock();
                try
                {
                    index.AddOrUpdate(
                        ToPathKey(fullPath),
                        ToPathKey(parent),
                        information.Name,
                        isDirectory,
                        isDirectory ? -1 : information.Length,
                        information.LastWriteTimeUtc.Ticks
                    );
                    if (isDirectory && (information.Attributes & FileAttributes.ReparsePoint) == 0)
                    {
                        ScanDirectory(index, fullPath, CancellationToken.None, false);
                    }
                }
                finally
                {
                    index.Lock.ExitWriteLock();
                }
                IndexChanged?.Invoke();
            }
            catch (Exception exception)
            {
                Console.WriteLine($"HandleCreated failed: {exception.Message}");
            }
        }

        private void HandleDeleted(FileIndex index, string fullPath)
        {
            var key = ToPathKey(fullPath);
            index.Lock.EnterWriteLock();
            try
            {
                if (!index.TryGetIndex(key, out var existing)) return;
                if (index.IsDirectory(existing)) index.MarkDescendantsDeleted(key);
                index.MarkDeleted(key);
            }
            finally
            {
                index.Lock.ExitWriteLock();
            }
            IndexChanged?.Invoke();
        }

        private void HandleChanged(FileIndex index, string fullPath)
        {
            try
            {
                var information = new FileInfo(fullPath);
                if (!information.Exists) return;
                index.Lock.EnterWriteLock();
                try
                {
                    if (!index.TryGetIndex(ToPathKey(fullPath), out var existing)) return;
                    index.SetMetadata(existing, information.Length, information.LastWriteTimeUtc);
                }
                finally
                {
                    index.Lock.ExitWriteLock();
                }
            }
            catch (Exception exception)
            {
                Console.WriteLine($"HandleChanged failed: {exception.Message}");
            }
        }

        internal void SaveCache()
        {
            var index = Current;
            if (index is null) return;
            try
            {
                index.Lock.EnterReadLock();
                try
                {
                    index.Save(cacheFilePath);
                }
                finally
                {
                    index.Lock.ExitReadLock();
                }
            }
            catch (Exception exception)
            {
                Console.WriteLine($"SaveCache failed: {exception.Message}");
            }
        }

        public void Dispose()
        {
            lock (serviceLock)
            {
                disposed = true;
                buildCancellation?.Cancel();
                StopLiveUpdates();
            }
        }
    }
}
