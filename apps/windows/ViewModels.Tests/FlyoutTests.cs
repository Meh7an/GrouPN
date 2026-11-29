using GrouPN.ViewModels.Flyout;

namespace GrouPN.ViewModels.Tests;

/// <summary>
/// Test monitors: 1920 x 1080 at 100% and 2560 x 1440 at 150%, each with a 48 effective-pixel
/// taskbar on the given edge.
/// </summary>
internal static class Taskbars
{
    public static PixelRect Monitor(double scale) =>
        scale == 1.0 ? new PixelRect(0, 0, 1920, 1080) : new PixelRect(0, 0, 2560, 1440);

    public static PixelRect Bounds(TaskbarEdge edge, double scale)
    {
        var monitor = Monitor(scale);
        var thickness = FlyoutPlacement.ToPixels(48, scale);
        return edge switch
        {
            TaskbarEdge.Top => new PixelRect(0, 0, monitor.Width, thickness),
            TaskbarEdge.Left => new PixelRect(0, 0, thickness, monitor.Height),
            TaskbarEdge.Right => new PixelRect(
                monitor.Width - thickness, 0, thickness, monitor.Height),
            _ => new PixelRect(0, monitor.Height - thickness, monitor.Width, thickness),
        };
    }

    public static PixelRect WorkArea(TaskbarEdge edge, double scale)
    {
        var monitor = Monitor(scale);
        var thickness = FlyoutPlacement.ToPixels(48, scale);
        return edge switch
        {
            TaskbarEdge.Top => new PixelRect(
                0, thickness, monitor.Width, monitor.Height - thickness),
            TaskbarEdge.Left => new PixelRect(
                thickness, 0, monitor.Width - thickness, monitor.Height),
            TaskbarEdge.Right => new PixelRect(0, 0, monitor.Width - thickness, monitor.Height),
            _ => new PixelRect(0, 0, monitor.Width, monitor.Height - thickness),
        };
    }

    /// <summary>An icon centre, or none for a negative number.</summary>
    public static int? Icon(int y) => y < 0 ? null : y;
}

[TestClass]
public sealed class FlyoutPlacementTests
{
    [TestMethod]
    [DataRow(TaskbarEdge.Bottom, 1.0, 1548, 620)]
    [DataRow(TaskbarEdge.Top, 1.0, 1548, 60)]
    [DataRow(TaskbarEdge.Left, 1.0, 60, 668)]
    [DataRow(TaskbarEdge.Right, 1.0, 1500, 668)]
    [DataRow(TaskbarEdge.Bottom, 1.5, 2002, 750)]
    [DataRow(TaskbarEdge.Top, 1.5, 2002, 90)]
    [DataRow(TaskbarEdge.Left, 1.5, 90, 822)]
    [DataRow(TaskbarEdge.Right, 1.5, 1930, 822)]
    public void Sits_twelve_pixels_in_from_the_tray_corner(
        TaskbarEdge edge,
        double scale,
        int x,
        int y)
    {
        var rect = FlyoutPlacement.TrayCorner(Taskbars.WorkArea(edge, scale), edge, scale, 400);

        var expected = new PixelRect(
            x,
            y,
            FlyoutPlacement.ToPixels(360, scale),
            FlyoutPlacement.ToPixels(400, scale));
        Assert.AreEqual(expected, rect);
    }

    [TestMethod]
    [DataRow(TaskbarEdge.Left, 1.0, 100, 12)]
    [DataRow(TaskbarEdge.Right, 1.0, 100, 12)]
    [DataRow(TaskbarEdge.Left, 1.0, 900, 668)]
    [DataRow(TaskbarEdge.Left, 1.5, 300, 18)]
    [DataRow(TaskbarEdge.Right, 1.5, 1300, 822)]
    public void A_side_taskbar_opens_at_the_end_that_holds_the_icon(
        TaskbarEdge edge,
        double scale,
        int iconY,
        int y)
    {
        var rect = FlyoutPlacement.TrayCorner(
            Taskbars.WorkArea(edge, scale),
            edge,
            scale,
            400,
            iconY);

        Assert.AreEqual(y, rect.Y);
    }

