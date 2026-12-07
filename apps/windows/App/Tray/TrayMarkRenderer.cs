using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using GrouPN.ViewModels.Status;

namespace GrouPN.Tray;

/// <summary>
/// Draws the tray mark (design/brand/masters/tray) at the taskbar's pixel size: the GrouPN G,
/// a ring that loops round to a node at the center, with the state carried by shape as well as
/// color (solid, dotted or dashed ring, filled or hollow node, the power sign when off, and a
/// badge when down).
/// </summary>
internal static class TrayMarkRenderer
{
    // The mark is drawn on a 16-unit grid and scaled to the icon's size.
    private const float Grid = 16f;
    private const float Stroke = 1.5f;
    private const float RingRadius = 4.67f;
    private const float NodeRadius = 1.6f;
    private const float HollowRadius = 1.75f;
    private const float HollowStroke = 1f;
    private const float BadgeRadius = 3.5f;
    private const float BadgeGap = 4.25f;

    private static readonly PointF Center = new(8, 8);
    private static readonly PointF BadgeCenter = new(12, 12);

    private enum Dash
    {
        Solid,
        Dotted,
        Dashed,
    }

    /// <summary>The colors for a light or a dark taskbar: tokens light and dark.</summary>
    private sealed record Palette(Color Tunnel, Color Muted, Color Down, Color OnDown);

    private static readonly Palette Light = new(
        ColorTranslator.FromHtml("#00646E"),
        ColorTranslator.FromHtml("#545C63"),
        ColorTranslator.FromHtml("#B3261E"),
        Color.White);

    private static readonly Palette Dark = new(
        ColorTranslator.FromHtml("#7BCDD9"),
        ColorTranslator.FromHtml("#9AA4AB"),
        ColorTranslator.FromHtml("#FF8F85"),
        ColorTranslator.FromHtml("#14181C"));

    /// <summary>Draws the mark as an icon the caller owns and disposes.</summary>
    public static Icon Render(TrayMark mark, int size, bool darkTaskbar)
    {
        var palette = darkTaskbar ? Dark : Light;
        using var bitmap = new Bitmap(size, size, PixelFormat.Format32bppArgb);
        using (var graphics = Graphics.FromImage(bitmap))
        {
            graphics.SmoothingMode = SmoothingMode.AntiAlias;
            graphics.PixelOffsetMode = PixelOffsetMode.HighQuality;
            graphics.ScaleTransform(size / Grid, size / Grid);
            Draw(graphics, mark, palette);
        }
        var handle = bitmap.GetHicon();
        try
        {
            using var borrowed = Icon.FromHandle(handle);
            return (Icon)borrowed.Clone();
        }
        finally
        {
            Native.DestroyIcon(handle);
        }
    }

    private static void Draw(Graphics graphics, TrayMark mark, Palette palette)
    {
        switch (mark)
        {
            case TrayMark.Connected:
                G(graphics, palette.Tunnel, Dash.Solid);
                Node(graphics, palette.Tunnel);
                break;
            case TrayMark.Connecting:
                G(graphics, palette.Tunnel, Dash.Dotted);
                Node(graphics, palette.Tunnel);
                break;
            case TrayMark.OffRules:
                Power(graphics, palette.Muted, Dash.Dashed, palette.Tunnel, 6.4f);
                Node(graphics, palette.Tunnel);
                break;
            case TrayMark.Down:
                var state = graphics.Save();
                using (var gap = new GraphicsPath())
                {
                    gap.AddEllipse(Circle(BadgeCenter, BadgeGap));
                    graphics.SetClip(gap, CombineMode.Exclude);
                }
                G(graphics, palette.Down, Dash.Dotted);
                Hollow(graphics, palette.Muted);
                graphics.Restore(state);
                Badge(graphics, palette);
                break;
            case TrayMark.Off:
            default:
                Power(graphics, palette.Muted, Dash.Solid, palette.Muted, 5.5f);
                Hollow(graphics, palette.Muted);
                break;
        }
    }

    /// <summary>The G: the ring from 1:30 counterclockwise round to 3 o'clock, then the bar in.</summary>
    private static void G(Graphics graphics, Color color, Dash dash)
    {
        using var path = new GraphicsPath();
        path.AddArc(Circle(Center, RingRadius), -45f, -315f);
        path.AddLine(Center.X + RingRadius, Center.Y, 10f, Center.Y);
        using var pen = RoundPen(color, Stroke, dash);
        graphics.DrawPath(pen, path);
    }

    /// <summary>The power sign: the ring open at the top, and the bar from above it to the node.</summary>
    private static void Power(Graphics graphics, Color ring, Dash ringDash, Color bar, float barEnd)
    {
        using (var pen = RoundPen(ring, Stroke, ringDash))
        {
            graphics.DrawArc(pen, Circle(Center, RingRadius), -45f, 270f);
        }
        using var barPen = RoundPen(bar, Stroke, Dash.Solid);
        graphics.DrawLine(barPen, Center.X, 2f, Center.X, barEnd);
    }

    private static Pen RoundPen(Color color, float width, Dash dash)
    {
        var pen = new Pen(color, width)
        {
            StartCap = LineCap.Round,
            EndCap = LineCap.Round,
            DashCap = DashCap.Round,
            LineJoin = LineJoin.Round,
        };
        // The SVG dash arrays ("0.1 2.6" dotted, "0.75 3" dashed) in units of the pen's width.
        switch (dash)
        {
            case Dash.Dotted:
                pen.DashPattern = [0.1f / width, 2.6f / width];
                break;
            case Dash.Dashed:
                pen.DashPattern = [0.75f / width, 3f / width];
                break;
            case Dash.Solid:
                break;
        }
        return pen;
    }

    private static void Node(Graphics graphics, Color color)
    {
        using var brush = new SolidBrush(color);
        graphics.FillEllipse(brush, Circle(Center, NodeRadius));
    }

    private static void Hollow(Graphics graphics, Color color)
    {
        using var pen = new Pen(color, HollowStroke);
        graphics.DrawEllipse(pen, Circle(Center, HollowRadius));
    }

    /// <summary>The down badge: a filled circle with an exclamation mark.</summary>
    private static void Badge(Graphics graphics, Palette palette)
    {
        using var brush = new SolidBrush(palette.Down);
        graphics.FillEllipse(brush, Circle(BadgeCenter, BadgeRadius));
        using var pen = new Pen(palette.OnDown, 1.4f)
        {
            StartCap = LineCap.Round,
            EndCap = LineCap.Round,
        };
        graphics.DrawLine(pen, 12, 10.3f, 12, 12.2f);
        graphics.DrawLine(pen, 12, 13.6f, 12, 13.7f);
    }

    private static RectangleF Circle(PointF center, float radius) =>
        new(center.X - radius, center.Y - radius, radius * 2, radius * 2);
}
