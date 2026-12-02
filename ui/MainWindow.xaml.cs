using Microsoft.UI.Input;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using System.Runtime.InteropServices;
using Windows.ApplicationModel.DataTransfer;
using Windows.Graphics;
using Windows.System;
using Windows.UI.Core;

namespace TaskbarKit.Editor;

public sealed partial class MainWindow : Window
{
    private readonly Session session = new();
    private readonly Dictionary<string, WidgetCard> cards = new();
    private Snapshot? state;
    private bool closed;

    public MainWindow()
    {
        InitializeComponent();
        AppWindow.TitleBar.PreferredTheme = TitleBarTheme.UseDefaultAppMode;
        AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "taskbarkit.ico"));
        var area = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
        double scale = GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this)) / 96.0;
        int w = Math.Min(area.Width, (int)(920 * scale)), h = Math.Min(area.Height, (int)(630 * scale));
        AppWindow.MoveAndResize(new RectInt32(area.X + (area.Width-w)/2, area.Y + (area.Height-h)/2, w, h));
        Closed += (_, _) => closed = true;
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
    {
        if (closed) return;
        Notice.Message = message;
        Notice.IsOpen = true;
    }

    private void Send(Edit command)
    {
        try { session.Send(command); }
        catch (IOException e) { ShowError(e.Message); }
    }

    private void Apply(Snapshot next)
    {
        bool moved = state == null || !state.Cards.Select(c => (c.Key, c.Right))
            .SequenceEqual(next.Cards.Select(c => (c.Key, c.Right)));
        state = next;
        if (moved)
        {
            var expanded = cards.Values.Where(c => c.Expanded).Select(c => c.Model.Key).ToHashSet();
            // The first child of each column is its heading.
            foreach (var panel in new[] { LeftZone, RightZone })
                while (panel.Children.Count > 1) panel.Children.RemoveAt(panel.Children.Count - 1);
            cards.Clear();
            foreach (var model in next.Cards)
            {
                var card = new WidgetCard(model, Send) { Expanded = expanded.Contains(model.Key) };
                cards.Add(model.Key, card);
                (model.Right ? RightZone : LeftZone).Children.Add(card);
            }
            foreach (var panel in new[] { LeftZone, RightZone })
                if (panel.Children.Count == 1) panel.Children.Add(new TextBlock { Text = "Перетащите сюда виджет", Margin = new Thickness(8) });
        }
        else foreach (var model in next.Cards) cards[model.Key].Update(model);
        Startup.IsEnabled = next.Startup.HasValue;
        Startup.IsChecked = next.Startup;
        if (next.Error != null) ShowError(next.Error);
        else Notice.IsOpen = false;
    }

    private void OnStartup(object sender, RoutedEventArgs e) => Send(new Edit("startup", Enabled: Startup.IsChecked == true));

    private static WidgetCard? Before(StackPanel panel, DragEventArgs e)
    {
        double y = e.GetPosition(panel).Y;
        return panel.Children.OfType<WidgetCard>().FirstOrDefault(c =>
            y < c.TransformToVisual(panel).TransformPoint(default).Y + c.ActualHeight / 2);
    }

    private void OnDragOver(object sender, DragEventArgs e)
    {
        if (WidgetCard.Dragged == null) return;
        var panel = (StackPanel)sender;
        e.AcceptedOperation = DataPackageOperation.Move;
        e.DragUIOverride.Caption = Before(panel, e) is { } next ? "Перед «" + next.Model.Label + "»" : "В конец";
        e.Handled = true;
    }

    private void OnDrop(object sender, DragEventArgs e)
    {
        if (WidgetCard.Dragged is not { } card) return;
        var panel = (StackPanel)sender;
        Send(new Edit("move", card.Model.Key, Right: panel == RightZone, Before: Before(panel,e)?.Model.Key));
        e.Handled = true;
    }

    private void OnKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.Escape) { Close(); return; }
        if (state == null || !InputKeyboardSource.GetKeyStateForCurrentThread(VirtualKey.Control).HasFlag(CoreVirtualKeyStates.Down)) return;
        DependencyObject? item = e.OriginalSource as DependencyObject;
        while (item != null && item is not WidgetCard) item = VisualTreeHelper.GetParent(item);
        if (item is not WidgetCard card) return;
        var model = card.Model;
        var group = state.Cards.Where(c => c.Right == model.Right).ToList();
        int i = group.FindIndex(c => c.Key == model.Key);
        Edit? edit = e.Key switch {
            VirtualKey.Left when model.Right => new("move", model.Key, Right: false),
            VirtualKey.Right when !model.Right => new("move", model.Key, Right: true),
            VirtualKey.Up when i > 0 => new("move", model.Key, Right: model.Right, Before: group[i-1].Key),
            VirtualKey.Down when i+1 < group.Count => new("move", model.Key, Right: model.Right, Before: group.ElementAtOrDefault(i+2)?.Key),
            _ => null
        };
        if (edit != null) { Send(edit); e.Handled = true; }
    }
}
