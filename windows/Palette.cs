using Microsoft.UI.Xaml.Media;
using Windows.Foundation;
using Windows.UI;
using static Wuhui.Design;

namespace Wuhui;

// Brushes belong to a window, not a render. A system theme change recolors the live
// controls and board in place, without replacing an input target, selection or scroll view.
internal sealed class Palette
{
    readonly Dictionary<string, SolidColorBrush> brushes = [];
    readonly string[] feltStops = ["feltLit", "felt", "feltShade"];
    public LinearGradientBrush Felt { get; } =
        new() { StartPoint = new Point(0, 0), EndPoint = new Point(1, 1) };
    bool dark;
    string Mode => dark ? "dark" : "light";

    public Palette()
    {
        foreach (double offset in new[] { 0d, .5, 1d })
            Felt.GradientStops.Add(new() { Offset = offset });
        Use(false);
    }

    public void Use(bool useDark)
    {
        dark = useDark;
        foreach (var (key, brush) in brushes)
            brush.Color = Resolve(key);
        for (int n = 0; n < feltStops.Length; n++)
            Felt.GradientStops[n].Color = Resolve("board.$." + feltStops[n]);
    }

    public SolidColorBrush Brush(string key)
    {
        if (!brushes.TryGetValue(key, out var brush))
            brushes[key] = brush = new SolidColorBrush(Resolve(key));
        return brush;
    }

    public Color Resolve(string key)
    {
        if (key is not ("plot-wash" or "title-wash"))
            return ColorOf(key.Replace("$", Mode));
        var paper = ColorOf("color." + Mode + ".paper");
        var ink = ColorOf("color." + Mode + ".ink");
        if (key == "plot-wash")
        {
            // A thin ink wash reaches the shared surface tone over the actual paper.
            var surface = ColorOf("color." + Mode + ".surface");
            double amount =
                (surface.R + surface.G + surface.B - paper.R - paper.G - paper.B)
                / (double)(ink.R + ink.G + ink.B - paper.R - paper.G - paper.B);
            return Color.FromArgb(
                (byte)Math.Round(255 * Math.Clamp(amount, 0, 1)),
                ink.R,
                ink.G,
                ink.B
            );
        }
        // Keep the material visible while ensuring the quieter title text remains readable
        // even when the system supplies the opposite extreme behind the title strip.
        var muted = ColorOf("color." + Mode + ".muted");
        int a = ColorOf("color." + Mode + ".glassFill").A;
        byte behind = dark ? (byte)255 : (byte)0;
        for (; a < 255; a++)
        {
            byte Mix(byte channel) => (byte)((channel * a + behind * (255 - a) + 127) / 255);
            var worst = Color.FromArgb(255, Mix(paper.R), Mix(paper.G), Mix(paper.B));
            if (Contrast(muted, worst) >= 4.5)
                break;
        }
        return Color.FromArgb((byte)a, paper.R, paper.G, paper.B);
    }

    static double Contrast(Color a, Color b)
    {
        static double L(Color c)
        {
            static double V(byte v)
            {
                double s = v / 255d;
                return s <= .04045 ? s / 12.92 : Math.Pow((s + .055) / 1.055, 2.4);
            }
            return .2126 * V(c.R) + .7152 * V(c.G) + .0722 * V(c.B);
        }
        double x = L(a),
            y = L(b);
        return (Math.Max(x, y) + .05) / (Math.Min(x, y) + .05);
    }
}
