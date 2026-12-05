using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;

namespace TaskbarKit.Editor;

public sealed partial class WidgetCard : UserControl
{
    private readonly Action<Edit> send;
    private readonly Dictionary<string, (ComboBox Control, Border Row)> fields = new();
    private readonly Dictionary<string, (ToggleSwitch Control, Border Row)> toggles = new();
    private bool syncing;
    private readonly Reorder reorder;
    internal Card Model { get; private set; }
    private StackPanel DeviceList => Model.SortedBattery ? SelectionRows : Devices;

    internal WidgetCard(Card model, Action<Edit> send, Reorder reorder)
    {
        this.send = send;
        this.reorder = reorder;
        Model = model;
        InitializeComponent();
        VisibilitySwitch.Header = Strings.Pick("Show on taskbar", "Показывать на панели");
        VisibilitySwitch.OnContent = Strings.Pick("On", "Вкл.");
        VisibilitySwitch.OffContent = Strings.Pick("Off", "Выкл.");
        OrderLabel.Text = Strings.Pick("Device order", "Порядок устройств");
        DeviceSelection.Header = Strings.Pick("Select devices", "Выбор устройств");
        Icon.Glyph = model.Glyph;
        NameLabel.Text = model.Label;
        AutomationProperties.SetName(VisibilitySwitch, model.Label);
        foreach (var field in model.Fields)
        {
            if (field.Toggle)
            {
                var toggle = new ToggleSwitch { OnContent = field.Label, OffContent = field.Label };
                AutomationProperties.SetName(toggle, field.Label);
                toggle.Toggled += (_, _) => {
                    if (!syncing) send(new Edit("option", Model.Key, toggle.IsOn ? "on" : "off", Target: field.Key));
                };
                var toggleRow = CardRow(toggle);
                toggles.Add(field.Key, (toggle, toggleRow));
                Options.Children.Add(toggleRow);
                continue;
            }
            var row = new Grid {ColumnSpacing=16};
            row.ColumnDefinitions.Add(new ColumnDefinition());
            row.ColumnDefinitions.Add(new ColumnDefinition { Width=GridLength.Auto });
            row.Children.Add(new TextBlock {Text=field.Label,VerticalAlignment=VerticalAlignment.Center,TextWrapping=TextWrapping.Wrap});
            var combo = new ComboBox {MinWidth=160,MaxWidth=320};
            AutomationProperties.SetName(combo,field.Label);
            Grid.SetColumn(combo,1);
            row.Children.Add(combo);
            foreach (var option in field.Choices) combo.Items.Add(option.Label);
            combo.SelectionChanged += (_, _) =>
            {
                if (!syncing && combo.SelectedIndex >= 0)
                    send(new Edit("option", Model.Key, Model.Fields.First(f => f.Key == field.Key).Choices[combo.SelectedIndex].Key, Target: field.Key));
            };
            var fieldRow = CardRow(row);
            fields.Add(field.Key, (combo, fieldRow));
            Options.Children.Add(fieldRow);
        }
        var remove = new Button { Content = Strings.Pick("Remove from panel", "Убрать с панели") };
        remove.Click += (_, _) => send(new Edit("remove", Model.Key));
        Options.Children.Add(CardRow(remove));
        Update(model);
    }

    private static Border CardRow(UIElement control) => new() {Child=control,Style=(Style)Application.Current.Resources["SettingsCard"]};

