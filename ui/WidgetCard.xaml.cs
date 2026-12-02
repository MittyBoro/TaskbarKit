using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.ApplicationModel.DataTransfer;

namespace TaskbarKit.Editor;

public sealed partial class WidgetCard : UserControl
{
    private readonly Action<Edit> send;
    private readonly Dictionary<string, ComboBox> fields = new();
    private readonly Dictionary<string, CheckBox> checks = new();
    private bool syncing;
    private Button? deviceTarget;
    internal Card Model { get; private set; }
    internal static WidgetCard? Dragged { get; private set; }
    internal bool Expanded { get => Details.IsExpanded; set => Details.IsExpanded = value; }

    internal WidgetCard(Card model, Action<Edit> send)
    {
        this.send = send;
        Model = model;
        InitializeComponent();
        Icon.Glyph = model.Glyph;
        NameLabel.Text = model.Label;
        AutomationProperties.SetName(Details, model.Label);
        AutomationProperties.SetName(VisibilitySwitch, model.Label);
        foreach (var field in model.Fields)
        {
            if (field.Checkbox)
            {
                var check = new CheckBox { Content = field.Label };
                check.Click += (_, _) => send(new Edit("option", field.Key, check.IsChecked == true ? "on" : "off"));
                checks.Add(field.Key, check);
                Options.Children.Add(check);
                continue;
            }
            var combo = new ComboBox { Header = field.Label, HorizontalAlignment = HorizontalAlignment.Stretch };
            foreach (var option in field.Choices) combo.Items.Add(option.Label);
            combo.SelectionChanged += (_, _) =>
            {
                if (!syncing && combo.SelectedIndex >= 0)
                    send(new Edit("option", field.Key, Model.Fields.First(f => f.Key == field.Key).Choices[combo.SelectedIndex].Key));
            };
            fields.Add(field.Key, combo);
            Options.Children.Add(combo);
        }
        if (model.Sensor)
        {
            var button = new Button { Content = "Включить датчик AMD Ryzen" };
            button.Click += (_, _) => send(new Edit("sensor"));
            Options.Children.Add(button);
        }
        Update(model);
    }

    internal void Update(Card model)
    {
        syncing = true;
        try
        {
            var devices = model.Devices ?? [];
            if (!Devices.Children.OfType<Button>().Select(row => (ChargeDevice)row.Tag).SequenceEqual(devices))
            {
                Devices.Children.Clear();
                foreach (var device in devices)
                    Devices.Children.Add(DeviceRow(device));
            }
            DeviceOrder.Visibility = devices.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
            var previous = Model;
            Model = model;
            VisibilitySwitch.IsOn = model.Enabled;
            foreach (var field in model.Fields)
            {
                if (field.Checkbox) checks[field.Key].IsChecked = field.Choices[field.Selected].Key == "on";
                else
                {
                    var combo = fields[field.Key];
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

    private Button DeviceRow(ChargeDevice device)
    {
        var content = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8, Padding = new Thickness(10, 5, 10, 5),
            Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Transparent) };
        content.Children.Add(new FontIcon { Glyph = "\uE700", FontSize = 12 });
        content.Children.Add(new TextBlock { Text = device.Name });
        var row = new Button {
            Content = content, Tag = device, HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch, Padding = new Thickness(0)
        };
        AutomationProperties.SetName(row, device.Name);
        // A captured pointer keeps this reorder inside the editor, including in elevated sessions.
        uint? pointer = null;
        content.AddHandler(PointerPressedEvent, new PointerEventHandler((_, args) => {
            if (pointer == null && args.GetCurrentPoint(row).Properties.IsLeftButtonPressed &&
                content.CapturePointer(args.Pointer))
            {
                pointer = args.Pointer.PointerId;
                args.Handled = true;
            }
        }), true);
        content.AddHandler(PointerMovedEvent, new PointerEventHandler((_, args) => {
            if (pointer != args.Pointer.PointerId) return;
            var target = DeviceAt(args.GetCurrentPoint(Devices).Position);
            MarkTarget(target == row ? null : target);
        }), true);
        content.AddHandler(PointerReleasedEvent, new PointerEventHandler((_, args) => {
            if (pointer != args.Pointer.PointerId) return;
            var target = DeviceAt(args.GetCurrentPoint(Devices).Position);
            pointer = null;
            MarkTarget(null);
            content.ReleasePointerCapture(args.Pointer);
            if (target?.Tag is ChargeDevice other && other.Id != device.Id)
                send(new Edit("move-device", device.Id, Target: other.Id));
            args.Handled = true;
        }), true);
        content.PointerCaptureLost += (_, _) => { pointer = null; MarkTarget(null); };
        row.KeyDown += (_, args) => {
            if (!Microsoft.UI.Input.InputKeyboardSource.GetKeyStateForCurrentThread(Windows.System.VirtualKey.Control)
                    .HasFlag(Windows.UI.Core.CoreVirtualKeyStates.Down)) return;
            int delta = args.Key switch { Windows.System.VirtualKey.Up => -1, Windows.System.VirtualKey.Down => 1, _ => 0 };
            if (delta == 0 || Model.Devices is not { } devices) return;
            int index = Array.IndexOf(devices, device) + delta;
            if (index >= 0 && index < devices.Length)
                send(new Edit("move-device", device.Id, Target: devices[index].Id));
            args.Handled = true;
        };
        return row;
    }

    private Button? DeviceAt(Windows.Foundation.Point point)
    {
        foreach (var row in Devices.Children.OfType<Button>())
        {
            var origin = row.TransformToVisual(Devices).TransformPoint(default);
            if (point.X >= origin.X && point.X < origin.X + row.ActualWidth &&
                point.Y >= origin.Y && point.Y < origin.Y + row.ActualHeight) return row;
        }
        return null;
    }

    private void MarkTarget(Button? row)
    {
        if (row == deviceTarget) return;
        deviceTarget?.ClearValue(BorderThicknessProperty);
        deviceTarget = row;
        if (row != null) row.BorderThickness = new Thickness(2);
    }

    private void OnToggled(object sender, RoutedEventArgs e)
    {
        if (!syncing && IsLoaded) send(new Edit("toggle", Model.Key, Enabled: VisibilitySwitch.IsOn));
    }

    private void OnDragStarting(UIElement sender, DragStartingEventArgs args)
    {
        Dragged = this;
        args.Data.SetText(Model.Key);
        args.AllowedOperations = DataPackageOperation.Move;
    }

    private void OnDragCompleted(UIElement sender, DropCompletedEventArgs args) => Dragged = null;
}
