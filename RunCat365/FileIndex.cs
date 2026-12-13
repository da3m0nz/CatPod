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

using System.Text;

namespace RunCat365
{
    [Flags]
    internal enum FileEntryFlags : byte
    {
        None = 0,
        Directory = 1,
        Deleted = 2,
        Root = 4,
    }

    internal sealed class FileIndex
    {
        private const int INITIAL_CAPACITY = 1 << 16;
        private const int MAXIMUM_PATH_DEPTH = 512;
        private const long UNKNOWN_SIZE = -1;
        private const long UNKNOWN_TIME = 0;
        private const int CACHE_FORMAT_VERSION = 1;
        private const long FULL_SORT_MINIMUM_INTERVAL = 60000;
        private static readonly byte[] cacheMagic = "RCFI"u8.ToArray();

        private string[] names = new string[INITIAL_CAPACITY];
        private long[] keys = new long[INITIAL_CAPACITY];
        private long[] parentKeys = new long[INITIAL_CAPACITY];
        private FileEntryFlags[] flags = new FileEntryFlags[INITIAL_CAPACITY];
        private long[] sizes = new long[INITIAL_CAPACITY];
        private long[] modifiedTicks = new long[INITIAL_CAPACITY];
        private readonly Dictionary<long, int> keyToIndex = new(INITIAL_CAPACITY);
        private int[] nameOrder = [];
        private int count;
        private int liveCount;
        private bool nameOrderDirty = true;
        private long lastFullSortTicks;
        private readonly Lock nameOrderLock = new();

        internal ReaderWriterLockSlim Lock { get; } = new(LockRecursionPolicy.SupportsRecursion);

        internal int Count => count;

        internal int LiveCount => liveCount;

        internal long Version { get; private set; }

        internal string GetName(int index) => names[index];

        internal bool IsDirectory(int index) => (flags[index] & FileEntryFlags.Directory) != 0;

        internal bool IsDeleted(int index) => (flags[index] & FileEntryFlags.Deleted) != 0;

        internal bool IsRoot(int index) => (flags[index] & FileEntryFlags.Root) != 0;

        internal long GetKey(int index) => keys[index];

        internal bool TryGetIndex(long key, out int index) => keyToIndex.TryGetValue(key, out index);

        internal long GetSize(int index) => sizes[index];

        internal DateTime? GetModified(int index)
        {
            var ticks = modifiedTicks[index];
            return ticks == UNKNOWN_TIME ? null : new DateTime(ticks, DateTimeKind.Utc).ToLocalTime();
        }

        internal bool HasMetadata(int index) => modifiedTicks[index] != UNKNOWN_TIME;

        internal void SetMetadata(int index, long size, DateTime modifiedUtc)
        {
            sizes[index] = size;
            modifiedTicks[index] = modifiedUtc.ToUniversalTime().Ticks;
        }

        internal void InvalidateMetadata(int index)
        {
            sizes[index] = UNKNOWN_SIZE;
            modifiedTicks[index] = UNKNOWN_TIME;
        }

        internal int AddOrUpdate(long key, long parentKey, string name, bool isDirectory, long size = UNKNOWN_SIZE, long modifiedUtcTicks = UNKNOWN_TIME, bool isRoot = false)
        {
            var entryFlags = isDirectory ? FileEntryFlags.Directory : FileEntryFlags.None;
            if (isRoot) entryFlags |= FileEntryFlags.Root;
            if (keyToIndex.TryGetValue(key, out var existing))
            {
                if (IsDeleted(existing)) liveCount++;
                if (!string.Equals(names[existing], name, StringComparison.Ordinal)) nameOrderDirty = true;
                names[existing] = name;
                parentKeys[existing] = parentKey;
                flags[existing] = entryFlags;
                sizes[existing] = size;
                modifiedTicks[existing] = modifiedUtcTicks;
                Version++;
                return existing;
            }
            EnsureCapacity(count + 1);
            var index = count;
            names[index] = name;
            keys[index] = key;
            parentKeys[index] = parentKey;
            flags[index] = entryFlags;
            sizes[index] = size;
            modifiedTicks[index] = modifiedUtcTicks;
            keyToIndex[key] = index;
            count++;
            liveCount++;
            nameOrderDirty = true;
            Version++;
            return index;
        }

        internal void MarkDeleted(long key)
        {
            if (!keyToIndex.TryGetValue(key, out var index)) return;
            if (IsDeleted(index)) return;
            flags[index] |= FileEntryFlags.Deleted;
            liveCount--;
            Version++;
        }

        internal void MarkDescendantsDeleted(long ancestorKey)
        {
            var deletedKeys = new HashSet<long> { ancestorKey };
            bool changed;
            do
            {
                changed = false;
                for (int i = 0; i < count; i++)
                {
                    if (IsDeleted(i)) continue;
                    if (!deletedKeys.Contains(parentKeys[i])) continue;
                    flags[i] |= FileEntryFlags.Deleted;
                    liveCount--;
                    if (IsDirectory(i) && deletedKeys.Add(keys[i])) changed = true;
                }
            } while (changed);
            Version++;
        }

        internal int[] GetNameOrder()
        {
            lock (nameOrderLock)
            {
                var stale = nameOrderDirty && Environment.TickCount64 - lastFullSortTicks > FULL_SORT_MINIMUM_INTERVAL;
                if (stale || nameOrder.Length == 0)
                {
                    SortNameOrder();
                }
                else if (nameOrder.Length < count)
                {
                    var extended = new int[count];
                    nameOrder.CopyTo(extended, 0);
                    for (int i = nameOrder.Length; i < count; i++) extended[i] = i;
                    nameOrder = extended;
                }
                return nameOrder;
            }
        }

