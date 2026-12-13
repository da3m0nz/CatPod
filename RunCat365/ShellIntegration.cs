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

using System.Diagnostics;
using System.Runtime.InteropServices;

namespace RunCat365
{
    internal sealed class ShellIconCache : IDisposable
    {
        private const uint SHGFI_ICON = 0x100;
        private const uint SHGFI_SMALLICON = 0x1;
        private const uint SHGFI_USEFILEATTRIBUTES = 0x10;
        private const uint FILE_ATTRIBUTE_DIRECTORY = 0x10;
        private const uint FILE_ATTRIBUTE_NORMAL = 0x80;
        private const string DIRECTORY_KEY = "<directory>";
        private const string DRIVE_KEY_PREFIX = "<drive>";
        private const int MAXIMUM_PER_FILE_ICONS = 2000;
        private static readonly HashSet<string> perFileExtensions = new(StringComparer.OrdinalIgnoreCase) { "exe", "lnk", "ico", "url", "cur", "ani", "msc", "scr" };

        private readonly Dictionary<string, int> imageIndices = new(StringComparer.OrdinalIgnoreCase);
        private int perFileIconCount;

        internal ImageList ImageList { get; }

        internal ShellIconCache(int size)
        {
            ImageList = new ImageList
            {
                ColorDepth = ColorDepth.Depth32Bit,
                ImageSize = new Size(size, size),
            };
        }

        internal int GetImageIndex(string name, string? fullPath, bool isDirectory, bool isRoot)
        {
            string key;
            string lookupPath;
            uint attributes;
            uint lookupFlags = SHGFI_ICON | SHGFI_SMALLICON;
            if (isRoot && fullPath is not null)
            {
                key = DRIVE_KEY_PREFIX + fullPath;
                lookupPath = fullPath;
                attributes = FILE_ATTRIBUTE_DIRECTORY;
            }
            else if (isDirectory)
            {
                key = DIRECTORY_KEY;
                lookupPath = "folder";
                attributes = FILE_ATTRIBUTE_DIRECTORY;
                lookupFlags |= SHGFI_USEFILEATTRIBUTES;
            }
            else
            {
                var extension = Path.GetExtension(name).TrimStart('.');
                if (fullPath is not null && perFileExtensions.Contains(extension) && perFileIconCount < MAXIMUM_PER_FILE_ICONS)
                {
                    key = fullPath;
                    lookupPath = fullPath;
                    attributes = FILE_ATTRIBUTE_NORMAL;
                }
                else
                {
                    key = "." + extension;
                    lookupPath = "file." + extension;
                    attributes = FILE_ATTRIBUTE_NORMAL;
                    lookupFlags |= SHGFI_USEFILEATTRIBUTES;
                }
            }
            if (imageIndices.TryGetValue(key, out var existing)) return existing;
            var information = new ShellFileInformation();
            var result = SHGetFileInfo(lookupPath, attributes, ref information, (uint)Marshal.SizeOf<ShellFileInformation>(), lookupFlags);
            if (result == IntPtr.Zero || information.IconHandle == IntPtr.Zero)
            {
                if (key == fullPath) return GetImageIndex(name, null, isDirectory, false);
                imageIndices[key] = -1;
                return -1;
            }
            try
            {
                using var icon = Icon.FromHandle(information.IconHandle);
                ImageList.Images.Add(icon.ToBitmap());
            }
            finally
            {
                DestroyIcon(information.IconHandle);
            }
            var index = ImageList.Images.Count - 1;
            imageIndices[key] = index;
            if (key == fullPath) perFileIconCount++;
            return index;
        }

        public void Dispose()
        {
            ImageList.Dispose();
        }

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        private struct ShellFileInformation
        {
            public IntPtr IconHandle;
            public int IconIndex;
            public uint Attributes;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)]
            public string DisplayName;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 80)]
            public string TypeName;
        }

        [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
        private static extern IntPtr SHGetFileInfo(string path, uint fileAttributes, ref ShellFileInformation information, uint informationSize, uint flags);

        [DllImport("user32.dll", SetLastError = true)]
        private static extern bool DestroyIcon(IntPtr icon);
    }

    internal static class ShellActions
    {
        private const uint SEE_MASK_INVOKEIDLIST = 0x0000000C;
        private const int SW_SHOW = 5;

        internal static void Open(string path)
        {
            try
            {
                Process.Start(new ProcessStartInfo(path)
                {
                    UseShellExecute = true,
                    WorkingDirectory = Path.GetDirectoryName(path) ?? "",
                });
            }
            catch (Exception exception)
            {
                Console.WriteLine($"Open failed: {exception.Message}");
            }
        }

        internal static void OpenContainingFolder(string path)
        {
            try
            {
                Process.Start(new ProcessStartInfo("explorer.exe", $"/select,\"{path}\"")
                {
                    UseShellExecute = true,
                });
            }
            catch (Exception exception)
            {
                Console.WriteLine($"OpenContainingFolder failed: {exception.Message}");
            }
        }

        internal static void ShowProperties(string path)
        {
            var information = new ShellExecuteInformation
            {
                Size = Marshal.SizeOf<ShellExecuteInformation>(),
                Verb = "properties",
                File = path,
                Show = SW_SHOW,
                Mask = SEE_MASK_INVOKEIDLIST,
            };
            ShellExecuteEx(ref information);
        }

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        private struct ShellExecuteInformation
        {
            public int Size;
            public uint Mask;
            public IntPtr WindowHandle;
            public string? Verb;
            public string? File;
            public string? Parameters;
            public string? Directory;
            public int Show;
            public IntPtr InstanceApplication;
            public IntPtr IDList;
            public string? Class;
            public IntPtr ClassKey;
            public uint HotKey;
            public IntPtr IconOrMonitor;
            public IntPtr Process;
        }

        [DllImport("shell32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        private static extern bool ShellExecuteEx(ref ShellExecuteInformation information);
    }

    internal sealed class GlobalHotkey : NativeWindow, IDisposable
    {
        private const int WM_HOTKEY = 0x0312;
        private const uint MOD_ALT = 0x1;
        private const uint MOD_CONTROL = 0x2;
        private const uint MOD_NOREPEAT = 0x4000;
        private const uint VK_SPACE = 0x20;
        private const int HOTKEY_ID = 0x5243;

        private readonly Action onPressed;

        internal bool IsRegistered { get; }

        internal static string DisplayText => "Ctrl+Alt+Space";

        internal GlobalHotkey(Action onPressed)
        {
            this.onPressed = onPressed;
            CreateHandle(new CreateParams());
            IsRegistered = RegisterHotKey(Handle, HOTKEY_ID, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_SPACE);
        }

        protected override void WndProc(ref Message message)
        {
            if (message.Msg == WM_HOTKEY && message.WParam.ToInt32() == HOTKEY_ID)
            {
                onPressed();
                return;
            }
            base.WndProc(ref message);
        }

        public void Dispose()
        {
            if (IsRegistered) UnregisterHotKey(Handle, HOTKEY_ID);
            DestroyHandle();
        }

        [DllImport("user32.dll", SetLastError = true)]
        private static extern bool RegisterHotKey(IntPtr windowHandle, int id, uint modifiers, uint virtualKey);

        [DllImport("user32.dll", SetLastError = true)]
        private static extern bool UnregisterHotKey(IntPtr windowHandle, int id);
    }
}
