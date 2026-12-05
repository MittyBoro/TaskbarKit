using Microsoft.UI.Input;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Microsoft.Windows.Storage.Pickers;
using System.Globalization;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.WindowsRuntime;
using Windows.Graphics;
using Windows.System;
using Windows.UI.Core;

namespace TaskbarKit.Editor;

public sealed partial class MainWindow : Window
{
    private readonly Session session = new();
    private readonly Dictionary<string, Button> tiles = new();
    private WidgetCard? inspector;
    private string? selected;
    private int? panelId;
    private readonly Reorder reorder;
    private Snapshot? state;
    private bool closed;
    private readonly DispatcherTimer previewRefresh = new() { Interval = TimeSpan.FromSeconds(4) };

    private static readonly string[] alignKeys = ["left","right","center","space-evenly","space-between"];
    private bool syncingPanels;
    private readonly Dictionary<int,StackPanel> strips = new();

    private string PanelName(int id) => state?.Panels.FirstOrDefault(p=>p.Id==id)?.Name ?? id switch {0 => Strings.Pick("Left panel", "Левая панель"), 1 => Strings.Pick("Right panel", "Правая панель"), _ => Strings.Pick($"Panel {id+1}", $"Панель {id+1}")};

    public MainWindow()
    {
        InitializeComponent();
        ApplyLanguage();
        reorder = new Reorder(Scroller, DragOverlay, InsertionLine, Send);
        reorder.Map=TaskbarMap;
        AppWindow.TitleBar.PreferredTheme = TitleBarTheme.UseDefaultAppMode;
        AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "taskbarkit.ico"));
        var area = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
        double scale = GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this)) / 96.0;
        int w = Math.Min(area.Width, (int)(920 * scale)), h = Math.Min(area.Height, (int)(630 * scale));
        AppWindow.MoveAndResize(new RectInt32(area.X + (area.Width-w)/2, area.Y + (area.Height-h)/2, w, h));
        Page.LayoutUpdated += (_, _) => {
            if (state == null || reorder.Active) return;
            foreach (var (strip,view) in reorder.Zones) AlignPreview(strip,view,state.Panels.First(p => p.Id == (int)strip.Tag).Align);
        };
        previewRefresh.Tick += (_, _) => { if (!reorder.Active) Send(new Edit("refresh")); };
        Closed += (_, _) => { closed = true; previewRefresh.Stop(); reorder.Cancel(); };
        Activated += (_, args) =>
        {
            if (state != null && args.WindowActivationState != WindowActivationState.Deactivated)
                Send(new Edit("refresh"));
        };
    }

    [DllImport("user32.dll")]
    private static extern uint GetDpiForWindow(nint hwnd);

    private void OnLoaded(object sender, RoutedEventArgs args)
    {
        Page.Loaded -= OnLoaded;
        var queue = DispatcherQueue;
        _ = Task.Run(() =>
        {
            try
            {
                Session.Read(s => queue.TryEnqueue(() => { if (!closed) Apply(s); }));
                queue.TryEnqueue(() => { if (!closed) Close(); });
            }
            catch (Exception e) { queue.TryEnqueue(() => ShowError(e.Message)); }
        });
    }

    private void ShowError(string message)
        => ShowNotice(message, InfoBarSeverity.Error);

    private void ShowNotice(string message, InfoBarSeverity severity)
    {
        if (closed) return;
        Notice.Message = message;
        Notice.Severity = severity;
        Notice.IsOpen = true;
    }

    private void Send(Edit command)
    {
        try
        {
            if (command.Op == "move") selected = command.Key;
            if (command.Op != "refresh") Notice.IsOpen = false;
            session.Send(command);
        }
        catch (IOException e) { ShowError(e.Message); }
    }

    private MenuFlyoutItem AddItem(string label, string key, string? reading, int panel)
    {
        var item = new MenuFlyoutItem { Text = label,
            IsEnabled = !(key is "fold" or "divider") || !state!.Cards.Any(c => c.Panel == panel && c.Separator) };
        item.Click += (_, _) => Send(new Edit("add", key, reading, Panel: panel));
        return item;
    }

    private static readonly string[] languageKeys = ["auto", "en", "ru"];
    private void ApplyLanguage()
    {
        Page.Language = Strings.Locale;
        Title = Strings.Pick("Widget editor — TaskbarKit", "Редактор виджетов — TaskbarKit");
        LanguagePicker.Header = Strings.Pick("Language", "Язык");
        SystemLanguage.Content = Strings.Pick("System default", "Как в Windows");
        Heading.Text = Strings.Pick("Taskbar", "Панель задач");
        HelpText.Text = Strings.Pick("Drag a widget panel on the map. Move Start and apps to the left or center.", "Перетащите панель виджетов на схеме. Блок «Пуск и приложения» можно переместить влево или в центр.");
        AddPanel.Content = Strings.Pick("Add panel", "Добавить панель");
        SettingsMenu.Content = Strings.Pick("Settings", "Настройки");
        ImportSettings.Text = Strings.Pick("Import JSON…", "Импортировать JSON…");
        ExportSettings.Text = Strings.Pick("Export JSON", "Экспортировать JSON");
        Sensors.Content = Strings.Pick("Set up sensor access", "Настроить доступ к датчикам");
        Startup.OnContent = Startup.OffContent = Strings.Pick("Start TaskbarKit when I sign in", "Запускать TaskbarKit при входе в Windows");
    }

    private void OnLanguageChanged(object sender, SelectionChangedEventArgs args)
    {
        int index = LanguagePicker.SelectedIndex;
        if (state != null && index >= 0 && languageKeys[index] != state.Language)
            Send(new Edit("language", Value: languageKeys[index]));
    }

    private void Apply(Snapshot next)
    {
        var previous = state;
        var added = previous == null ? null : next.Cards.FirstOrDefault(c => !previous.Cards.Any(old=>old.Key==c.Key));
        bool languageChanged = previous?.Locale != next.Locale;
        if (languageChanged)
        {
            Strings.Locale = next.Locale;
            ApplyLanguage();
            inspector = null;
        }
        bool topology = languageChanged || previous == null || !previous.Monitors.SequenceEqual(next.Monitors) || previous.Start != next.Start
            || !previous.Panels.Select(PanelSignature).SequenceEqual(next.Panels.Select(PanelSignature));
        bool rebuild = topology || previous == null || !previous.Library.SequenceEqual(next.Library)
            || !previous.Cards.Select(c => (c.Key,c.Panel,c.Slot,c.Battery,c.Spacer,c.FullHeightOnly,c.Separator)).SequenceEqual(next.Cards.Select(c => (c.Key,c.Panel,c.Slot,c.Battery,c.Spacer,c.FullHeightOnly,c.Separator)));
        state = next;
        if (previous == null) SettingsMenu.IsEnabled = true;
        LanguagePicker.SelectedIndex = Array.IndexOf(languageKeys, next.Language);
        if (rebuild)
        {
            reorder.Cancel();
            syncingPanels=true;
            var newPanel=previous==null ? null : next.Panels.FirstOrDefault(p=>!previous.Panels.Any(old=>old.Id==p.Id));
            var current=next.Cards.FirstOrDefault(c=>c.Key==selected);
            int? target=newPanel?.Id ?? added?.Panel ?? current?.Panel ?? next.Panels.FirstOrDefault(p=>p.Id==panelId)?.Id ?? next.Panels.FirstOrDefault()?.Id;
            SelectPanel(target);
            selected=newPanel != null ? null : added?.Key ?? (current?.Panel==target ? current?.Key : null);
            syncingPanels=false;
        }
        ClockLabel.Text = DateTime.Now.ToString("HH:mm");
        foreach (var card in next.Cards) UpdateTile(card);
        ShowInspector();
        if (!previewRefresh.IsEnabled) previewRefresh.Start();
        Startup.IsEnabled = next.Startup.HasValue;
        Startup.IsOn = next.Startup == true;
        if (next.Error != null) ShowError(next.Error);
        else if (next.Message != null) ShowNotice(next.Message, InfoBarSeverity.Success);
        else if (Notice.Severity == InfoBarSeverity.Error) Notice.IsOpen = false;
    }

    private async void OnImportSettings(object sender, RoutedEventArgs args) => await TransferSettings(importing: true);

    private async void OnExportSettings(object sender, RoutedEventArgs args) => await TransferSettings(importing: false);

    private async Task TransferSettings(bool importing)
    {
        SettingsMenu.IsEnabled = false;
        try
        {
            string folder = await Task.Run(() =>
            {
                string documents = Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments, Environment.SpecialFolderOption.DoNotVerify);
                if (string.IsNullOrEmpty(documents))
                    throw new IOException(Strings.Pick("The Documents folder is unavailable.", "Папка «Документы» недоступна."));
                return Directory.CreateDirectory(Path.Combine(documents, "TaskbarKit")).FullName;
            });
            if (closed) return;

            if (!importing)
            {
                string date = DateTime.Now.ToString("yyyy-MM-dd", CultureInfo.InvariantCulture);
                Send(new Edit("export-settings", Value: Path.Combine(folder, $"TaskbarKit-{date}.json")));
                return;
            }

            var picker = new FileOpenPicker(AppWindow.Id)
            {
                SuggestedFolder = folder,
                Title = Strings.Pick("Import settings", "Импорт настроек")
            };
            picker.FileTypeFilter.Add(".json");
            var file = await picker.PickSingleFileAsync();
            if (closed || file == null) return;
            var dialog = new ContentDialog
            {
                XamlRoot = Page.XamlRoot,
                Title = Strings.Pick("Import settings?", "Импортировать настройки?"),
                Content = Strings.Pick("The file will replace your layout, language, device settings, and weather city.",
                    "Файл заменит раскладку, язык, настройки устройств и город для погоды."),
                PrimaryButtonText = Strings.Pick("Import", "Импортировать"),
                CloseButtonText = Strings.Pick("Cancel", "Отмена"),
                DefaultButton = ContentDialogButton.Close
            };
            if (await dialog.ShowAsync() == ContentDialogResult.Primary && !closed)
                Send(new Edit("import-settings", Value: file.Path));
        }
        catch (Exception e) { ShowError(e.Message); }
        finally { if (!closed) SettingsMenu.IsEnabled = true; }
    }

    private static string PanelSignature(PanelOptions p) => $"{p.Id}|{p.Name}|{p.Right}|{p.Align}|{p.Scope}|{string.Join(";",p.Screens)}";
    private static bool PanelVisible(PanelOptions p, Choice m, Choice[] monitors) =>
        p.Scope == "all" || (p.Scope == "primary" ? m == monitors.FirstOrDefault() : p.Screens.Contains(m.Key));

    private void SelectPanel(int? id)
    {
        if (state==null) return;
        if (id!=panelId) selected=null;
        panelId=id;
        syncingPanels=true;
        tiles.Clear(); strips.Clear(); reorder.Zones.Clear(); PanelList.Children.Clear();
        if (state.Panels.FirstOrDefault(p=>p.Id==id) is {} panel) BuildPanel(panel);
        DrawMap();
        foreach(var c in state.Cards) UpdateTile(c);
        ShowInspector();
        syncingPanels=false;
    }

    private void DrawMap()
    {
        TaskbarMap.Children.Clear(); TaskbarMap.ColumnDefinitions.Clear();
        var panels=state!.Panels;
        var ids=panels.Where(p=>!p.Right).Select(p=>p.Id).ToList();
        ids.Insert(state?.Start==0 ? 0 : ids.Count,-1);
        ids.AddRange(panels.Where(p=>p.Right).Select(p=>p.Id));
        foreach(var id in ids) {
            var active=id==panelId;
            var text=id==-1 ? Strings.Pick("Start and apps", "Пуск и приложения") : PanelName(id);
            var block=new Border {Tag=id, Padding=new Thickness(4), CornerRadius=new CornerRadius(5),
                BorderThickness=new Thickness(2),
                BorderBrush=(Brush)Application.Current.Resources[active?"AccentFillColorDefaultBrush":"CardStrokeColorDefaultBrush"],
                Background=(Brush)Application.Current.Resources[active?"AccentFillColorTertiaryBrush":"ControlFillColorSecondaryBrush"],
                Child=id < 0
                    ? new ContentControl { ContentTemplate=(DataTemplate)Page.Resources["StartAndAppsIcons"], Content=text,
                        IsTabStop=false, HorizontalContentAlignment=HorizontalAlignment.Stretch, VerticalContentAlignment=VerticalAlignment.Center }
                    : new TextBlock {Text=text,HorizontalAlignment=HorizontalAlignment.Stretch,TextAlignment=TextAlignment.Center,VerticalAlignment=VerticalAlignment.Center,TextTrimming=TextTrimming.CharacterEllipsis}};
            if (id < 0) AutomationProperties.SetName(block.Child, text);
            ToolTipService.SetToolTip(block,id<0 ? text : text+Strings.Pick(" · Double-click to rename", " · Двойное нажатие для переименования"));
            if (id >= 0)
            {
                var menu = new MenuFlyout();
                var clone = new MenuFlyoutItem { Text = Strings.Pick("Clone panel", "Клонировать панель") };
                clone.Click += (_, _) => Send(new Edit("panel-clone", Panel: id));
                var remove = new MenuFlyoutItem { Text = Strings.Pick("Remove panel", "Удалить панель") };
                remove.Click += async (_, _) => await RemovePanel(id);
                menu.Items.Add(clone);
                menu.Items.Add(remove);
                block.ContextFlyout = menu;
            }
            TaskbarMap.ColumnDefinitions.Add(new ColumnDefinition {Width=new GridLength(1,GridUnitType.Star)});
            Grid.SetColumn(block,TaskbarMap.Children.Count);TaskbarMap.Children.Add(block);
            reorder.BindBlock(block,id,TaskbarMap,id<0 ? null : ()=>TapPanel(id));
        }
    }

    [DllImport("user32.dll")]
    private static extern uint GetDoubleClickTime();
    private int? lastTappedPanel;
    private long lastTapTime;
    private Windows.Foundation.Point lastTapPoint;
    private bool renaming;

    private async void TapPanel(int id)
    {
        if (renaming) return;
        var now=Environment.TickCount64;
        var point=reorder.LastTapPoint;
        bool twice=lastTappedPanel==id && now-lastTapTime<=GetDoubleClickTime()
            && Math.Abs(point.X-lastTapPoint.X)<=8 && Math.Abs(point.Y-lastTapPoint.Y)<=8;
        lastTappedPanel=twice ? null : id;
        lastTapTime=now;
        lastTapPoint=point;
        if (panelId!=id) SelectPanel(id);
        if (!twice) return;
        renaming=true;
        try {
            var input=new TextBox {Header=Strings.Pick("Panel name", "Название панели"),Text=PanelName(id)};
            var dialog=new ContentDialog { XamlRoot=Page.XamlRoot,Title=Strings.Pick("Rename panel", "Переименовать панель"),Content=input,
                PrimaryButtonText=Strings.Pick("Save", "Сохранить"),CloseButtonText=Strings.Pick("Cancel", "Отмена"),DefaultButton=ContentDialogButton.Primary };
            input.TextChanged+=(_,_)=>dialog.IsPrimaryButtonEnabled=!string.IsNullOrWhiteSpace(input.Text);
            dialog.Opened+=(_,_)=>{input.Focus(FocusState.Programmatic);input.SelectAll();};
            if (await dialog.ShowAsync()==ContentDialogResult.Primary)
                Send(new Edit("panel","name",input.Text.Trim(),Panel:id));
        } finally {renaming=false;}
    }

    private async Task RemovePanel(int id)
    {
        int count = state!.Cards.Count(c => c.Panel == id);
        if (count > 0)
        {
            var dialog = new ContentDialog {
                XamlRoot = Page.XamlRoot, Title = Strings.Pick($"Remove panel “{PanelName(id)}”?", $"Удалить панель «{PanelName(id)}»?"),
                Content = Strings.Pick($"Removing this panel will also remove its widgets ({count}).", $"Вместе с панелью будут удалены все её виджеты ({count})."),
                PrimaryButtonText = Strings.Pick("Remove", "Удалить"), CloseButtonText = Strings.Pick("Cancel", "Отмена"),
                DefaultButton = ContentDialogButton.Close
            };
            if (await dialog.ShowAsync() != ContentDialogResult.Primary) return;
        }
        Send(new Edit("panel-remove", Panel: id));
    }

    private void BuildPanel(PanelOptions p)
    {
        var section=new StackPanel {Spacing=6};
        PanelList.Children.Add(section);
        var header=new StackPanel {Orientation=Orientation.Horizontal,Spacing=8};
        section.Children.Add(header);
        section.Children.Insert(0,new TextBlock {Text=PanelName(p.Id),TextWrapping=TextWrapping.Wrap,Style=(Style)Application.Current.Resources["BodyStrongTextBlockStyle"]});
        var screenOptions = new StackPanel { Spacing = 4 };
        var screens = new Flyout { Content = screenOptions };
        void AddSwitch(string label, bool enabled, Action<bool> change)
        {
            var toggle = new ToggleSwitch { OnContent = label, OffContent = label, IsOn = enabled };
            AutomationProperties.SetName(toggle, label);
            toggle.Toggled += (_, _) => { screens.Hide(); change(toggle.IsOn); };
            screenOptions.Children.Add(toggle);
        }
        void SelectScreens(string[] ids) => Send(new Edit("panel", "screens",
            System.Text.Json.JsonSerializer.Serialize(ids, Protocol.Default.StringArray), Panel: p.Id));
        void SetScope(string scope, bool enabled)
        {
            if (enabled)
                Send(new Edit("panel", "screens", System.Text.Json.JsonSerializer.Serialize(scope, Protocol.Default.String), Panel: p.Id));
            else
                SelectScreens([]);
        }
        AddSwitch(Strings.Pick("All displays", "Все экраны"), p.Scope == "all", on => SetScope("all", on));
        AddSwitch(Strings.Pick("Primary display", "Основной экран"), p.Scope == "primary", on => SetScope("primary", on));
        foreach (var m in state!.Monitors)
        {
            AddSwitch(m.Label, PanelVisible(p, m, state.Monitors), on => {
                var ids = (p.Scope == "selected" ? p.Screens : state.Monitors.Where(x => PanelVisible(p, x, state.Monitors)).Select(x => x.Key)).ToHashSet();
                if (on) ids.Add(m.Key); else ids.Remove(m.Key);
                SelectScreens(ids.ToArray());
            });
        }
        foreach (var key in p.Screens.Where(id => !state.Monitors.Any(m => m.Key == id)))
        {
            AddSwitch(Strings.Pick($"Disconnected display · {key}", $"Отключённый экран · {key}"), true,
                _ => SelectScreens(p.Screens.Where(k => k != key).ToArray()));
        }
        var active=state.Monitors.Where(m=>PanelVisible(p,m,state.Monitors)).Select(m=>m.Label.Split('·')[0].Trim()).ToArray();
        header.Children.Add(new DropDownButton {Content=p.Scope=="all" ? Strings.Pick("All displays", "Все экраны") : p.Scope=="primary" ? Strings.Pick("Primary display", "Основной экран") : active.Length==0 ? Strings.Pick("Select displays", "Выбрать экраны") : string.Join(", ",active), Flyout=screens});
        var align=new ComboBox();
        AutomationProperties.SetName(align,Strings.Pick("Alignment · ", "Выравнивание · ")+PanelName(p.Id));
        foreach(var label in new[]{Strings.Pick("Left", "Слева"),Strings.Pick("Right", "Справа"),Strings.Pick("Center", "По центру"),Strings.Pick("Space evenly", "Равномерно"),Strings.Pick("Space between", "Между краями")}) align.Items.Add(label);
        align.SelectedIndex=Array.IndexOf(alignKeys,p.Align);
        align.SelectionChanged+=(_,_)=>{if(!syncingPanels && align.SelectedIndex>=0) Send(new Edit("panel","align",alignKeys[align.SelectedIndex],Panel:p.Id));};
        header.Children.Add(align);
        var library=new MenuFlyout();
        foreach (var group in state.Library.GroupBy(c=>c.Group ?? c.Key)) {
            var first=group.First();
            if(first.Group==null && first.Reading==null) library.Items.Add(AddItem(first.Label,first.Key,null,p.Id));
            else {
                var menu=new MenuFlyoutSubItem {Text=first.Group ?? first.Label};
                foreach(var c in group) menu.Items.Add(AddItem(c.Reading?.Label ?? c.Label,c.Key,c.Reading?.Key,p.Id));
                library.Items.Add(menu);
            }
        }
        header.Children.Add(new DropDownButton {Content=Strings.Pick("Add widget", "Добавить виджет"),Flyout=library});
        if(state.Panels.Length>1 && !state.Cards.Any(c=>c.Panel==p.Id)) {
            var remove=new Button {Content=Strings.Pick("Remove panel", "Удалить панель")};
            remove.Click+=(_,_)=>Send(new Edit("panel-remove",Panel:p.Id));header.Children.Add(remove);
        }
        var strip=new StackPanel {Tag=p.Id,Orientation=Orientation.Horizontal, Height=66,Spacing=3,Padding=new Thickness(4,2,4,2),Background=new SolidColorBrush(Microsoft.UI.Colors.Transparent)};
        var view=new ScrollViewer {Content=strip,HorizontalScrollMode=ScrollMode.Enabled,HorizontalScrollBarVisibility=ScrollBarVisibility.Auto,VerticalScrollMode=ScrollMode.Disabled,VerticalScrollBarVisibility=ScrollBarVisibility.Disabled};
        section.Children.Add(new Border {Child=view,BorderThickness=new Thickness(1),CornerRadius=new CornerRadius(6),BorderBrush=(Brush)Application.Current.Resources["CardStrokeColorDefaultBrush"]});
        strips.Add(p.Id,strip);reorder.Zones.Add((strip,view));DrawStrip(strip,p.Id);
    }

    private void OnAddPanel(object sender,RoutedEventArgs e) => Send(new Edit("panel-add"));

    private static void AlignPreview(StackPanel strip, ScrollViewer view, string align)
    {
        const double margin = 4, minimumGap = 3;
        var columns = strip.Children.OfType<Grid>().ToArray();
        if (columns.Length == 0) return;
        var free = Math.Max(0, view.ActualWidth - 2*margin - columns.Sum(c => c.ActualWidth) - (columns.Length-1)*minimumGap);
        var distributed = align switch {
            "space-evenly" => free / (columns.Length+1),
            "space-between" when columns.Length > 1 => free / (columns.Length-1),
            _ => 0
        };
        var padding = margin + (align == "space-evenly" ? distributed : 0);
        var alignment = align switch { "right" => HorizontalAlignment.Right, "center" => HorizontalAlignment.Center, _ => HorizontalAlignment.Left };
        if (strip.HorizontalAlignment != alignment) strip.HorizontalAlignment = alignment;
        if (Math.Abs(strip.Padding.Left-padding) > 0.1) strip.Padding = new Thickness(padding,2,padding,2);
        if (Math.Abs(strip.Spacing-minimumGap-distributed) > 0.1) strip.Spacing = minimumGap + distributed;
    }

    private void DrawStrip(StackPanel panel, int id)
    {
        panel.Children.Clear();
        Grid? column = null;
        foreach (var card in state!.Cards.Where(c => c.Panel == id))
        {
            if (column == null || card.Slot != "joined")
            {
                column = new Grid { RowSpacing = 2 };
                column.RowDefinitions.Add(new RowDefinition());
                column.RowDefinitions.Add(new RowDefinition());
                panel.Children.Add(column);
            }
            var grip = new Grid { Background = new SolidColorBrush(Microsoft.UI.Colors.Transparent) };
            grip.Children.Add(new Image { Stretch = Stretch.Fill, VerticalAlignment = VerticalAlignment.Center,
                HorizontalAlignment = HorizontalAlignment.Center });
            grip.Children.Add(new TextBlock { Text = card.Spacer ? "↔" : card.Battery ? card.Label : "—",
                VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center });
            var button = new Button { Content = grip, Tag = card, MinWidth = card.Spacer ? 24 : 52, MinHeight = 0,
                HorizontalContentAlignment = HorizontalAlignment.Stretch, VerticalContentAlignment = VerticalAlignment.Stretch,
                Padding = new Thickness(6,0,6,0), CornerRadius = new CornerRadius(4), BorderThickness = new Thickness(1),
                HorizontalAlignment = HorizontalAlignment.Stretch, VerticalAlignment = VerticalAlignment.Stretch };
            if (card.Slot == "full") Grid.SetRowSpan(button,2);
            else if (card.Slot != "upper") Grid.SetRow(button,1);
            var menu = new MenuFlyout();
            var remove = new MenuFlyoutItem { Text = Strings.Pick("Remove widget", "Удалить виджет") };
            remove.Click += (_, _) => Send(new Edit("remove", card.Key));
            menu.Items.Add(remove);
            button.ContextFlyout = menu;
            column.Children.Add(button);
            tiles.Add(card.Key, button);
            void Select() { selected = card.Key; foreach (var c in state.Cards) UpdateTile(c); ShowInspector(); }
            button.Click += (_, _) => Select();
            reorder.BindWidget(grip, card.Key, card.FullHeightOnly,card.Slot, Select);
            button.KeyDown += (_, args) => MoveWithKeyboard(card.Key, args);
        }
        if (column == null)
            panel.Children.Add(new TextBlock { Text = Strings.Pick("Drag a widget here", "Перетащите сюда виджет"), Margin = new Thickness(8),
                VerticalAlignment = VerticalAlignment.Center, Opacity = 0.65 });
    }

    private void UpdateTile(Card card)
    {
        if (!tiles.TryGetValue(card.Key,out var tile)) return;
        var previous = (Card)tile.Tag;
        tile.Tag = card;
        var grip = (Grid)tile.Content;
        var image = (Image)grip.Children[0];
        var fallback = (TextBlock)grip.Children[1];
        var preview = card.Preview;
        image.Visibility = preview == null ? Visibility.Collapsed : Visibility.Visible;
        fallback.Visibility = preview == null ? Visibility.Visible : Visibility.Collapsed;
        if (preview != null && (image.Source == null || previous.Preview is not { } last ||
            last.Width != preview.Width || last.Height != preview.Height || last.Dpi != preview.Dpi ||
            !preview.Pixels.AsSpan().SequenceEqual(last.Pixels)))
        {
            var bitmap = new WriteableBitmap(preview.Width, preview.Height);
            using (var stream = bitmap.PixelBuffer.AsStream())
                stream.Write(MemoryMarshal.AsBytes(preview.Pixels.AsSpan()));
            bitmap.Invalidate();
            image.Source = bitmap;
            image.Width = 96.0 * preview.Width / preview.Dpi;
            image.Height = 96.0 * preview.Height / preview.Dpi;
            tile.RequestedTheme = preview.Light ? ElementTheme.Light : ElementTheme.Dark;
            tile.Background = new SolidColorBrush(preview.Light ? Microsoft.UI.ColorHelper.FromArgb(255,244,244,244) :
                Microsoft.UI.ColorHelper.FromArgb(255,47,47,47));
        }
        tile.Opacity = card.Enabled ? 1 : 0.5;
        if (selected == card.Key) tile.BorderBrush = (Brush)Application.Current.Resources["AccentFillColorDefaultBrush"];
        else tile.ClearValue(Control.BorderBrushProperty);
        ToolTipService.SetToolTip(tile, card.Label);
        AutomationProperties.SetName(tile, card.Label);
    }

    private void ShowInspector()
    {
        var card = state?.Cards.FirstOrDefault(c => c.Key == selected && c.Panel==panelId);
        if (card == null) { Inspector.Children.Clear(); inspector = null; return; }
        if (inspector?.Model.Key == card.Key && inspector.Model.Fields.Select(f => f.Key).SequenceEqual(card.Fields.Select(f => f.Key)))
        {
            inspector.Update(card);
            return;
        }
        Inspector.Children.Clear();
        inspector = new WidgetCard(card, Send, reorder);
        Inspector.Children.Add(inspector);
    }

    private void MoveWithKeyboard(string key, KeyRoutedEventArgs e)
    {
        if (state == null || !InputKeyboardSource.GetKeyStateForCurrentThread(VirtualKey.Control).HasFlag(CoreVirtualKeyStates.Down)) return;
        var card = state.Cards.First(c => c.Key == key);
        var side = state.Cards.Where(c => c.Panel == card.Panel).ToList();
        var columns = side.Where(c => c.Slot != "joined").ToList();
        int at = side.IndexOf(card);
        var head = card.Slot == "joined" ? side[at-1] : card;
        int col = columns.IndexOf(head);
        string row = card.Slot == "joined" ? "lower" : card.Slot;
        string? partner = card.Slot == "joined" ? head.Key : side.ElementAtOrDefault(at+1) is { Slot: "joined" } lower ? lower.Key : null;
        string? next = columns.ElementAtOrDefault(col+1)?.Key;
        Edit? edit = e.Key switch {
            VirtualKey.Left when col > 0 => new("move",key,Panel:card.Panel,Before:columns[col-1].Key,Slot:row),
            VirtualKey.Right when col+1 < columns.Count => new("move",key,Panel:card.Panel,Before:columns.ElementAtOrDefault(col+2)?.Key,Slot:row),
            VirtualKey.Up or VirtualKey.Down when !card.FullHeightOnly => new("move",key,Panel:card.Panel,
                Before:partner == null ? next : null,Target:partner,Slot:e.Key == VirtualKey.Up ? "upper" : "lower"),
            VirtualKey.Enter when !card.FullHeightOnly => new("move",key,Panel:card.Panel,Before:next,Slot:"full"),
            VirtualKey.Tab => new("move",key,Panel:state.Panels[(Array.FindIndex(state.Panels,p=>p.Id==card.Panel)+1)%state.Panels.Length].Id,Slot:row),
            _ => null
        };
        if (edit != null) { selected = key; Send(edit); e.Handled = true; }
    }

    private void OnSensorSetup(object sender, RoutedEventArgs e) => Send(new Edit("sensor"));

    private void OnStartup(object sender, RoutedEventArgs e)
    {
        if (state?.Startup is bool enabled && enabled != Startup.IsOn)
            Send(new Edit("startup", Enabled: Startup.IsOn));
    }

    private void OnKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.Escape) { if (!reorder.Cancel()) Close(); e.Handled = true; return; }
    }
}
