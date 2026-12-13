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

using RunCat365.Properties;
using System.Collections.Specialized;
using System.Text.Json;
using FormsTimer = System.Windows.Forms.Timer;

namespace RunCat365
{
    internal sealed class FileSearchSettings
    {
        public FileSearchOptions Options { get; set; } = new();
        public FileSearchFilter Filter { get; set; } = FileSearchFilter.All;
        public FileSearchSortColumn SortColumn { get; set; } = FileSearchSortColumn.Name;
        public bool Ascending { get; set; } = true;
        public int[]? Bounds { get; set; }
        public int[]? ColumnWidths { get; set; }

        private static string FilePath => Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            "RunCat365",
            "file_search.json"
        );

        internal static FileSearchSettings Load()
        {
            try
            {
                if (File.Exists(FilePath))
                {
                    return JsonSerializer.Deserialize<FileSearchSettings>(File.ReadAllText(FilePath)) ?? new();
                }
            }
            catch (Exception exception)
            {
                Console.WriteLine($"FileSearchSettings.Load failed: {exception.Message}");
            }
            return new();
        }

        internal void Save()
        {
            try
            {
                Directory.CreateDirectory(Path.GetDirectoryName(FilePath)!);
                File.WriteAllText(FilePath, JsonSerializer.Serialize(this));
            }
            catch (Exception exception)
            {
                Console.WriteLine($"FileSearchSettings.Save failed: {exception.Message}");
            }
        }
    }

    internal sealed class FileSearchForm : Form
    {
        private const int SEARCH_DELAY = 60;
        private const int REFRESH_DELAY = 700;
        private const int STATUS_DELAY = 250;

        private readonly FileIndexService indexService;
        private readonly FileSearchSettings settings;
        private readonly TextBox searchBox = new();
        private readonly ComboBox filterBox = new();
        private readonly ListView resultView = new();
        private readonly StatusStrip statusStrip = new();
        private readonly ToolStripStatusLabel resultLabel = new();
        private readonly ToolStripStatusLabel indexLabel = new();
        private readonly ContextMenuStrip itemMenu = new();
        private readonly ShellIconCache iconCache;
        private readonly FormsTimer searchTimer = new() { Interval = SEARCH_DELAY };
        private readonly FormsTimer refreshTimer = new() { Interval = REFRESH_DELAY };
        private readonly FormsTimer statusTimer = new() { Interval = STATUS_DELAY };
        private readonly Dictionary<int, ListViewItem> itemCache = [];
        private CancellationTokenSource? searchCancellation;
        private FileIndex? resultIndex;
        private int[] results = [];
        private bool allowClose;

        internal FileSearchForm(FileIndexService indexService)
        {
            this.indexService = indexService;
            settings = FileSearchSettings.Load();
            iconCache = new ShellIconCache(LogicalToDeviceUnits(16));

            Text = Strings.FileSearch_Title;
            Icon = Icon.ExtractAssociatedIcon(Application.ExecutablePath);
            StartPosition = FormStartPosition.CenterScreen;
            Size = new Size(LogicalToDeviceUnits(980), LogicalToDeviceUnits(620));
            MinimumSize = new Size(LogicalToDeviceUnits(480), LogicalToDeviceUnits(300));
            KeyPreview = true;
            ShowInTaskbar = true;
            ApplySavedBounds();

            var menuStrip = BuildMenuStrip();

            searchBox.PlaceholderText = Strings.FileSearch_Placeholder;
            searchBox.Dock = DockStyle.Fill;
            searchBox.Font = new Font(Font.FontFamily, Font.Size + 2);
            searchBox.TextChanged += (sender, e) => RestartTimer(searchTimer);
            searchBox.KeyDown += SearchBoxKeyDown;

            filterBox.DropDownStyle = ComboBoxStyle.DropDownList;
            filterBox.Dock = DockStyle.Right;
            filterBox.Width = LogicalToDeviceUnits(150);
            foreach (var filter in Enum.GetValues<FileSearchFilter>())
            {
                filterBox.Items.Add(GetFilterName(filter));
            }
            filterBox.SelectedIndex = (int)settings.Filter;
            filterBox.SelectedIndexChanged += (sender, e) =>
            {
                settings.Filter = (FileSearchFilter)filterBox.SelectedIndex;
                RunSearch();
            };

            var topPanel = new Panel
            {
                Dock = DockStyle.Top,
                Height = searchBox.PreferredHeight + LogicalToDeviceUnits(8),
                Padding = new Padding(LogicalToDeviceUnits(4)),
            };
            var filterSpacer = new Panel { Dock = DockStyle.Right, Width = LogicalToDeviceUnits(4) };
            topPanel.Controls.Add(searchBox);
            topPanel.Controls.Add(filterSpacer);
            topPanel.Controls.Add(filterBox);

            resultView.Dock = DockStyle.Fill;
            resultView.View = View.Details;
            resultView.VirtualMode = true;
            resultView.FullRowSelect = true;
            resultView.HideSelection = false;
            resultView.BorderStyle = BorderStyle.None;
            resultView.SmallImageList = iconCache.ImageList;
            resultView.AllowColumnReorder = true;
            var widths = settings.ColumnWidths is { Length: 4 } stored ? stored : [260, 380, 100, 150];
            resultView.Columns.Add(Strings.FileSearch_Column_Name, LogicalToDeviceUnits(widths[0]));
            resultView.Columns.Add(Strings.FileSearch_Column_Path, LogicalToDeviceUnits(widths[1]));
            resultView.Columns.Add(Strings.FileSearch_Column_Size, LogicalToDeviceUnits(widths[2]), HorizontalAlignment.Right);
            resultView.Columns.Add(Strings.FileSearch_Column_DateModified, LogicalToDeviceUnits(widths[3]));
            resultView.RetrieveVirtualItem += RetrieveVirtualItem;
            resultView.ColumnClick += ColumnClick;
            resultView.DoubleClick += (sender, e) => OpenSelection(false);
            resultView.KeyDown += ResultViewKeyDown;
            resultView.ItemDrag += ResultViewItemDrag;
            resultView.ContextMenuStrip = itemMenu;
            itemMenu.Opening += (sender, e) => e.Cancel = resultView.SelectedIndices.Count == 0;
            BuildItemMenu();
            UpdateSortGlyph();

            resultLabel.Spring = true;
            resultLabel.TextAlign = ContentAlignment.MiddleLeft;
            statusStrip.Items.Add(resultLabel);
            statusStrip.Items.Add(indexLabel);
            statusStrip.SizingGrip = true;

            Controls.Add(resultView);
            Controls.Add(topPanel);
            Controls.Add(menuStrip);
            Controls.Add(statusStrip);
            MainMenuStrip = menuStrip;

            searchTimer.Tick += (sender, e) =>
            {
                searchTimer.Stop();
                RunSearch();
            };
            refreshTimer.Tick += (sender, e) =>
            {
                refreshTimer.Stop();
                if (Visible) RunSearch(true);
            };
            statusTimer.Tick += (sender, e) =>
            {
                statusTimer.Stop();
                UpdateIndexStatus();
            };

            indexService.IndexChanged += OnIndexChanged;
            indexService.StatusChanged += OnStatusChanged;
            UpdateIndexStatus();
            RunSearch();
        }

        private MenuStrip BuildMenuStrip()
        {
            var menuStrip = new MenuStrip { Dock = DockStyle.Top };

            var searchMenu = new ToolStripMenuItem(Strings.FileSearch_Menu_Search);
            searchMenu.DropDownItems.Add(CreateOptionItem(Strings.FileSearch_Menu_MatchCase, Keys.Control | Keys.I, () => settings.Options.MatchCase, v => settings.Options.MatchCase = v));
            searchMenu.DropDownItems.Add(CreateOptionItem(Strings.FileSearch_Menu_MatchWholeWord, Keys.Control | Keys.B, () => settings.Options.MatchWholeWord, v => settings.Options.MatchWholeWord = v));
            searchMenu.DropDownItems.Add(CreateOptionItem(Strings.FileSearch_Menu_MatchPath, Keys.Control | Keys.U, () => settings.Options.MatchPath, v => settings.Options.MatchPath = v));
            searchMenu.DropDownItems.Add(CreateOptionItem(Strings.FileSearch_Menu_EnableRegex, Keys.Control | Keys.R, () => settings.Options.EnableRegex, v => settings.Options.EnableRegex = v));

            var indexMenu = new ToolStripMenuItem(Strings.FileSearch_Menu_Index);
            var rebuildItem = new ToolStripMenuItem(Strings.Menu_RebuildFileIndex) { ShortcutKeys = Keys.F5 };
            rebuildItem.Click += (sender, e) => indexService.Rebuild();
            indexMenu.DropDownItems.Add(rebuildItem);
            if (!FileIndexService.IsElevated)
            {
                var elevateItem = new ToolStripMenuItem(Strings.Menu_RestartAsAdministrator);
                elevateItem.Click += (sender, e) => Program.RestartAsAdministrator();
                indexMenu.DropDownItems.Add(elevateItem);
            }

            var helpMenu = new ToolStripMenuItem(Strings.FileSearch_Menu_Help);
            var syntaxItem = new ToolStripMenuItem(Strings.FileSearch_Menu_SearchSyntax) { ShortcutKeys = Keys.F1 };
            syntaxItem.Click += (sender, e) => MessageBox.Show(
                this,
                Strings.FileSearch_SyntaxHelp.Replace("{hotkey}", GlobalHotkey.DisplayText),
                Strings.FileSearch_Menu_SearchSyntax,
                MessageBoxButtons.OK,
                MessageBoxIcon.Information
            );
            helpMenu.DropDownItems.Add(syntaxItem);

            menuStrip.Items.AddRange(searchMenu, indexMenu, helpMenu);
            return menuStrip;
        }

        private ToolStripMenuItem CreateOptionItem(string text, Keys shortcut, Func<bool> getValue, Action<bool> setValue)
        {
            var item = new ToolStripMenuItem(text)
            {
                ShortcutKeys = shortcut,
                Checked = getValue(),
            };
            item.Click += (sender, e) =>
            {
                setValue(!getValue());
                item.Checked = getValue();
                settings.Save();
                RunSearch();
            };
            return item;
        }

        private void BuildItemMenu()
        {
            var openItem = new ToolStripMenuItem(Strings.FileSearch_Action_Open) { ShortcutKeyDisplayString = "Enter" };
            openItem.Font = new Font(openItem.Font, FontStyle.Bold);
            openItem.Click += (sender, e) => OpenSelection(false);
            var openPathItem = new ToolStripMenuItem(Strings.FileSearch_Action_OpenPath) { ShortcutKeyDisplayString = "Ctrl+Enter" };
            openPathItem.Click += (sender, e) => OpenSelection(true);
            var copyPathItem = new ToolStripMenuItem(Strings.FileSearch_Action_CopyFullPath) { ShortcutKeyDisplayString = "Ctrl+Shift+C" };
            copyPathItem.Click += (sender, e) => CopySelection(true);
            var copyNameItem = new ToolStripMenuItem(Strings.FileSearch_Action_CopyName);
            copyNameItem.Click += (sender, e) => CopySelection(false);
            var copyFileItem = new ToolStripMenuItem(Strings.FileSearch_Action_Copy) { ShortcutKeyDisplayString = "Ctrl+C" };
            copyFileItem.Click += (sender, e) => CopyFilesToClipboard();
            var propertiesItem = new ToolStripMenuItem(Strings.FileSearch_Action_Properties) { ShortcutKeyDisplayString = "Alt+Enter" };
            propertiesItem.Click += (sender, e) =>
            {
                var path = GetSelectedPaths().FirstOrDefault();
                if (path is not null) ShellActions.ShowProperties(path);
            };
            itemMenu.Items.AddRange(
                openItem,
                openPathItem,
                new ToolStripSeparator(),
                copyFileItem,
                copyPathItem,
                copyNameItem,
                new ToolStripSeparator(),
                propertiesItem
            );
        }

        private static string GetFilterName(FileSearchFilter filter)
        {
            return filter switch
            {
                FileSearchFilter.Audio => Strings.FileSearch_Filter_Audio,
                FileSearchFilter.Compressed => Strings.FileSearch_Filter_Compressed,
                FileSearchFilter.Document => Strings.FileSearch_Filter_Document,
                FileSearchFilter.Executable => Strings.FileSearch_Filter_Executable,
                FileSearchFilter.Folder => Strings.FileSearch_Filter_Folder,
                FileSearchFilter.Picture => Strings.FileSearch_Filter_Picture,
                FileSearchFilter.Video => Strings.FileSearch_Filter_Video,
                _ => Strings.FileSearch_Filter_All,
            };
        }

        internal void ShowAndFocus()
        {
            if (!Visible) Show();
            if (WindowState == FormWindowState.Minimized) WindowState = FormWindowState.Normal;
            Activate();
            BringToFront();
            searchBox.Focus();
            searchBox.SelectAll();
        }

        internal void CloseForExit()
        {
            allowClose = true;
            Close();
        }

        protected override void OnFormClosing(FormClosingEventArgs e)
        {
            SaveLayout();
            if (!allowClose && e.CloseReason == CloseReason.UserClosing)
            {
                e.Cancel = true;
                Hide();
                return;
            }
            base.OnFormClosing(e);
        }

        protected override void OnFormClosed(FormClosedEventArgs e)
        {
            indexService.IndexChanged -= OnIndexChanged;
            indexService.StatusChanged -= OnStatusChanged;
            searchCancellation?.Cancel();
            searchTimer.Dispose();
            refreshTimer.Dispose();
            statusTimer.Dispose();
            iconCache.Dispose();
            base.OnFormClosed(e);
        }

        private void SaveLayout()
        {
            var bounds = WindowState == FormWindowState.Normal ? Bounds : RestoreBounds;
            settings.Bounds = [bounds.X, bounds.Y, bounds.Width, bounds.Height];
            settings.ColumnWidths = resultView.Columns.Cast<ColumnHeader>().Select(c => (int)Math.Round(c.Width * 96.0 / DeviceDpi)).ToArray();
            settings.Save();
        }

        private void ApplySavedBounds()
        {
            if (settings.Bounds is not { Length: 4 } bounds) return;
            var rectangle = new Rectangle(bounds[0], bounds[1], bounds[2], bounds[3]);
            if (!Screen.AllScreens.Any(s => s.WorkingArea.IntersectsWith(rectangle))) return;
            StartPosition = FormStartPosition.Manual;
            Bounds = rectangle;
        }

        protected override bool ProcessCmdKey(ref Message message, Keys keyData)
        {
            switch (keyData)
            {
                case Keys.Escape:
                    Hide();
                    return true;
                case Keys.Control | Keys.F:
                case Keys.Control | Keys.L:
                    searchBox.Focus();
                    searchBox.SelectAll();
                    return true;
            }
            return base.ProcessCmdKey(ref message, keyData);
        }

        private void SearchBoxKeyDown(object? sender, KeyEventArgs e)
        {
            if (e.KeyCode == Keys.Down || e.KeyCode == Keys.PageDown)
            {
                if (results.Length == 0) return;
                resultView.Focus();
                if (resultView.SelectedIndices.Count == 0) SelectRow(0);
                e.Handled = true;
            }
            else if (e.KeyCode == Keys.Enter)
            {
                if (results.Length == 0) return;
                if (resultView.SelectedIndices.Count == 0) SelectRow(0);
                OpenSelection(e.Control);
                e.Handled = true;
                e.SuppressKeyPress = true;
            }
        }

        private void SelectRow(int row)
        {
            resultView.SelectedIndices.Clear();
            resultView.SelectedIndices.Add(row);
            resultView.FocusedItem = resultView.Items[row];
            resultView.EnsureVisible(row);
        }

        private void ResultViewKeyDown(object? sender, KeyEventArgs e)
        {
            if (e.KeyCode == Keys.Enter && e.Alt)
            {
                var path = GetSelectedPaths().FirstOrDefault();
                if (path is not null) ShellActions.ShowProperties(path);
            }
            else if (e.KeyCode == Keys.Enter)
            {
                OpenSelection(e.Control);
            }
            else if (e.KeyCode == Keys.C && e.Control && e.Shift)
            {
                CopySelection(true);
            }
            else if (e.KeyCode == Keys.C && e.Control)
            {
                CopyFilesToClipboard();
            }
            else if (e.KeyCode == Keys.A && e.Control)
            {
                SelectAllRows();
            }
            else if (e.KeyCode == Keys.Up && resultView.SelectedIndices.Count > 0 && resultView.SelectedIndices[0] == 0 && !e.Shift)
            {
                searchBox.Focus();
            }
            else
            {
                return;
            }
            e.Handled = true;
            e.SuppressKeyPress = true;
        }

        private void SelectAllRows()
        {
            if (results.Length == 0) return;
            resultView.BeginUpdate();
            try
            {
                for (int i = 0; i < results.Length; i++) resultView.SelectedIndices.Add(i);
            }
            finally
            {
                resultView.EndUpdate();
            }
        }

        private void ResultViewItemDrag(object? sender, ItemDragEventArgs e)
        {
            var paths = GetSelectedPaths().ToArray();
            if (paths.Length == 0) return;
            resultView.DoDragDrop(new DataObject(DataFormats.FileDrop, paths), DragDropEffects.Copy | DragDropEffects.Move | DragDropEffects.Link);
        }

        private List<string> GetSelectedPaths()
        {
            var index = resultIndex;
            var paths = new List<string>();
            if (index is null) return paths;
            if (!index.Lock.TryEnterReadLock(500)) return paths;
            try
            {
                var cache = new Dictionary<long, string>();
                foreach (int row in resultView.SelectedIndices)
                {
                    if (row >= results.Length) continue;
                    var path = index.GetFullPath(results[row], cache);
                    if (path is not null) paths.Add(path);
                }
            }
            finally
            {
                index.Lock.ExitReadLock();
            }
            return paths;
        }

        private void OpenSelection(bool openContainingFolder)
        {
            foreach (var path in GetSelectedPaths().Take(32))
            {
                if (openContainingFolder)
                {
                    ShellActions.OpenContainingFolder(path);
                }
                else
                {
                    ShellActions.Open(path);
                }
            }
        }

        private void CopySelection(bool fullPath)
        {
            var paths = GetSelectedPaths();
            if (paths.Count == 0) return;
            var text = string.Join(Environment.NewLine, fullPath ? paths : paths.Select(p => Path.GetFileName(p.TrimEnd('\\'))));
            Clipboard.SetText(text);
        }

        private void CopyFilesToClipboard()
        {
            var paths = GetSelectedPaths();
            if (paths.Count == 0) return;
            var collection = new StringCollection();
            collection.AddRange([.. paths]);
            Clipboard.SetFileDropList(collection);
        }

        private void ColumnClick(object? sender, ColumnClickEventArgs e)
        {
            var column = (FileSearchSortColumn)e.Column;
            if (settings.SortColumn == column)
            {
                settings.Ascending = !settings.Ascending;
            }
            else
            {
                settings.SortColumn = column;
                settings.Ascending = column is FileSearchSortColumn.Name or FileSearchSortColumn.Path;
            }
            settings.Save();
            UpdateSortGlyph();
            RunSearch();
        }

        private void UpdateSortGlyph()
        {
            var titles = new[]
            {
                Strings.FileSearch_Column_Name,
                Strings.FileSearch_Column_Path,
                Strings.FileSearch_Column_Size,
                Strings.FileSearch_Column_DateModified,
            };
            for (int i = 0; i < resultView.Columns.Count; i++)
            {
                var arrow = i == (int)settings.SortColumn ? (settings.Ascending ? " ▲" : " ▼") : "";
                resultView.Columns[i].Text = titles[i] + arrow;
            }
        }

        private static void RestartTimer(FormsTimer timer)
        {
            timer.Stop();
            timer.Start();
        }

        private void OnIndexChanged()
        {
            if (IsDisposed || !IsHandleCreated) return;
            BeginInvoke(() => RestartTimer(refreshTimer));
        }

        private void OnStatusChanged()
        {
            if (IsDisposed || !IsHandleCreated) return;
            BeginInvoke(() =>
            {
                if (!statusTimer.Enabled) statusTimer.Start();
            });
        }

        private void UpdateIndexStatus()
        {
            var index = indexService.Current;
            if (indexService.IsBuilding)
            {
                indexLabel.Text = string.Format(Strings.FileSearch_Status_Indexing, indexService.BuildProgress);
                return;
            }
            var mode = indexService.Mode switch
            {
                FileIndexMode.NtfsJournal => Strings.FileSearch_Mode_NtfsJournal,
                FileIndexMode.DirectoryScan => Strings.FileSearch_Mode_DirectoryScan,
                FileIndexMode.Mixed => Strings.FileSearch_Mode_Mixed,
                _ => "-",
            };
            indexLabel.Text = string.Format(Strings.FileSearch_Status_Index, index?.LiveCount ?? 0, mode);
        }

        private async void RunSearch(bool preserveSelection = false)
        {
            searchCancellation?.Cancel();
            var index = indexService.Current;
            if (index is null)
            {
                ApplyResults(null, [], false);
                return;
            }
            FileSearchQuery query;
            try
            {
                query = FileSearchQuery.Parse(searchBox.Text, settings.Options, settings.Filter);
            }
            catch (ArgumentException exception)
            {
                resultLabel.Text = string.Format(Strings.FileSearch_Status_InvalidQuery, exception.Message);
                return;
            }
            var cancellation = new CancellationTokenSource();
            searchCancellation = cancellation;
            var sortColumn = settings.SortColumn;
            var ascending = settings.Ascending;
            try
            {
                var found = await Task.Run(() => FileSearchEngine.Search(index, query, sortColumn, ascending, cancellation.Token), cancellation.Token);
                if (cancellation.IsCancellationRequested || IsDisposed) return;
                ApplyResults(index, found, preserveSelection);
            }
            catch (OperationCanceledException)
            {
            }
            catch (Exception exception)
            {
                resultLabel.Text = string.Format(Strings.FileSearch_Status_InvalidQuery, exception.Message);
            }
        }

        private void ApplyResults(FileIndex? index, int[] found, bool preserveSelection)
        {
            var previouslySelected = preserveSelection && resultView.SelectedIndices.Count > 0 && resultView.SelectedIndices[0] < results.Length
                ? results[resultView.SelectedIndices[0]]
                : -1;
            var topRow = preserveSelection && resultView.VirtualListSize > 0 ? resultView.TopItem?.Index ?? 0 : 0;
            resultIndex = index;
            results = found;
            itemCache.Clear();
            resultView.BeginUpdate();
            try
            {
                resultView.SelectedIndices.Clear();
                resultView.VirtualListSize = found.Length;
                if (previouslySelected >= 0)
                {
                    var row = Array.IndexOf(found, previouslySelected);
                    if (row >= 0) resultView.SelectedIndices.Add(row);
                }
                if (found.Length > 0)
                {
                    resultView.EnsureVisible(Math.Min(topRow, found.Length - 1));
                    if (topRow == 0) resultView.TopItem = resultView.Items[0];
                }
            }
            finally
            {
                resultView.EndUpdate();
            }
            resultView.Invalidate();
            resultLabel.Text = string.Format(Strings.FileSearch_Status_Objects, found.Length);
        }

        private void RetrieveVirtualItem(object? sender, RetrieveVirtualItemEventArgs e)
        {
            if (itemCache.TryGetValue(e.ItemIndex, out var cached))
            {
                e.Item = cached;
                return;
            }
            var index = resultIndex;
            if (index is null || e.ItemIndex >= results.Length || !index.Lock.TryEnterReadLock(200))
            {
                e.Item = new ListViewItem(["", "", "", ""]);
                return;
            }
            try
            {
                var entryIndex = results[e.ItemIndex];
                var name = index.GetName(entryIndex);
                var isDirectory = index.IsDirectory(entryIndex);
                var isRoot = index.IsRoot(entryIndex);
                var directory = index.GetDirectoryPath(entryIndex) ?? "";
                var fullPath = index.GetFullPath(entryIndex);
                if (!index.HasMetadata(entryIndex) && fullPath is not null)
                {
                    FileSearchEngine.LoadMetadata(index, entryIndex, fullPath);
                }
                var size = index.GetSize(entryIndex);
                var modified = index.GetModified(entryIndex);
                var item = new ListViewItem([
                    isRoot ? name + "\\" : name,
                    directory,
                    isDirectory || size < 0 ? "" : FormatSize(size),
                    modified?.ToString("g") ?? "",
                ])
                {
                    ImageIndex = iconCache.GetImageIndex(name, fullPath, isDirectory, isRoot),
                };
                if (itemCache.Count > 2000) itemCache.Clear();
                itemCache[e.ItemIndex] = item;
                e.Item = item;
            }
            finally
            {
                index.Lock.ExitReadLock();
            }
        }

        private static string FormatSize(long size)
        {
            if (size < 1024) return $"{size:N0} B";
            return $"{(size + 1023) / 1024:N0} KB";
        }
    }
}
