using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.Foundation;

namespace TaskbarKit.Editor;

internal sealed class Reorder(ScrollViewer scroller,
    Canvas overlay, Border line, Action<Edit> send)
{
    internal readonly List<(StackPanel Panel, ScrollViewer View)> Zones = new();
    private FrameworkElement? handle;
    private Pointer? pointer;
    private Point start, position;
    private bool dragging;
    private Func<Point, Edit?>? locate;
    private DispatcherTimer? scrollTimer;

    internal Point LastTapPoint {get; private set;}

    internal bool Active => handle != null;

    internal void BindWidget(Grid grip, string key, bool fullHeightOnly, string currentSlot, Action select) =>
        Bind(grip, point =>
        {
            if (Map != null && Bounds(Map).Contains(point)) {
                var target=Map.Children.OfType<FrameworkElement>().FirstOrDefault(b => (int)b.Tag >= 0 && Bounds(b).Contains(point));
                if (target == null) return null;
                var box=Bounds(target); Mark(box.Left,box.Top,box.Height);
                return new Edit("move",key,Panel:(int)target.Tag,Slot:currentSlot=="joined" ? "lower" : currentSlot);
            }
            var zone = ZoneAt(point);
            if (zone == null) return null;
            var (panel, view) = zone.Value;
            var viewport = Bounds(view);
            var band = Bounds(panel);
            double y = (point.Y - band.Top) / Math.Max(1, band.Height);
            string slot = fullHeightOnly || (y >= 0.34 && y <= 0.66) ? "full" : y < 0.5 ? "upper" : "lower";
            var columns = panel.Children.OfType<Grid>().ToList();
            Grid? hit = columns.FirstOrDefault(c => point.X >= Bounds(c).Left && point.X <= Bounds(c).Right);
            string? partner = null;
            if (hit != null && slot != "full")
            {
                var rect = Bounds(hit);
                var members = Members(hit).Where(c => c.Key != key).ToArray();
                if (members.Length == 1 && !members[0].FullHeightOnly &&
                    point.X > rect.Left + 6 && point.X < rect.Right - 6)
                    partner = members[0].Key;
            }
            int insert = columns.FindIndex(c => point.X < Bounds(c).Left + Bounds(c).Width / 2);
            if (insert < 0) insert = columns.Count;
            string? before = columns.Skip(insert).SelectMany(Members).FirstOrDefault(c => c.Key != key)?.Key;
            double x = partner != null ? Bounds(hit!).Left : insert < columns.Count ? Bounds(columns[insert]).Left :
                columns.Count > 0 ? Bounds(columns[^1]).Right : point.X;
            double width = partner == null ? 16 : Bounds(hit!).Width;
            width = Math.Min(width, viewport.Width);
            x = Math.Clamp(x - (partner == null ? 8 : 0), viewport.Left, viewport.Right - width);
            Canvas.SetLeft(line, x);
            Canvas.SetTop(line, band.Top + (slot == "lower" ? band.Height / 2 : 0));
            line.Width = width;
            line.Height = slot == "full" ? band.Height : band.Height / 2;
            return new Edit("move", key, Panel: (int)panel.Tag, Before: partner == null ? before : null, Target: partner, Slot: slot);
        }, select);

    private static IEnumerable<Card> Members(Grid column) => column.Children.OfType<Button>().Select(b => (Card)b.Tag);
    private (StackPanel Panel, ScrollViewer View)? ZoneAt(Point p)
    {
        foreach (var zone in Zones) if (Bounds(zone.View).Contains(p)) return zone;
        return null;
    }

    internal Grid? Map { get; set; }
    internal void BindBlock(FrameworkElement grip, int id, Grid map, Action? clicked = null)
    {
        Bind(grip, point => {
            var area = Bounds(map);
            if (!area.Contains(point)) return null;
            var blocks = map.Children.OfType<FrameworkElement>().Where(b => (int)b.Tag != id).ToList();
            int insert = blocks.FindIndex(b => point.X < Bounds(b).Left + Bounds(b).Width / 2);
            if (insert < 0) insert = blocks.Count;
            if (id == -1) insert = point.X < area.Left + area.Width / 3 ? 0 : (blocks.Count+1)/2;
            var edge = insert == blocks.Count ? area.Right : Bounds(blocks[insert]).Left;
            Mark(Math.Clamp(edge,area.Left,area.Right-3),area.Top,area.Height);
            var order = blocks.Select(b => (int)b.Tag).ToList();
            order.Insert(insert,id);
            return new Edit("map-order", Order:order.ToArray());
        },clicked);
    }

    private void Mark(double x,double y,double height) {
        Canvas.SetLeft(line,x); Canvas.SetTop(line,y);
        line.Width=3; line.Height=height;
    }

    internal void BindDevice(FrameworkElement grip, Grid row, StackPanel panel) =>
        Bind(grip, point =>
        {
            var bounds = Bounds(panel);
            if (point.X < bounds.Left || point.X >= bounds.Right ||
                point.Y < bounds.Top - 5 || point.Y > bounds.Bottom + 5) return null;
            var rows = panel.Children.OfType<Grid>().ToList();
            int from = rows.IndexOf(row);
            int slot = Slot(rows, panel, point.Y);
            if (from < 0 || slot == from || slot == from + 1) return null;
            // The tray process moves to a device's index. Translate the indicated gap once.
            var target = rows[slot > from ? slot - 1 : slot];
            return new Edit("move-device", ((ChargeDevice)row.Tag).Id, Target: ((ChargeDevice)target.Tag).Id);
        });

    private Rect Bounds(FrameworkElement element) => element.TransformToVisual(overlay)
        .TransformBounds(new Rect(0, 0, element.ActualWidth, element.ActualHeight));

    private int Slot<T>(List<T> items, StackPanel panel, double y) where T : FrameworkElement
    {
        int index = items.FindIndex(item => { var r = Bounds(item); return y < r.Top + r.Height / 2; });
        if (index < 0) index = items.Count;
        var area = Bounds(panel);
        double edge = index < items.Count ? Bounds(items[index]).Top :
            items.Count > 0 ? Bounds(items[^1]).Bottom : Bounds((FrameworkElement)panel.Children[0]).Bottom + 6;
        Canvas.SetLeft(line, area.Left);
        Canvas.SetTop(line, Math.Clamp(edge - 1, 0, Math.Max(0, overlay.ActualHeight - 2)));
        line.Width = area.Width;
        line.Height = 2;
        return index;
    }

    private void Bind(FrameworkElement grip, Func<Point, Edit?> destination, Action? clicked = null)
    {
        grip.ManipulationMode = ManipulationModes.None;
        grip.PointerPressed += (_, e) =>
        {
            var sample = e.GetCurrentPoint(overlay);
            if (handle != null || !sample.Properties.IsLeftButtonPressed || !grip.CapturePointer(e.Pointer)) return;
            handle = grip;
            pointer = e.Pointer;
            start = position = sample.Position;
            locate = destination;
            e.Handled = true;
        };
        grip.PointerMoved += (_, e) =>
        {
            if (handle != grip || pointer?.PointerId != e.Pointer.PointerId) return;
            position = e.GetCurrentPoint(overlay).Position;
            if (!dragging && Math.Max(Math.Abs(position.X - start.X), Math.Abs(position.Y - start.Y)) >= 4)
            {
                dragging = true;
                grip.Opacity = 0.55;
                scrollTimer ??= MakeScrollTimer();
                scrollTimer.Start();
            }
            Update();
            e.Handled = true;
        };
        grip.PointerReleased += (_, e) =>
        {
            if (handle != grip || pointer?.PointerId != e.Pointer.PointerId) return;
            position = e.GetCurrentPoint(overlay).Position;
            bool tap = !dragging && Bounds(grip).Contains(position);
            var edit = Update();
            Cancel();
            if (edit != null) send(edit);
            else if (tap) { LastTapPoint=position; clicked?.Invoke(); }
            e.Handled = true;
        };
        grip.PointerCanceled += (_, _) => { if (handle == grip) Cancel(); };
        grip.PointerCaptureLost += (_, _) => { if (handle == grip) Cancel(); };
        grip.Unloaded += (_, _) => { if (handle == grip) Cancel(); };
    }

    private Edit? Update()
    {
        var viewport = new Rect(0, 0, overlay.ActualWidth, overlay.ActualHeight);
        var edit = dragging && viewport.Contains(position) ? locate?.Invoke(position) : null;
        line.Visibility = edit == null ? Visibility.Collapsed : Visibility.Visible;
        return edit;
    }

    private DispatcherTimer MakeScrollTimer()
    {
        var timer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(40) };
        timer.Tick += (_, _) =>
        {
            var viewport = new Rect(0, 0, overlay.ActualWidth, overlay.ActualHeight);
            if (!viewport.Contains(position)) return;
            if (ZoneAt(position) is { } zone)
            {
                var bounds = Bounds(zone.View);
                double dx = position.X < bounds.Left + 22 ? -12 : position.X > bounds.Right - 22 ? 12 : 0;
                if (dx != 0 && zone.View.ScrollableWidth > 0)
                    zone.View.ChangeView(Math.Clamp(zone.View.HorizontalOffset + dx, 0, zone.View.ScrollableWidth), null, null, true);
            }
            int step = position.Y < 24 ? -12 : position.Y > viewport.Height - 24 ? 12 : 0;
            if (step == 0) return;
            double offset = Math.Clamp(scroller.VerticalOffset + step, 0, scroller.ScrollableHeight);
            if (offset != scroller.VerticalOffset) scroller.ChangeView(null, offset, null, true);
            Update();
        };
        return timer;
    }

    internal bool Cancel()
    {
        var grip = handle;
        if (grip == null) return false;
        handle = null;
        dragging = false;
        locate = null;
        scrollTimer?.Stop();
        line.Visibility = Visibility.Collapsed;
        grip.Opacity = 1;
        grip.ReleasePointerCapture(pointer!);
        pointer = null;
        return true;
    }
}
