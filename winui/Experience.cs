using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using System.Text.Json;
using Windows.ApplicationModel.DataTransfer;
using Windows.Storage;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private void BuildPages()
    {
        int generation = 0, marks = 0;
        bool running = false;
        Func<Task>? refresh = null;
        Action<int>? showFolder = null;
        HashSet<int>? changed = null;
        JsonElement? checkedList = null;
        TextBox? currentFilter = null;
        List<(FrameworkElement Bar, TextBlock Text)> indicators = [];
        CanClosePreviewAsync = async () =>
        {
            if (running)
            {
                Notify("Wait for the Windows operation to finish or cancel an active scan before closing.");
                return false;
            }
            return marks == 0 || await ConfirmAsync("Discard review marks?",
                $"Your {marks} marks are kept only in memory. No files will be changed.", "Discard");
        };

        async Task Run(object command)
        {
            if (running) return;
            running = true;
            try
            {
                await CallAsync(command);
                foreach (var (bar, text) in indicators)
                {
                    bar.Visibility = Visibility.Visible;
                    text.Text = "Preparing…";
                }
                while (true)
                {
                    await Task.Delay(210);
                    var status = await CallAsync(new { op = "poll" });
                    if (!status.GetProperty("busy").GetBoolean())
                    {
                        if (status.GetProperty("cancelled").GetBoolean())
                        {
                            Notify("Cancelled. Previous results kept.");
                            return;
                        }
                        if (status.GetProperty("retained").GetInt32() > 0)
                            Notify("At least one file in each matching set was kept out of Review.", InfoBarSeverity.Warning);
                        marks = status.GetProperty("selected").GetInt32();
                        break;
                    }
                    foreach (var (_, text) in indicators) text.Text = status.GetProperty("message").GetString();
                }
                generation++;
                changed = null;
                checkedList = null;
                if (refresh != null) await refresh();
            }
            finally
            {
                running = false;
                foreach (var (bar, _) in indicators) bar.Visibility = Visibility.Collapsed;
            }
        }

        async Task Scan()
        {
            if (!running && await OpenFolderAsync() is string path)
                await ScanAt(path);
        }

        async Task ScanAt(string path)
        {
            if (running) throw new InvalidOperationException("Wait for the current scan to finish.");
            if (marks != 0) throw new InvalidOperationException("Clear the review list before starting another scan.");
            if (Path.GetPathRoot(path) == path &&
                !await ConfirmAsync("Scan the entire drive?", $"Clear will read directory information under {path}. No changes will be made.", "Scan drive")) return;
            GoTo(0);
            await Run(new { op = "scan", path });
        }

        async Task Recycle(ulong ticket, string plan)
        {
            if (running) return;
            if (!await ConfirmAsync("Move all reviewed files to the Recycle Bin?",
                $"{plan}\n\nThis includes every checked path. Cancel any Windows prompt for permanent deletion. Recycled files still use space until the bin is emptied. Clear will rescan afterward.",
                "Move files")) return;
            running = true;
            checkedList = null;
            JsonElement result;
            try
            {
                Notify("Waiting for Windows. Cancel any request for permanent deletion.");
                result = await CallAsync(new { op = "recycle", ticket, owner = Hwnd.ToInt64(), confirmed = true });
                marks = 0;
                generation++;
                changed = null;
            }
            finally { running = false; }
            GoTo(0);
            Notify(result.GetProperty("message").GetString()!, result.GetProperty("ok").GetBoolean() ?
                InfoBarSeverity.Success : InfoBarSeverity.Warning);
            await Run(new { op = "scan", path = result.GetProperty("root").GetString() });
        }

        async Task Reveal(int id, ulong revision)
        {
            var selected = await CallAsync(new { op = "reveal", id, revision });
            string path = selected.GetProperty("path").GetString()!;
            var parent = await StorageFolder.GetFolderFromPathAsync(Path.GetDirectoryName(path)!);
            var options = new FolderLauncherOptions();
            options.ItemsToSelect.Add(await parent.GetItemAsync(Path.GetFileName(path)));
            if (!await Launcher.LaunchFolderAsync(parent, options))
                Notify("Explorer could not show this item.", InfoBarSeverity.Warning);
        }

        ReceivePathsAsync = async inputs =>
        {
            if (running || marks > 0) throw new InvalidOperationException("Finish scanning and clear review marks before choosing a different folder.");
            if (inputs.Length != 1) throw new InvalidOperationException("Choose a single local folder to scan.");
            var input = await CallAsync(new { op = "validate_input", paths = inputs });
            string path = input.GetProperty("path").GetString()!;
            if (Path.GetPathRoot(path) == path ||
                await ConfirmAsync("Scan this folder?", $"{path}\n\nRead local file names and sizes only. Duplicate checks and recycling are separate actions.", "Scan folder"))
                await ScanAt(path);
        };
        PageSurface.AllowDrop = true;
        PageSurface.DragOver += (_, e) => e.AcceptedOperation = !running && marks == 0 && e.DataView.Contains(StandardDataFormats.StorageItems)
            ? DataPackageOperation.Copy : DataPackageOperation.None;
        PageSurface.Drop += async (_, e) =>
        {
            if (running || marks > 0 || !e.DataView.Contains(StandardDataFormats.StorageItems)) return;
            e.Handled = true;
            var deferral = e.GetDeferral();
            string? path = null;
            try
            {
                await GuardAsync(async () =>
                {
                    var items = await e.DataView.GetStorageItemsAsync();
                    if (items.Count != 1 || items[0] is not StorageFolder folder)
                        throw new InvalidOperationException("Drop one local folder to review.");
                    path = folder.Path;
                });
            }
            finally { deferral.Complete(); }
            if (path != null) await GuardAsync(async () => await ReviewInputsAsync([path]));
        };
        AddAccelerator(VirtualKey.F, VirtualKeyModifiers.Control, () =>
        {
            currentFilter?.Focus(FocusState.Programmatic);
            currentFilter?.SelectAll();
        });
        AddAccelerator(VirtualKey.Escape, VirtualKeyModifiers.None, async () =>
        {
            if (running) await GuardAsync(async () => await CallAsync(new { op = "cancel" }));
        });
        AddBrowser("Space map", "\uE9D2", "map");
        AddBrowser("Large files", "\uE8A5", "largest");
        AddBrowser("Duplicates", "\uE8C8", "copies");
        AddBrowser("Review", "\uE9D5", "review");

        var drives = new StackPanel { Spacing = 10 };
        async Task ReadDrives()
        {
            if (running) return;
            var volumes = await CallAsync(new { op = "volumes" });
            drives.Children.Clear();
            drives.Children.Add(Caption("Removable drives can be scanned but are always read-only in Clear."));
            foreach (var volume in volumes.EnumerateArray())
            {
                string path = volume.GetProperty("path").GetString()!;
                var meter = new ProgressBar { Value = volume.GetProperty("percent").GetDouble() };
                AutomationProperties.SetName(meter, $"Used space on {path}");
                var caption = Label($"{path}  ·  {(volume.GetProperty("fixed").GetBoolean() ? "Fixed" : "Removable")}");
                var status = Caption($"{volume.GetProperty("free")} free of {volume.GetProperty("total")}");
                var scan = ActionButton("Scan drive", () => ScanAt(path));
                AutomationProperties.SetName(scan, $"Scan {path}");
                drives.Children.Add(Card(Row(new FontIcon { Glyph = "\uEDA2", FontSize = 26 },
                    new StackPanel { Spacing = 8, Children = { caption, status, meter } }, scan)));
            }
            if (volumes.GetArrayLength() == 0) drives.Children.Add(Label("No available local volumes."));
        }
        drives.Children.Add(Heading("Choose a local drive"));
        drives.Children.Add(ActionButton("Read drive capacities", ReadDrives, true));
        AddPage("Drives", "\uEDA2", new ScrollViewer { Content = drives }, () =>
        {
            refresh = null;
            currentFilter = null;
            return Task.CompletedTask;
        }, ActionButton("Refresh", ReadDrives));

        void AddBrowser(string title, string glyph, string area)
        {
            int folder = 0, page = 0, version = -1, render = 0;
            string query = "";
            bool ascending = false;
            var sort = new Button { Content = "Largest first" };
            var status = Caption("");
            status.VerticalAlignment = VerticalAlignment.Center;
            var busy = Row(new ProgressRing { IsActive = true, Width = 26, Height = 26 }, status,
                ActionButton("Cancel", async () => await CallAsync(new { op = "cancel" })));
            busy.Visibility = Visibility.Collapsed;
            indicators.Add((busy, status));
            var filter = new TextBox { PlaceholderText = "Filter by name", MaxLength = 255 };
            AutomationProperties.SetName(filter, "Filter by name");
            var results = new StackPanel { Spacing = 8 };
            var scroll = new ScrollViewer { Content = results, Padding = new(0, 0, 10, 0) };
            var top = new StackPanel { Spacing = 10, Children = { busy } };
            var layout = new Grid { RowSpacing = 10 };
            layout.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            layout.RowDefinitions.Add(new RowDefinition());
            Grid.SetRow(scroll, 1);
            layout.Children.Add(top);
            layout.Children.Add(scroll);
            var minimum = new ComboBox { ItemsSource = new[] { "1 MiB", "10 MiB", "100 MiB" }, SelectedIndex = 0 };
            AutomationProperties.SetName(minimum, "Minimum file size for duplicate checks");
            if (area == "copies")
            {
                top.Children.Add(Row(minimum, Caption("Checks local file contents, skipping other hard links."),
                    ActionButton("Find duplicates", () => Run(new { op = "compare", mib = new[] { 1, 10, 100 }[minimum.SelectedIndex] }), true)));
            }

            async Task Apply()
            {
                query = filter.Text;
                page = 0;
                await Load();
            }

            if (area != "review")
            {
                sort.Click += async (_, _) => { ascending = !ascending; await GuardAsync(Apply); };
                var tools = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
                if (area is "map" or "largest") tools.Children.Add(sort);
                tools.Children.Add(ActionButton("Filter", Apply));
                top.Children.Add(Row(new FontIcon { Glyph = "\uE721", FontSize = 16 }, filter, tools));
                filter.KeyDown += async (_, e) =>
                {
                    if (e.Key == Windows.System.VirtualKey.Enter) await GuardAsync(Apply);
                };
            }

            Task Open(int id)
            {
                folder = id;
                filter.Text = "";
                return Apply();
            }

            if (area == "map") showFolder = id =>
            {
                version = generation;
                folder = id;
                filter.Text = query = "";
                page = 0;
                GoTo(0);
            };

            async Task Load(bool toTop = true)
            {
                if (version != generation)
                {
                    version = generation;
                    folder = page = 0;
                    filter.Text = query = "";
                }
                int token = ++render;
                sort.Content = ascending ? "Smallest first" : "Largest first";
                var data = await CallAsync(new { op = "browse", area, folder, query, page, ascending });
                if (token != render) return;
                results.Children.Clear();
                if (toTop) scroll.ChangeView(null, 0, null, true);
                if (!data.GetProperty("loaded").GetBoolean())
                {
                    results.Children.Add(Card(new StackPanel
                    {
                        Spacing = 10, Children = {
                            Heading("Where did the space go?"),
                            new TextBlock { Text = "Scan a local folder to compare sizes and find identical files. Only individually marked files can be moved to the Recycle Bin after review.", TextWrapping = TextWrapping.Wrap },
                            Caption("Links and online-only items are skipped. Totals use file lengths."),
                            ActionButton("Choose a folder", Scan, true)
                        }
                    }));
                    return;
                }

                page = data.GetProperty("page").GetInt32();
                int count = data.GetProperty("count").GetInt32();
                int selected = data.GetProperty("selected").GetInt32();
                ulong revision = data.GetProperty("revision").GetUInt64();
                async Task Toggle(int id)
                {
                    await CallAsync(new { op = "toggle", id, revision });
                    changed = null;
                    checkedList = null;
                    await Load(false);
                }
                marks = selected;
                string plan = $"{selected:N0} in review  ·  {data.GetProperty("planned")}";
                var summary = new StackPanel { Spacing = 6 };
                var location = new TextBlock { Text = data.GetProperty("path").GetString(), TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };
                summary.Children.Add(area == "map" && folder != 0
                    ? Row(ActionButton("Up", () => Open(data.GetProperty("parent").GetInt32())), location, ActionButton("Root", () => Open(0)))
                    : location);
                summary.Children.Add(Heading(area == "review" ? plan :
                    $"{data.GetProperty("size")}  ·  {data.GetProperty("files").GetInt32():N0} files"));
                if (data.GetProperty("limited").GetBoolean())
                    summary.Children.Add(Label("Partial scan: reached the item or file name limit."));
                summary.Children.Add(Caption($"{data.GetProperty("skipped")} skipped in scan  ·  {data.GetProperty("elapsed").GetDouble():N1} s  ·  File lengths, not space recoverable"));
                var copies = data.GetProperty("copies");
                if (area == "copies" && copies.ValueKind != JsonValueKind.Null)
                    summary.Children.Add(Label($"{copies.GetProperty("sets")} sets  ·  {copies.GetProperty("size")} in extra copies  ·  ≥ {copies.GetProperty("mib")} MiB  ·  {copies.GetProperty("skipped")} skipped"));
                if (area == "review")
                {
                    summary.Children.Add(Caption("Review includes all marked paths. Recheck the files and retained copies before recycling."));
                    if (selected > 0)
                    {
                        var actions = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
                        actions.Children.Add(ActionButton("Recheck files", async () =>
                        {
                            var checkedFiles = await CallAsync(new { op = "check" });
                            changed = checkedFiles.GetProperty("changed").EnumerateArray().Select(v => v.GetInt32()).ToHashSet();
                            checkedList = changed.Count == 0 ? checkedFiles : null;
                            await Load();
                        }, true));
                        actions.Children.Add(ActionButton("Clear review", async () =>
                        {
                            if (!await ConfirmAsync("Clear the list?", "Only your review marks will be removed.", "Clear list")) return;
                            await CallAsync(new { op = "clear" });
                            changed = null;
                            checkedList = null;
                            await Load();
                        }));
                        summary.Children.Add(actions);
                        if (changed?.Count > 0) summary.Children.Add(Label($"{changed.Count} changed, protected or missing a retained copy. Unmark or rescan."));
                        if (checkedList is JsonElement reviewed && data.GetProperty("ticket").ValueKind == JsonValueKind.Number &&
                            reviewed.GetProperty("ticket").GetUInt64() == revision)
                        {
                            var all = new StackPanel { Spacing = 5 };
                            foreach (var path in reviewed.GetProperty("paths").EnumerateArray())
                                all.Children.Add(new TextBlock { Text = path.GetString(), TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true });
                            summary.Children.Add(Heading("All files to move"));
                            summary.Children.Add(new ScrollViewer { Content = all, MaxHeight = 230 });
                            var acknowledge = new CheckBox { Content = $"I reviewed all {selected} files." };
                            var move = ActionButton("Move to Recycle Bin…", () => Recycle(revision, plan));
                            move.IsEnabled = false;
                            acknowledge.Click += (_, _) => move.IsEnabled = acknowledge.IsChecked == true;
                            summary.Children.Add(acknowledge);
                            summary.Children.Add(move);
                        }
                    }
                }
                else summary.Children.Add(Row(ActionButton(plan, () => { GoTo(3); return Task.CompletedTask; }),
                    new Grid(), ActionButton("Rescan", () => ScanAt(data.GetProperty("root").GetString()!))));
                results.Children.Add(Card(summary));

                var rows = data.GetProperty("rows").EnumerateArray().ToArray();
                if (area == "map" && !ascending && query.Length == 0 && page == 0 && data.GetProperty("bytes").GetDouble() > 0)
                    results.Children.Add(SpaceMap(rows, data.GetProperty("bytes").GetDouble(), Open, Toggle));
                if (rows.Length == 0)
                {
                    results.Children.Add(Caption(area switch
                    {
                        "review" => "Add individual files from the map, large files or duplicates.",
                        "copies" when copies.ValueKind == JsonValueKind.Null => "Choose a minimum size and select Find duplicates to read matching candidates.",
                        _ => "No matching entries."
                    }));
                    return;
                }
                results.Children.Add(Caption($"{count:N0} entries  ·  Page {page + 1} of {(count + 39) / 40}"));
                foreach (var item in rows)
                {
                    int id = item.GetProperty("id").GetInt32();
                    bool dir = item.GetProperty("folder").GetBoolean();
                    var name = item.GetProperty("name").GetString()!;
                    var group = item.GetProperty("group");
                    var info = new StackPanel { Spacing = 3 };
                    info.Children.Add(Label(name));
                    string detail = dir ? $"  ·  {item.GetProperty("files")} files" : group.ValueKind == JsonValueKind.Number ? $"  ·  Copy set {group}" : "";
                    info.Children.Add(Caption($"{item.GetProperty("size")}{detail}"));
                    if (area != "map")
                        info.Children.Add(new TextBlock { Text = item.GetProperty("path").GetString(), TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true });
                    if (changed?.Contains(id) == true) info.Children.Add(Label("Review again: changed or unavailable"));
                    FrameworkElement action;
                    if (dir) action = ActionButton("Open", () => Open(id));
                    else if (!item.GetProperty("eligible").GetBoolean()) action = Caption("Read only");
                    else action = ActionButton(item.GetProperty("selected").GetBoolean() ? "Unmark" : "Mark", () => Toggle(id));
                    if (action is Button b) AutomationProperties.SetName(b, $"{b.Content} {name}");
                    var reveal = IconButton("\uE8DA", $"Show {name} in Explorer");
                    reveal.Click += async (_, _) => await GuardAsync(() => Reveal(id, revision));
                    var entry = Card(Row(new FontIcon { Glyph = dir ? "\uE8B7" : "\uE8A5" }, info,
                        new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8, Children = { reveal, action } }));
                    var locate = new MenuFlyoutItem { Text = "Show in Explorer" };
                    locate.Click += async (_, _) => await GuardAsync(() => Reveal(id, revision));
                    var menu = new MenuFlyout { Items = { locate } };
                    if (!dir)
                    {
                        var containing = new MenuFlyoutItem { Text = "View containing folder in Space map" };
                        containing.Click += (_, _) =>
                        {
                            if (!running && version == generation && token == render)
                                showFolder?.Invoke(item.GetProperty("parent").GetInt32());
                        };
                        menu.Items.Add(containing);
                    }
                    entry.ContextFlyout = menu;
                    results.Children.Add(entry);
                }
                var pages = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
                if (page > 0) pages.Children.Add(ActionButton("Previous", () => { page--; return Load(); }));
                if (data.GetProperty("more").GetBoolean()) pages.Children.Add(ActionButton("Next", () => { page++; return Load(); }));
                results.Children.Add(pages);
            }

            AddPage(title, glyph, layout, () =>
            {
                currentFilter = area == "review" ? null : filter;
                refresh = () => Load();
                return Load();
            }, area == "map" ? ActionButton("Scan folder", Scan, true) : null);
        }
    }

    private FrameworkElement SpaceMap(JsonElement[] rows, double total, Func<int, Task> open, Func<int, Task> toggle)
    {
        var tiles = rows.Take(12).Where(r => r.GetProperty("bytes").GetDouble() >= total * .025)
            .Select(r => (Name: $"{r.GetProperty("name")}\n{r.GetProperty("size")}", Size: r.GetProperty("bytes").GetDouble(),
                Id: r.GetProperty("id").GetInt32(), Folder: r.GetProperty("folder").GetBoolean(),
                Eligible: r.GetProperty("eligible").GetBoolean(), Selected: r.GetProperty("selected").GetBoolean())).ToList();
        double rest = total - tiles.Sum(t => t.Size);
        if (rest > 0) tiles.Add(("Other entries", rest, -1, false, false, false));

        FrameworkElement Layout(int start, int end, double width, double height)
        {
            if (end - start == 1)
            {
                var tile = tiles[start];
                var label = Label(tile.Name);
                label.FontSize = 13;
                FrameworkElement block;
                string title = tile.Name;
                if (!tile.Folder && !tile.Eligible) block = Card(label);
                else
                {
                    string verb = tile.Folder ? "Open" : tile.Selected ? "Unmark" : "Mark for review";
                    title = $"{verb} {tile.Name}";
                    var button = ActionButton(title, () => tile.Folder ? open(tile.Id) : toggle(tile.Id), tile.Folder || tile.Selected);
                    button.Content = label;
                    button.HorizontalAlignment = HorizontalAlignment.Stretch;
                    button.VerticalAlignment = VerticalAlignment.Stretch;
                    button.MinWidth = button.MinHeight = 0;
                    AutomationProperties.SetName(button, title);
                    block = button;
                }
                ToolTipService.SetToolTip(block, title);
                return block;
            }
            double sum = tiles.GetRange(start, end - start).Sum(t => t.Size);
            int mid = start + 1;
            double first = tiles[start].Size;
            while (mid < end - 1 && first < sum / 2) first += tiles[mid++].Size;
            double ratio = first / sum;
            var grid = new Grid { ColumnSpacing = 3, RowSpacing = 3 };
            bool split = width >= height;
            foreach (var share in new[] { ratio, 1 - ratio })
            {
                var length = new GridLength(share, GridUnitType.Star);
                if (split) grid.ColumnDefinitions.Add(new ColumnDefinition { Width = length });
                else grid.RowDefinitions.Add(new RowDefinition { Height = length });
            }
            grid.Children.Add(Layout(start, mid, split ? width * ratio : width, split ? height : height * ratio));
            var next = Layout(mid, end, split ? width * (1 - ratio) : width, split ? height : height * (1 - ratio));
            if (split) Grid.SetColumn(next, 1); else Grid.SetRow(next, 1);
            grid.Children.Add(next);
            return grid;
        }
        var map = Layout(0, tiles.Count, 720, 196);
        map.Height = 196;
        return map;
    }
}
