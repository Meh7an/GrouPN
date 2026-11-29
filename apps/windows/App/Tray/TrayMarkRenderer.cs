using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using GrouPN.ViewModels.Status;

namespace GrouPN.Tray;

/// <summary>
/// Draws the tray mark (design/screens/ScreenTray.dc.html) at the taskbar's pixel size: three
/// route nodes joined by two lines, with the state carried by shape as well as color (filled or
/// hollow nodes, solid, dashed or dotted lines, and a badge when down).
/// </summary>
internal static class TrayMarkRenderer
{
    // The mark is drawn on a 16-unit grid and scaled to the icon's size.
    private const float Grid = 16f;
    private const float Stroke = 1.5f;
    private const float FilledRadius = 2f;
    private const float HollowRadius = 1.6f;

    private static readonly PointF Hub = new(5, 8);
    private static readonly PointF Upper = new(11, 4.5f);
    private static readonly PointF Lower = new(11, 11.5f);
    private static readonly PointF Source = new(3, 8);
    private static readonly PointF UpperNode = new(13, 4);
    private static readonly PointF LowerNode = new(13, 12);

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
                Lines(graphics, palette.Tunnel, Dash.Solid);
                Filled(graphics, palette.Tunnel, Source, UpperNode, LowerNode);
                break;
            case TrayMark.Connecting:
                Lines(graphics, palette.Tunnel, Dash.Dotted);
                Filled(graphics, palette.Tunnel, Source);
                Hollow(graphics, palette.Tunnel, UpperNode, LowerNode);
                break;
            case TrayMark.OffRules:
                Line(graphics, palette.Tunnel, Dash.Solid, Hub, Upper);
                Line(graphics, palette.Muted, Dash.Dashed, Hub, Lower);
                Hollow(graphics, palette.Muted, Source, LowerNode);
                Filled(graphics, palette.Tunnel, UpperNode);
                break;
            case TrayMark.Down:
                Lines(graphics, palette.Down, Dash.Dotted);
                Hollow(graphics, palette.Muted, Source, UpperNode);
                Badge(graphics, palette);
                break;
            case TrayMark.Off:
            default:
                Lines(graphics, palette.Muted, Dash.Dashed);
                Hollow(graphics, palette.Muted, Source, UpperNode, LowerNode);
                break;
        }
    }

    private static void Lines(Graphics graphics, Color color, Dash dash)
    {
        Line(graphics, color, dash, Hub, Upper);
        Line(graphics, color, dash, Hub, Lower);
    }

    private static void Line(Graphics graphics, Color color, Dash dash, PointF from, PointF to)
    {
        using var pen = new Pen(color, Stroke)
        {
            StartCap = LineCap.Round,
            EndCap = LineCap.Round,
            DashCap = DashCap.Round,
        };
        // The SVG dash arrays ("0.1 2" dotted, "1.5 1.5" dashed) in units of the pen's width.
        switch (dash)
        {
            case Dash.Dotted:
                pen.DashPattern = [0.1f / Stroke, 2f / Stroke];
                break;
            case Dash.Dashed:
                pen.DashPattern = [1f, 1f];
                break;
            case Dash.Solid:
                break;
        }
        graphics.DrawLine(pen, from, to);
    }

    private static void Filled(Graphics graphics, Color color, params PointF[] centers)
    {
        using var brush = new SolidBrush(color);
        foreach (var center in centers)
        {
            graphics.FillEllipse(brush, Circle(center, FilledRadius));
        }
    }

    private static void Hollow(Graphics graphics, Color color, params PointF[] centers)
    {
        using var pen = new Pen(color, Stroke);
        foreach (var center in centers)
        {
            graphics.DrawEllipse(pen, Circle(center, HollowRadius));
        }
    }

    /// <summary>The down badge: a filled circle with an exclamation mark.</summary>
    private static void Badge(Graphics graphics, Palette palette)
    {
        using var brush = new SolidBrush(palette.Down);
        graphics.FillEllipse(brush, Circle(new PointF(12, 12), 3.5f));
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