    [TestMethod]
    [DataRow(TaskbarEdge.Bottom, 10, 620)]
    [DataRow(TaskbarEdge.Top, 1000, 60)]
    public void Top_and_bottom_taskbars_ignore_the_icon(TaskbarEdge edge, int iconY, int y)
    {
        var rect = FlyoutPlacement.TrayCorner(
            Taskbars.WorkArea(edge, 1.0),
            edge,
            1.0,
            400,
            iconY);

        Assert.AreEqual(y, rect.Y);
    }

    [TestMethod]
    public void Uses_the_work_area_of_a_monitor_left_of_the_primary()
    {
        var workArea = new PixelRect(-1920 + 48, 200, 1920 - 48, 1080);

        var rect = FlyoutPlacement.TrayCorner(workArea, TaskbarEdge.Left, 1.0, 300, 250);

        Assert.AreEqual(new PixelRect(-1920 + 48 + 12, 200 + 12, 360, 300), rect);
    }

    [TestMethod]
    [DataRow(TaskbarEdge.Bottom, 1.0, 1548, 1032)]
    [DataRow(TaskbarEdge.Top, 1.0, 1548, 48 - 400)]
    [DataRow(TaskbarEdge.Left, 1.0, 48 - 360, 668)]
    [DataRow(TaskbarEdge.Right, 1.0, 1872, 668)]
    [DataRow(TaskbarEdge.Left, 1.5, 72 - 540, 822)]
    public void Slides_from_just_behind_the_taskbar(TaskbarEdge edge, double scale, int x, int y)
    {
        var workArea = Taskbars.WorkArea(edge, scale);
        var target = FlyoutPlacement.TrayCorner(workArea, edge, scale, 400);

        var origin = FlyoutPlacement.SlideOrigin(target, workArea, edge);

        Assert.AreEqual(target with { X = x, Y = y }, origin);
    }

    [TestMethod]
    [DataRow(TaskbarEdge.Bottom, 1.0, 1548, 1080, 360, 352)]
    [DataRow(TaskbarEdge.Left, 1.0, -312, 668, 312, 400)]
    [DataRow(TaskbarEdge.Right, 1.5, 2560, 822, 468, 600)]
    public void The_slide_origin_overhangs_the_monitor_on_the_taskbar_side(
        TaskbarEdge edge,
        double scale,
        int x,
        int y,
        int width,
        int height)
    {
        var workArea = Taskbars.WorkArea(edge, scale);
        var target = FlyoutPlacement.TrayCorner(workArea, edge, scale, 400);
        var origin = FlyoutPlacement.SlideOrigin(target, workArea, edge);

        var overhang = FlyoutPlacement.Overhang(origin, Taskbars.Monitor(scale), edge);

        Assert.AreEqual(new PixelRect(x, y, width, height), overhang);
    }

    [TestMethod]
    public void A_popup_shorter_than_the_taskbar_has_no_overhang()
    {
        var origin = new PixelRect(1548, 1032, 360, 40);

        Assert.IsNull(FlyoutPlacement.Overhang(origin, Taskbars.Monitor(1.0), TaskbarEdge.Bottom));
    }

    [TestMethod]
    [DataRow(TaskbarEdge.Top, -1, true)]
    [DataRow(TaskbarEdge.Bottom, 10, false)]
    [DataRow(TaskbarEdge.Left, -1, false)]
    [DataRow(TaskbarEdge.Left, 539, true)]
    [DataRow(TaskbarEdge.Right, 540, false)]
    public void Opens_at_top_follows_the_edge_and_the_icon(TaskbarEdge edge, int iconY, bool top) =>
        Assert.AreEqual(
            top,
            FlyoutPlacement.OpensAtTop(edge, Taskbars.WorkArea(edge, 1.0), Taskbars.Icon(iconY)));

    [TestMethod]
    public void Height_is_capped_at_640_or_70_percent_of_the_work_area()
    {
        Assert.AreEqual(640, FlyoutPlacement.ClampHeight(900, 1400));
        Assert.AreEqual(560, FlyoutPlacement.ClampHeight(900, 800), 0.001);
        Assert.AreEqual(320, FlyoutPlacement.ClampHeight(320, 1032));
    }

