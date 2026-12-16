using System.Globalization;
using System.Security.Cryptography;
using Linen.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Wuhui.Kernel;
using static Wuhui.Design;

namespace Wuhui;

internal sealed partial class TableWindow
{
    SeriesPlan? plan;

    static uint NewSeed(uint? previous = null)
    {
        // Different numbers can lead to the same board. Only a fresh draw excludes it.
        var prior = previous is uint seed
            ? WuhuiAppMethods.SeriesOptions(seed).Preview.Position
            : null;
        uint id;
        do
        {
            id = BitConverter.ToUInt32(RandomNumberGenerator.GetBytes(sizeof(uint)));
        } while (prior != null && WuhuiAppMethods.SeriesOptions(id).Preview.Position == prior);
        return id;
    }

    FrameworkElement SeriesSetup()
    {
        var options = WuhuiAppMethods.SeriesOptions(plan?.Seed ?? NewSeed());
        plan ??= options.Plan;
        var sheet = Stack(N("space.l"));
        sheet.VerticalAlignment = VerticalAlignment.Center;
        sheet.Children.Add(new PageHeader(T("series.title"), T("series.setup")));

        var seats = Stack();
        void SeatRow(bool first)
        {
            var seat = first ? plan.A : plan.B;
            var disc = Stone(first ? Side.Black : Side.White, 26);
            var second = !first && plan.A is Seat.Human;
            var who = seat is Seat.Remote remote ? remote.Url : Table.Name(seat, second);
            var role = T(first ? "series.first" : "series.second");
            var turn = T(
                "series.firstColor",
                ("side", T(first ? "seat.plays_black" : "seat.plays_white"))
            );
            ListEntry? entry = null;
            entry = Kit.ListRow(
                who,
                role + " · " + turn,
                disc,
                open: () =>
                    Choose(
                        entry!.Command!,
                        seat,
                        x =>
                        {
                            plan = first ? plan with { A = x } : plan with { B = x };
                            Draw();
                        },
                        second
                    ),
                actionLabel: role + "，" + who + "，" + turn
            );
            Identify(entry.Command!, first ? "series-a" : "series-b");
            entry.Command!.MinHeight = 74;
            seats.Children.Add(entry);
        }
        SeatRow(true);
        SeatRow(false);
        seats.Children.Add(Kit.Hairline());
        sheet.Children.Add(seats);

        var total = Kit.Text("", Role.Label, "muted");
        total.VerticalAlignment = VerticalAlignment.Center;
        void RefreshCount() => total.Text = T("series.games", ("n", plan.Pairs * 2));
        RefreshCount();
        var pairs = new NumberBox
        {
            Minimum = 1,
            Maximum = options.Openings,
            Value = plan.Pairs,
            MinWidth = 152,
            SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Inline,
        };
        Identify(pairs, "series-pairs");
        AutomationProperties.SetName(pairs, T("series.pairs"));
        pairs.ValueChanged += (box, args) =>
        {
            if (double.IsFinite(args.NewValue))
                plan = plan with
                {
                    Pairs = (uint)Math.Clamp(Math.Round(args.NewValue), 1, box.Maximum),
                };
            if (args.NewValue != plan.Pairs)
                box.Value = plan.Pairs;
            RefreshCount();
        };
        var choices = Enumerable
            .Range(1, (int)options.MaxSeconds)
            .Select(n => new Option(n.ToString(), T("unit.seconds", ("n", n))))
            .ToArray();
        var limit = Kit.TextPicker(
            T("series.per_move"),
            choices,
            plan.Seconds.ToString(),
            key => plan = plan with { Seconds = uint.Parse(key) },
            search: (T("action.search"), T("search.empty"))
        );
        Identify(limit, "series-time");
        pairs.Height = limit.Height = N("size.target");
        limit.HorizontalAlignment = HorizontalAlignment.Stretch;
        limit.Padding = new(10, 4, 10, 4);
        limit.BorderBrush = Ink("line");
        limit.BorderThickness = new(1);
        var controls = new Grid { ColumnSpacing = N("space.l") };
        controls.ColumnDefinitions.Add(new());
        controls.ColumnDefinitions.Add(new());
        var number = Kit.Column(8, Kit.Text(T("series.pairs"), Role.Label, "muted"), pairs);
        var timer = Kit.Column(8, Kit.Text(T("series.per_move"), Role.Label, "muted"), limit);
        controls.Children.Add(number);
        Grid.SetColumn(timer, 1);
        controls.Children.Add(timer);
        sheet.Children.Add(controls);

        var range = $"0 – {uint.MaxValue}";
        var seed = Kit.Field(plan.Seed.ToString(), range, T("series.seed"));
        Identify(seed, "series-seed");
        var shuffle = Kit.Action(
            T("series.shuffle"),
            () => seed.Text = NewSeed(plan.Seed).ToString()
        );
        Identify(shuffle, "series-shuffle");
        seed.Height = shuffle.Height = N("size.target");
        var editor = new Grid { ColumnSpacing = N("space.s") };
        editor.ColumnDefinitions.Add(new());
        editor.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        editor.Children.Add(seed);
        Grid.SetColumn(shuffle, 1);
        editor.Children.Add(shuffle);
        var hint = Text(T("series.seedHint"), "caption", "muted");
        AutomationProperties.SetHelpText(seed, hint.Text);
        sheet.Children.Add(
            Kit.Column(8, Kit.Text(T("series.seed"), Role.Label, "muted"), editor, hint)
        );

        var footer = new Grid { Margin = new(0, 6, 0, 0) };
        var start = Kit.Action(
            T("series.start"),
            () =>
            {
                Top();
                competition.StartSeries(plan);
            },
            true
        );
        Identify(start, "start-series");
        start.MinHeight = 42;
        start.MinWidth = 150;
        start.HorizontalAlignment = HorizontalAlignment.Right;
        footer.Children.Add(total);
        footer.Children.Add(start);
        sheet.Children.Add(footer);

        var opening = new Board(colors) { IsHitTestVisible = false };
        Identify(opening, "series-preview");
        var black = Text("", "label");
        var white = Text("", "label");
        var caption = Kit.Text(T("series.preview"), Role.Label, "muted");
        var note = Kit.Line(10, caption, Stone(Side.Black), black, Stone(Side.White), white);
        note.HorizontalAlignment = HorizontalAlignment.Center;
        var stage = Kit.Column(10, opening, note);
        stage.HorizontalAlignment = HorizontalAlignment.Center;
        stage.VerticalAlignment = VerticalAlignment.Center;
        void Preview(PositionView p)
        {
            opening.Draw([p], 0, pref with { Legal = false }, null);
            black.Text = p.BlackCount.ToString();
            white.Text = p.WhiteCount.ToString();
        }
        Preview(options.Preview);
        seed.TextChanging += (box, _) =>
        {
            var valid = uint.TryParse(
                box.Text,
                NumberStyles.None,
                CultureInfo.InvariantCulture,
                out var id
            );
            start.IsEnabled = valid;
            stage.Opacity = valid ? 1 : 0;
            hint.Text = valid ? T("series.seedHint") : range;
            hint.Foreground = Ink(valid ? "muted" : "regret");
            AutomationProperties.SetIsDataValidForForm(seed, valid);
            AutomationProperties.SetHelpText(seed, hint.Text);
            if (valid && id != plan.Seed)
            {
                plan = plan with { Seed = id };
                Preview(WuhuiAppMethods.SeriesOptions(id).Preview);
            }
        };
        // Resizing must not replace the NumberBox editor or dismiss a search in progress.
        var pane = new Grid { HorizontalAlignment = HorizontalAlignment.Center };
        pane.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        pane.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        pane.RowDefinitions.Add(new() { Height = GridLength.Auto });
        pane.RowDefinitions.Add(new() { Height = GridLength.Auto });
        pane.Children.Add(sheet);
        pane.Children.Add(stage);
        void Arrange()
        {
            var wide = !Narrow;
            double inset = N("space.xl");
            double width = Math.Max(304, root.ActualWidth - 2 * inset);
            double height = root.ActualHeight - N("size.header") - 2 * inset;
            var gap = N(wide ? "space.xxxl" : "space.xl");
            var maxSheet = N("size.inspector") + N("space.xxxl");
            sheet.Width = Math.Min(maxSheet, wide ? (width - gap) / 2 : width);
            sheet.Measure(new Windows.Foundation.Size(sheet.Width, double.PositiveInfinity));
            double edge = wide
                ? Math.Min(width - gap - sheet.Width, Math.Clamp(height - 2 * gap, 312, 504))
                : Math.Min(
                    sheet.Width,
                    Math.Clamp(height - sheet.DesiredSize.Height - gap - 32, 192, 288)
                );
            opening.Width = opening.Height = edge;
            pane.ColumnSpacing = wide ? gap : 0;
            pane.RowSpacing = wide ? 0 : gap;
            Grid.SetColumn(sheet, wide ? 1 : 0);
            Grid.SetRow(stage, wide ? 0 : 1);
            var slack = height - Math.Max(sheet.DesiredSize.Height, edge + 32);
            pane.Margin = new(0, inset + (wide ? Math.Max(0, slack) / 2 : 0), 0, inset);
        }
        Arrange();
        resizeSetup = Arrange;
        return pane;
    }
}