        private void SortNameOrder()
        {
            var order = new int[count];
            for (int i = 0; i < count; i++) order[i] = i;
            var localNames = names;
            Array.Sort(order, (left, right) => CompareNames(localNames[left], localNames[right], left, right));
            nameOrder = order;
            nameOrderDirty = false;
            lastFullSortTicks = Environment.TickCount64;
        }

        internal int CompareByName(int left, int right)
        {
            return CompareNames(names[left], names[right], left, right);
        }

        private static int CompareNames(string leftName, string rightName, int left, int right)
        {
            var result = string.Compare(leftName, rightName, StringComparison.OrdinalIgnoreCase);
            return result != 0 ? result : left.CompareTo(right);
        }

        internal string? GetDirectoryPath(int index, Dictionary<long, string>? directoryPathCache = null)
        {
            var parentKey = parentKeys[index];
            if (IsRoot(index)) return "";
            return GetPathOfKey(parentKey, directoryPathCache);
        }

        internal string? GetFullPath(int index, Dictionary<long, string>? directoryPathCache = null)
        {
            if (IsRoot(index)) return names[index] + Path.DirectorySeparatorChar;
            var directory = GetDirectoryPath(index, directoryPathCache);
            if (directory is null) return null;
            return Path.Join(directory, names[index]);
        }

        private string? GetPathOfKey(long key, Dictionary<long, string>? directoryPathCache)
        {
            if (directoryPathCache is not null && directoryPathCache.TryGetValue(key, out var cached)) return cached;
            Span<int> chain = stackalloc int[MAXIMUM_PATH_DEPTH];
            var depth = 0;
            var currentKey = key;
            while (true)
            {
                if (!keyToIndex.TryGetValue(currentKey, out var current)) return null;
                if (IsDeleted(current)) return null;
                if (depth >= MAXIMUM_PATH_DEPTH) return null;
                chain[depth++] = current;
                if (IsRoot(current)) break;
                currentKey = parentKeys[current];
            }
            var builder = new StringBuilder(depth * 16);
            for (int i = depth - 1; i >= 0; i--)
            {
                builder.Append(names[chain[i]]);
                builder.Append(Path.DirectorySeparatorChar);
            }
            if (builder.Length > 3) builder.Length--;
            var path = builder.ToString();
            if (directoryPathCache is not null) directoryPathCache[key] = path;
            return path;
        }

        private void EnsureCapacity(int required)
        {
            if (required <= names.Length) return;
            var newCapacity = Math.Max(required, names.Length * 2);
            Array.Resize(ref names, newCapacity);
            Array.Resize(ref keys, newCapacity);
            Array.Resize(ref parentKeys, newCapacity);
            Array.Resize(ref flags, newCapacity);
            Array.Resize(ref sizes, newCapacity);
            Array.Resize(ref modifiedTicks, newCapacity);
        }

        internal void Save(string filePath)
        {
            var temporaryPath = filePath + ".tmp";
            using (var stream = new FileStream(temporaryPath, FileMode.Create, FileAccess.Write, FileShare.None, 1 << 16))
            using (var writer = new BinaryWriter(stream, Encoding.UTF8))
            {
                writer.Write(cacheMagic);
                writer.Write(CACHE_FORMAT_VERSION);
                var liveIndices = Enumerable.Range(0, count).Where(i => !IsDeleted(i)).ToArray();
                writer.Write(liveIndices.Length);
                foreach (var i in liveIndices)
                {
                    writer.Write(names[i]);
                    writer.Write(keys[i]);
                    writer.Write(parentKeys[i]);
                    writer.Write((byte)flags[i]);
                    writer.Write(sizes[i]);
                    writer.Write(modifiedTicks[i]);
                }
            }
            File.Move(temporaryPath, filePath, true);
        }

        internal static FileIndex? Load(string filePath)
        {
            if (!File.Exists(filePath)) return null;
            try
            {
                using var stream = new FileStream(filePath, FileMode.Open, FileAccess.Read, FileShare.Read, 1 << 16);
                using var reader = new BinaryReader(stream, Encoding.UTF8);
                if (!reader.ReadBytes(cacheMagic.Length).AsSpan().SequenceEqual(cacheMagic)) return null;
                if (reader.ReadInt32() != CACHE_FORMAT_VERSION) return null;
                var entryCount = reader.ReadInt32();
                var index = new FileIndex();
                index.EnsureCapacity(entryCount);
                for (int i = 0; i < entryCount; i++)
                {
                    var name = reader.ReadString();
                    var key = reader.ReadInt64();
                    var parentKey = reader.ReadInt64();
                    var entryFlags = (FileEntryFlags)reader.ReadByte();
                    var size = reader.ReadInt64();
                    var ticks = reader.ReadInt64();
                    index.AddOrUpdate(
                        key,
                        parentKey,
                        name,
                        (entryFlags & FileEntryFlags.Directory) != 0,
                        size,
                        ticks,
                        (entryFlags & FileEntryFlags.Root) != 0
                    );
                }
                return index;
            }
            catch (Exception exception)
            {
                Console.WriteLine($"FileIndex.Load failed: {exception.Message}");
                return null;
            }
        }
    }
}
