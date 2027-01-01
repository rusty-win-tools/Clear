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
    private static TextBlock ScanNote(string text)
    {
        var block = Caption(text);
        block.TextWrapping = TextWrapping.Wrap;
        block.TextTrimming = TextTrimming.None;
        return block;
    }

    private static Grid FileLine(string glyph, FrameworkElement name, string? detail, string size,
        FrameworkElement commands, bool header = false)
    {
        var length = RustyUi.Cell(size, numeric: true, muted: header);
        var fields = detail == null
            ? RustyUi.Cells((name, 4), (length, 1.25))
            : RustyUi.Cells((name, 3.5), (RustyUi.Cell(detail, numeric: true, muted: true), 1.15), (length, 1.35));
        commands.HorizontalAlignment = HorizontalAlignment.Right;
        var row = Row(new FontIcon { Glyph = glyph, Width = 16, FontSize = 16 }, fields,
            new Grid { MinWidth = 128, Children = { commands } });
        row.Padding = new Thickness(8, 5, 8, 5);
        return row;
    }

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

        var drives = new StackPanel { Spacing = 12, Padding = new(0, 0, 8, 4) };
        async Task ReadDrives()
        {
            if (running) return;
            var volumes = await CallAsync(new { op = "volumes" });
            drives.Children.Clear();
            if (volumes.GetArrayLength() == 0)
            {
                drives.Children.Add(RustyUi.Empty("\uEDA2", "No local drives available",
                    "Connect a drive and read capacities again."));
                return;
            }
            drives.Children.Add(ScanNote("A drive scan starts only after confirmation. Removable drives are always read-only in Clear."));
            var cards = new List<FrameworkElement>();
            foreach (var volume in volumes.EnumerateArray())
            {
                string path = volume.GetProperty("path").GetString()!;
                double used = volume.GetProperty("percent").GetDouble();
                var meter = new ProgressBar { Value = used };
                AutomationProperties.SetName(meter, $"Used space on {path}");
                var scan = ActionButton("Scan drive", () => ScanAt(path));
                AutomationProperties.SetName(scan, $"Scan {path}");
                var type = volume.GetProperty("fixed").GetBoolean() ? "Fixed" : "Removable";
                cards.Add(Card(new StackPanel
                {
                    Spacing = 9,
                    Children =
                    {
                        Row(new FontIcon { Glyph = "\uEDA2" }, Heading(path), RustyUi.Badge(type)),
                        RustyUi.Cells((Caption("Free"), 1), (RustyUi.Cell(volume.GetProperty("free").ToString(), true), 1)),
                        RustyUi.Cells((Caption("Capacity"), 1), (RustyUi.Cell(volume.GetProperty("total").ToString(), true), 1)),
                        meter,
                        Row(scan, new Grid(), RustyUi.Cell($"{used:N1}% used", true))
                    }
                }));
            }
            drives.Children.Add(RustyUi.Tiles(cards, 285, 3));
        }
        drives.Children.Add(RustyUi.Empty("\uEDA2", "Choose a drive to scan",
            "Read capacities to compare free space on local drives. This does not scan files."));
        AddPage("Drives", "\uEDA2", new ScrollViewer { Content = drives }, () =>
        {
            refresh = null;
            currentFilter = null;
            return Task.CompletedTask;
        }, ActionButton("Read capacities", ReadDrives, true));

        void AddBrowser(string title, string glyph, string area)
        {
            int folder = 0, page = 0, version = -1, render = 0;
            string query = "";
            bool ascending = false;
            var sort = new Button { Content = "Largest first" };
            var status = ScanNote("");
            status.VerticalAlignment = VerticalAlignment.Center;
            AutomationProperties.SetLiveSetting(status, Microsoft.UI.Xaml.Automation.Peers.AutomationLiveSetting.Polite);
            var busy = Row(new ProgressRing { IsActive = true, Width = 26, Height = 26 }, status,
                ActionButton("Cancel (Esc)", async () => await CallAsync(new { op = "cancel" })));
            busy.Visibility = Visibility.Collapsed;
            indicators.Add((busy, status));
            var filter = new TextBox { PlaceholderText = "Filter by name (Ctrl+F)", MaxLength = 255 };
            AutomationProperties.SetName(filter, "Filter by name");
            var results = new StackPanel { Spacing = 12 };
            var scroll = new ScrollViewer { Content = results, Padding = new(0, 0, 10, 0) };
            var tools = new StackPanel { Spacing = 6, Visibility = Visibility.Collapsed, Margin = new(0, 0, 10, 10) };
            busy.Margin = new(0, 0, 10, 10);
            var top = new StackPanel { Children = { busy, tools } };
            var layout = new Grid();
            layout.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            layout.RowDefinitions.Add(new RowDefinition());
            Grid.SetRow(scroll, 1);
            layout.Children.Add(top);
            layout.Children.Add(scroll);
            var minimum = new ComboBox { ItemsSource = new[] { "1 MiB", "10 MiB", "100 MiB" }, SelectedIndex = 0 };
            AutomationProperties.SetName(minimum, "Minimum file size for duplicate checks");

            async Task Apply()
            {
                query = filter.Text;
                page = 0;
                await Load();
            }

            if (area != "review")
            {
                sort.Click += async (_, _) => { ascending = !ascending; await GuardAsync(Apply); };
                ToolTipService.SetToolTip(sort, "Reverse size order");
                var apply = ActionButton("Filter", Apply);
                var search = Row(new FontIcon { Glyph = "\uE721", FontSize = 16 }, filter,
                    area == "copies" ? apply : RustyUi.Toolbar(apply, sort));
                if (area == "copies")
                {
                    var find = ActionButton("Find duplicates", () => Run(new { op = "compare", mib = new[] { 1, 10, 100 }[minimum.SelectedIndex] }), true);
                    var threshold = Caption("Minimum");
                    threshold.Margin = new Thickness(0, 8, 0, 0);
                    tools.Children.Add(RustyUi.Pair(search, RustyUi.Toolbar(threshold, minimum, find), 740, 1.2));
                    tools.Children.Add(ScanNote("Checks local file contents and skips additional hard links. Keep at least one file from each set."));
                }
                else tools.Children.Add(search);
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
                bool loaded = data.GetProperty("loaded").GetBoolean();
                tools.Visibility = ShowIf(loaded && area != "review");
                if (!loaded)
                {
                    results.Children.Add(RustyUi.Empty(glyph, area switch
                    {
                        "largest" => "Find the largest files across a folder",
                        "copies" => "Start with a folder scan",
                        "review" => "No files marked for review",
                        _ => "Drop a local folder here"
                    }, area == "copies"
                        ? "After scanning, choose a minimum file size to compare contents. The scan alone does not read file contents."
                        : "Scan a folder or drive to compare file sizes. Clear skips links and online-only items. Only individually marked files can be recycled after review."));
                    var drive = ActionButton("Compare drives", () => { GoTo(4); return Task.CompletedTask; });
                    results.Children.Add(area == "map" ? drive : RustyUi.Toolbar(ActionButton("Scan folder", Scan, true), drive));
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
                var rows = data.GetProperty("rows").EnumerateArray().ToArray();
                var summary = new StackPanel { Spacing = 6 };
                var options = new StackPanel { Spacing = 8 };
                var location = new TextBlock { Text = data.GetProperty("path").GetString(), TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };
                var totals = Heading(area == "review" ? plan :
                    $"{data.GetProperty("size")}  ·  {data.GetProperty("files").GetInt32():N0} files");
                totals.TextWrapping = TextWrapping.Wrap;
                summary.Children.Add(totals);
                summary.Children.Add(area == "map" && folder != 0
                    ? Row(ActionButton("Up", () => Open(data.GetProperty("parent").GetInt32())), location, ActionButton("Root", () => Open(0)))
                    : location);
                if (data.GetProperty("limited").GetBoolean())
                    summary.Children.Add(new TextBlock { Text = "Partial scan: reached the item or file name limit.", TextWrapping = TextWrapping.Wrap });
                summary.Children.Add(ScanNote($"{data.GetProperty("skipped")} skipped in scan  ·  {data.GetProperty("elapsed").GetDouble():N1} s  ·  File lengths, not recoverable space"));
                var copies = data.GetProperty("copies");
                if (area == "copies" && copies.ValueKind != JsonValueKind.Null)
                {
                    var matches = Heading($"{copies.GetProperty("sets")} sets  ·  {copies.GetProperty("size")} in extra copies");
                    matches.TextWrapping = TextWrapping.Wrap;
                    options.Children.Add(matches);
                    options.Children.Add(ScanNote($"Compared files ≥ {copies.GetProperty("mib")} MiB  ·  {copies.GetProperty("skipped")} skipped"));
                }
                StackPanel? confirmation = null;
                if (area == "review")
                {
                    options.Children.Add(ScanNote("Review includes all marks, even those hidden by filters. Recheck files and retained copies before recycling."));
                    if (selected > 0)
                    {
                        var recheck = ActionButton("Recheck files", async () =>
                        {
                            var checkedFiles = await CallAsync(new { op = "check" });
                            changed = checkedFiles.GetProperty("changed").EnumerateArray().Select(v => v.GetInt32()).ToHashSet();
                            checkedList = changed.Count == 0 ? checkedFiles : null;
                            await Load();
                        }, true);
                        var clear = ActionButton("Clear review", async () =>
                        {
                            if (!await ConfirmAsync("Clear the list?", "Only your review marks will be removed.", "Clear list")) return;
                            await CallAsync(new { op = "clear" });
                            changed = null;
                            checkedList = null;
                            await Load();
                        });
                        options.Children.Add(RustyUi.Toolbar(recheck, clear));
                        if (changed?.Count > 0) options.Children.Add(new TextBlock
                        {
                            Text = $"{changed.Count} changed, protected or missing a retained copy. Unmark these files or clear the review and rescan.",
                            TextWrapping = TextWrapping.Wrap
                        });
                        if (checkedList is JsonElement reviewed && data.GetProperty("ticket").ValueKind == JsonValueKind.Number &&
                            reviewed.GetProperty("ticket").GetUInt64() == revision)
                        {
                            var all = new StackPanel { Spacing = 5 };
                            foreach (var path in reviewed.GetProperty("paths").EnumerateArray())
                                all.Children.Add(new TextBlock { Text = path.GetString(), TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true });
                            var acknowledge = new CheckBox { Content = $"I reviewed all {selected} files." };
                            var move = ActionButton("Move to Recycle Bin…", () => Recycle(revision, plan));
                            move.IsEnabled = false;
                            acknowledge.Click += (_, _) => move.IsEnabled = acknowledge.IsChecked == true;
                            confirmation = new StackPanel
                            {
                                Spacing = 10,
                                Children =
                                {
                                    Heading("All files to move"),
                                    RustyUi.Inset(new ScrollViewer { Content = all, MaxHeight = 230 }),
                                    RustyUi.Toolbar(acknowledge, move)
                                }
                            };
                        }
                    }
                }
                else options.Children.Add(RustyUi.Toolbar(ActionButton(plan, () => { GoTo(3); return Task.CompletedTask; }),
                    ActionButton("Rescan", () => ScanAt(data.GetProperty("root").GetString()!))));

                if (area == "map" && !ascending && query.Length == 0 && page == 0 && data.GetProperty("bytes").GetDouble() > 0)
                {
                    summary.Children.Add(options);
                    summary.Children.Add(ScanNote("Open a folder tile to explore it. Select a file tile to mark or unmark it."));
                    var map = SpaceMap(rows, data.GetProperty("bytes").GetDouble(), Open, Toggle);
                    results.Children.Add(Card(RustyUi.Pair(summary, map, 810, .65)));
                }
                else results.Children.Add(Card(RustyUi.Pair(summary, options, 700, 1.2)));
                if (confirmation != null) results.Children.Add(Card(confirmation));
                if (rows.Length == 0)
                {
                    if (area == "review")
                    {
                        results.Children.Add(RustyUi.Empty(glyph, "No files marked", "Mark individual files from the space map, large files or duplicates."));
                        results.Children.Add(RustyUi.Toolbar(
                            ActionButton("Browse space map", () => { GoTo(0); return Task.CompletedTask; }),
                            ActionButton("See large files", () => { GoTo(1); return Task.CompletedTask; })));
                    }
                    else if (query.Length > 0)
                    {
                        results.Children.Add(RustyUi.Empty("\uE721", "No matching entries", "Try a shorter name or clear the filter."));
                        results.Children.Add(ActionButton("Clear filter", () => { filter.Text = ""; return Apply(); }));
                    }
                    else if (area == "copies")
                        results.Children.Add(copies.ValueKind == JsonValueKind.Null
                            ? RustyUi.Empty(glyph, "Ready to compare", "Choose a minimum size and select Find duplicates to read matching candidates.")
                            : RustyUi.Empty(glyph, "No matching copies", "No identical files were found at the last minimum size. Try another size or scan a different folder."));
                    else results.Children.Add(RustyUi.Empty(glyph, "No entries to show", "Scan another folder or check whether any items were skipped."));
                    return;
                }
                FrameworkElement Pager()
                {
                    var range = Caption($"{count:N0} entries  ·  Page {page + 1:N0} of {(count + 39) / 40:N0}");
                    if (count <= 40) return range;
                    var previous = IconButton("\uE76B", "Previous page");
                    var next = IconButton("\uE76C", "Next page");
                    previous.IsEnabled = page > 0;
                    next.IsEnabled = data.GetProperty("more").GetBoolean();
                    int current = page;
                    previous.Click += async (_, _) => { page = current - 1; await GuardAsync(() => Load()); };
                    next.Click += async (_, _) => { page = current + 1; await GuardAsync(() => Load()); };
                    return RustyUi.Toolbar(range, previous, next);
                }
                var table = new StackPanel { Spacing = 3 };
                bool showGroup = area == "copies" || rows.Any(item => item.GetProperty("group").ValueKind == JsonValueKind.Number);
                string? detailHeader = area == "map" ? "Contents" : showGroup ? "Copy set" : null;
                var header = RustyUi.Inset(FileLine("", Caption(area == "map" ? "Name" : "Name and location"), detailHeader,
                    "Size", Caption("Actions"), header: true));
                header.Padding = new Thickness(0);
                table.Children.Add(Pager());
                table.Children.Add(header);
                foreach (var item in rows)
                {
                    int id = item.GetProperty("id").GetInt32();
                    bool dir = item.GetProperty("folder").GetBoolean();
                    var name = item.GetProperty("name").GetString()!;
                    var group = item.GetProperty("group");
                    var info = new StackPanel { Spacing = 2, VerticalAlignment = VerticalAlignment.Center };
                    info.Children.Add(RustyUi.Cell(name));
                    string? detail = dir ? $"{item.GetProperty("files")} files" : group.ValueKind == JsonValueKind.Number
                        ? $"Set {group}" : detailHeader == null ? null : "";
                    if (area != "map")
                    {
                        var path = ScanNote(item.GetProperty("path").GetString()!);
                        path.IsTextSelectionEnabled = true;
                        info.Children.Add(path);
                    }
                    if (changed?.Contains(id) == true) info.Children.Add(ScanNote("Review again: changed or unavailable"));
                    FrameworkElement action;
                    if (dir) action = ActionButton("Open", () => Open(id));
                    else if (!item.GetProperty("eligible").GetBoolean()) action = Caption("Read only");
                    else
                    {
                        bool marked = item.GetProperty("selected").GetBoolean();
                        action = ActionButton(marked ? "Unmark" : "Mark", () => Toggle(id), marked && area != "review");
                    }
                    action.MinWidth = 84;
                    if (action is Button b) AutomationProperties.SetName(b, $"{b.Content} {name}");
                    var reveal = IconButton("\uE8DA", $"Show {name} in Explorer");
                    reveal.Click += async (_, _) => await GuardAsync(() => Reveal(id, revision));
                    var entry = FileLine(dir ? "\uE8B7" : "\uE8A5", info, detail, item.GetProperty("size").ToString(),
                        RustyUi.Toolbar(reveal, action));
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
                    table.Children.Add(entry);
                }
                if (count > 40) table.Children.Add(Pager());
                var listing = Card(table);
                listing.Padding = new Thickness(10, 8, 10, 8);
                results.Children.Add(listing);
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
                var label = new TextBlock
                {
                    Text = tile.Selected ? $"✓ {tile.Name}" : tile.Name,
                    FontSize = 13, MaxLines = 2, TextTrimming = TextTrimming.CharacterEllipsis,
                    TextAlignment = TextAlignment.Center, VerticalAlignment = VerticalAlignment.Center
                };
                FrameworkElement block;
                string title = tile.Name;
                if (!tile.Folder && !tile.Eligible)
                {
                    var readOnly = RustyUi.Inset(label);
                    readOnly.Padding = new Thickness(3);
                    block = readOnly;
                }
                else
                {
                    string verb = tile.Folder ? "Open" : tile.Selected ? "Unmark" : "Mark for review";
                    title = $"{verb} {tile.Name}";
                    var button = ActionButton(title, () => tile.Folder ? open(tile.Id) : toggle(tile.Id), tile.Folder || tile.Selected);
                    button.Content = label;
                    button.HorizontalAlignment = HorizontalAlignment.Stretch;
                    button.VerticalAlignment = VerticalAlignment.Stretch;
                    button.MinWidth = button.MinHeight = 0;
                    button.Padding = new Thickness(3);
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
        var map = Layout(0, tiles.Count, 540, 212);
        map.Height = 212;
        return map;
    }
}