    [TestMethod]
    public void Frame_insets_put_the_visible_edge_on_the_target()
    {
        var window = new PixelRect(93, 653, 374, 414);
        var visible = new PixelRect(100, 660, 360, 400);

        var insets = FrameInsets.Between(window, visible);

        Assert.AreEqual(new FrameInsets(7, 7, 7, 7), insets);
        Assert.AreEqual(window, insets.Around(visible));
    }

    [TestMethod]
    public void Between_moves_only_the_position()
    {
        var from = new PixelRect(0, 1080, 360, 400);
        var to = new PixelRect(0, 668, 360, 400);

        Assert.AreEqual(new PixelRect(0, 874, 360, 400), FlyoutPlacement.Between(from, to, 0.5));
        Assert.AreEqual(to, FlyoutPlacement.Between(from, to, 1));
    }
}

[TestClass]
public sealed class TaskbarEdgeTests
{
    [TestMethod]
    [DataRow(TaskbarEdge.Bottom, 1.0)]
    [DataRow(TaskbarEdge.Top, 1.0)]
    [DataRow(TaskbarEdge.Left, 1.0)]
    [DataRow(TaskbarEdge.Right, 1.0)]
    [DataRow(TaskbarEdge.Left, 1.5)]
    public void Reads_the_edge_from_the_taskbar_rectangle(TaskbarEdge edge, double scale) =>
        Assert.AreEqual(
            edge,
            TaskbarEdges.FromBounds(Taskbars.Bounds(edge, scale), Taskbars.Monitor(scale)));

    [TestMethod]
    public void Reads_an_auto_hidden_taskbar_that_hangs_off_the_monitor()
    {
        var hidden = new PixelRect(0, 1078, 1920, 48);

        Assert.AreEqual(
            TaskbarEdge.Bottom,
            TaskbarEdges.FromBounds(hidden, Taskbars.Monitor(1.0)));
    }

    [TestMethod]
    public void An_empty_rectangle_or_a_full_work_area_tells_nothing()
    {
        Assert.IsNull(TaskbarEdges.FromBounds(default, Taskbars.Monitor(1.0)));
        Assert.IsNull(TaskbarEdges.FromWorkArea(Taskbars.Monitor(1.0), Taskbars.Monitor(1.0)));
    }

    [TestMethod]
    public void The_rectangle_wins_over_the_work_area_then_the_bottom()
    {
        var otherAppbar = new PixelRect(0, 0, 1920, 1000);
        Assert.AreEqual(
            TaskbarEdge.Left,
            TaskbarEdges.Resolve(
                Taskbars.Bounds(TaskbarEdge.Left, 1.0),
                otherAppbar,
                Taskbars.Monitor(1.0)));
        Assert.AreEqual(
            TaskbarEdge.Right,
            TaskbarEdges.Resolve(
                null,
                Taskbars.WorkArea(TaskbarEdge.Right, 1.0),
                Taskbars.Monitor(1.0)));
        Assert.AreEqual(
            TaskbarEdge.Bottom,
            TaskbarEdges.Resolve(null, Taskbars.Monitor(1.0), Taskbars.Monitor(1.0)));
    }
}

[TestClass]
public sealed class CubicBezierTests
{
    [TestMethod]
    public void The_ends_are_fixed()
    {
        Assert.AreEqual(0, CubicBezier.Decelerate.Ease(0));
        Assert.AreEqual(1, CubicBezier.Decelerate.Ease(1));
        Assert.AreEqual(0, CubicBezier.Decelerate.Ease(-0.5));
        Assert.AreEqual(1, CubicBezier.Decelerate.Ease(1.5));
    }

    [TestMethod]
    public void Decelerate_covers_most_of_the_distance_early_and_accelerate_little()
    {
        Assert.AreEqual(0.85, CubicBezier.Decelerate.Ease(0.25), 0.01);
        Assert.IsLessThan(0.05, CubicBezier.Accelerate.Ease(0.25));
    }

    [TestMethod]
    public void Ease_is_monotonic()
    {
        var previous = 0.0;
        for (var i = 1; i <= 100; i++)
        {
            var value = CubicBezier.Decelerate.Ease(i / 100.0);
            Assert.IsGreaterThanOrEqualTo(previous, value);
            previous = value;
        }
    }
}