    internal void Update(Card model)
    {
        syncing = true;
        try
        {
            var devices = model.Devices ?? [];
            var rows = DeviceList.Children.OfType<Grid>();
            if (!rows.Select(row => ((ChargeDevice)row.Tag).Id).SequenceEqual(devices.Select(d => d.Id))
                || !rows.Select(row => ((ChargeDevice)row.Tag).Name).SequenceEqual(devices.Select(d => d.Name)))
            {
                DeviceList.Children.Clear();
                foreach (var device in devices)
                    DeviceList.Children.Add(DeviceRow(device));
            }
            foreach (var (row, device) in rows.Zip(devices))
            {
                row.Tag = device;
                ((ToggleSwitch)row.Children[0]).IsOn = device.Visible;
            }
            DeviceOrder.Visibility = devices.Length > 0 && !model.SortedBattery ? Visibility.Visible : Visibility.Collapsed;
            DeviceSelection.Visibility = devices.Length > 0 && model.SortedBattery ? Visibility.Visible : Visibility.Collapsed;
            var previous = Model;
            Model = model;
            Icon.Glyph = model.Glyph;
            NameLabel.Text = model.Label;
            AutomationProperties.SetName(VisibilitySwitch, model.Label);
            VisibilitySwitch.IsOn = model.Enabled;
            foreach (var field in model.Fields)
            {
                if (field.Toggle)
                {
                    var (toggle, toggleRow) = toggles[field.Key];
                    toggle.IsOn = field.Choices[field.Selected].Key == "on";
                    toggleRow.Visibility = field.Hidden ? Visibility.Collapsed : Visibility.Visible;
                }
                else
                {
                    var (combo, row) = fields[field.Key];
                    row.Visibility = field.Hidden ? Visibility.Collapsed : Visibility.Visible;
                    if (!previous.Fields.First(f => f.Key == field.Key).Choices.SequenceEqual(field.Choices))
                    {
                        combo.Items.Clear();
                        foreach (var choice in field.Choices) combo.Items.Add(choice.Label);
                    }
                    combo.SelectedIndex = field.Selected;
                }
            }
        }
        finally { syncing = false; }
    }

    private Grid DeviceRow(ChargeDevice device)
    {
        var row = new Grid { Tag = device, ColumnSpacing = 4 };
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        row.ColumnDefinitions.Add(new ColumnDefinition());
        var name = Model.SortedBattery ? device.Name : "";
        var toggle = new ToggleSwitch { MinWidth = 0, IsOn = device.Visible, OnContent = name, OffContent = name };
        AutomationProperties.SetName(toggle, device.Name);
        toggle.Toggled += (_, _) => {
            if (!syncing) send(new Edit("show-device", device.Id, Target: Model.Key, Enabled: toggle.IsOn));
        };
        row.Children.Add(toggle);
        if (Model.SortedBattery)
        {
            Grid.SetColumnSpan(toggle, 2);
            return row;
        }

        toggle.Padding = new Thickness(0);
        var handle = new Grid { ColumnSpacing = 8, MinHeight = 32, Background = new SolidColorBrush(Microsoft.UI.Colors.Transparent) };
        handle.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(24) });
        handle.ColumnDefinitions.Add(new ColumnDefinition());
        handle.Children.Add(new FontIcon { Glyph = "\uE700", FontSize = 12 });
        var label = new TextBlock { Text = device.Name, VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis };
        Grid.SetColumn(label, 1);
        handle.Children.Add(label);
        Grid.SetColumn(handle, 1);
        row.Children.Add(handle);
        ToolTipService.SetToolTip(handle, Strings.Pick("Drag device", "Перетащить устройство"));
        reorder.BindDevice(handle, row, Devices);
        row.KeyDown += (_, args) => {
            if (!Microsoft.UI.Input.InputKeyboardSource.GetKeyStateForCurrentThread(Windows.System.VirtualKey.Control)
                    .HasFlag(Windows.UI.Core.CoreVirtualKeyStates.Down)) return;
            int delta = args.Key switch { Windows.System.VirtualKey.Up => -1, Windows.System.VirtualKey.Down => 1, _ => 0 };
            if (delta == 0 || Model.Devices is not { } devices) return;
            int index = Array.FindIndex(devices, d => d.Id == device.Id) + delta;
            if (index >= 0 && index < devices.Length)
                send(new Edit("move-device", device.Id, Target: devices[index].Id));
            args.Handled = true;
        };
        return row;
    }

    private void OnToggled(object sender, RoutedEventArgs e)
    {
        if (!syncing && IsLoaded) send(new Edit("toggle", Model.Key, Enabled: VisibilitySwitch.IsOn));
    }

}
