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
    Opening.Xot? savedDraw;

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
        var options = WuhuiAppMethods.SeriesOptions((plan?.Opening as Opening.Xot)?.Seed);
        plan ??= options.Plan;
        var sheet = Stack(N("space.l"));
        sheet.VerticalAlignment = VerticalAlignment.Center;
        sheet.Children.Add(new PageHeader(T("series.title"), T("series.setup")));

        var controls = Stack();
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
            controls.Children.Add(entry);
        }
        SeatRow(true);
        SeatRow(false);
        sheet.Children.Add(controls);

        var opening = new Board(colors) { IsHitTestVisible = false };
        Identify(opening, "series-preview");
        var black = Text("", "label");
        var white = Text("", "label");
        var caption = Kit.Text("", Role.Label, "muted");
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

        var total = Kit.Text("", Role.Label, "muted");
        total.VerticalAlignment = VerticalAlignment.Center;
        static Grid Field(string key, FrameworkElement control)
        {
            var row = new Grid
            {
                BorderThickness = new(0, 1, 0, 0),
                BorderBrush = Ink("line"),
                MinHeight = 60,
            };
            control.HorizontalAlignment = HorizontalAlignment.Right;
            control.VerticalAlignment = VerticalAlignment.Center;
            row.Children.Add(Text(T(key)));
            row.Children.Add(control);
            return row;
        }
        var extra = Stack();
        var hint = Text("", "caption", "muted");
        void Configure(SeriesOptions config)
        {
            Preview(config.Preview);
            extra.Children.Clear();
            var draw = plan.Opening as Opening.Xot;
            caption.Text = T(draw == null ? "series.standard" : "series.preview");
            hint.Text = T(draw == null ? "series.standardHint" : "series.xotHint");
            total.Text = T("series.games", ("n", (draw?.Pairs ?? 1) * 2));
            if (draw == null)
                return;

            void Update(Opening.Xot next)
            {
                if (draw.Seed != next.Seed)
                    Preview(WuhuiAppMethods.SeriesOptions(next.Seed).Preview);
                draw = next;
                plan = plan with { Opening = next };
                total.Text = T("series.games", ("n", next.Pairs * 2));
            }
            var pairs = new NumberBox
            {
                Minimum = 1,
                Maximum = config.Openings,
                Value = draw.Pairs,
                Width = 152,
                Height = N("size.target"),
                SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Inline,
            };
            Identify(pairs, "series-pairs");
            AutomationProperties.SetName(pairs, T("series.pairs"));
            pairs.ValueChanged += (box, args) =>
            {
                if (double.IsFinite(args.NewValue))
                    Update(
                        draw with
                        {
                            Pairs = (uint)Math.Clamp(Math.Round(args.NewValue), 1, box.Maximum),
                        }
                    );
                if (args.NewValue != draw.Pairs)
                    box.Value = draw.Pairs;
            };
            extra.Children.Add(Field("series.pairs", pairs));
            var actions = new Grid { Margin = new(0, 0, 0, N("space.m")) };
            Tap? edit = null;
            edit = Kit.TextAction(T("series.editSeed"), () =>
                EditSeed(edit!, draw.Seed, Preview, id => Update(draw with { Seed = id }))
            );
            Identify(edit, "series-edit-seed");
            var shuffle = Button(
                T("series.shuffle"),
                () => Update(draw with { Seed = NewSeed(draw.Seed) }),
                "series-shuffle"
            );
            shuffle.HorizontalAlignment = HorizontalAlignment.Right;
            actions.Children.Add(edit);
            actions.Children.Add(shuffle);
            extra.Children.Add(actions);
        }

        var mode = Kit.Choice(
            [("series-standard", T("series.standard")), ("series-xot", T("series.xot"))],
            plan.Opening is Opening.Standard ? "series-standard" : "series-xot",
            key =>
            {
                if (key == "series-standard")
                {
                    savedDraw = plan.Opening as Opening.Xot;
                    plan = plan with { Opening = new Opening.Standard() };
                }
                else
                    plan = plan with { Opening = savedDraw ?? new Opening.Xot(NewSeed(), 1) };
                Configure(WuhuiAppMethods.SeriesOptions((plan.Opening as Opening.Xot)?.Seed));
                resizeSetup?.Invoke();
            },
            label: T("series.opening")
        );
        controls.Children.Add(Field("series.opening", mode));
        controls.Children.Add(hint);
        hint.Margin = new(0, 0, 0, N("space.m"));
        controls.Children.Add(extra);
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
        limit.Height = N("size.target");
        limit.Width = 152;
        limit.Padding = new(10, 4, 10, 4);
        limit.BorderBrush = Ink("line");
        limit.BorderThickness = new(1);
        controls.Children.Add(Field("series.per_move", limit));
        controls.Children.Add(Kit.Hairline());
        Configure(options);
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

    static void EditSeed(
        FrameworkElement anchor,
        uint seed,
        Action<PositionView> preview,
        Action<uint> apply
    )
    {
        var fly = new Flyout();
        var range = $"0 – {uint.MaxValue}";
        var field = Kit.Field(seed.ToString(), range, T("series.seed"));
        field.Header = T("series.seed");
        Identify(field, "series-seed");
        var hint = Text(T("series.seedHint"), "caption", "muted");
        var selected = seed;
        void Confirm()
        {
            seed = selected;
            apply(seed);
            fly.Hide();
        }
        var confirm = Button(T("action.done"), Confirm, "series-apply-seed", true);
        confirm.HorizontalAlignment = HorizontalAlignment.Right;
        field.TextChanging += (box, _) =>
        {
            var valid = uint.TryParse(
                box.Text,
                NumberStyles.None,
                CultureInfo.InvariantCulture,
                out var id
            );
            confirm.IsEnabled = valid;
            hint.Text = valid ? T("series.seedHint") : range;
            hint.Foreground = Ink(valid ? "muted" : "regret");
            AutomationProperties.SetIsDataValidForForm(field, valid);
            AutomationProperties.SetHelpText(field, hint.Text);
            if (valid)
            {
                selected = id;
                preview(WuhuiAppMethods.SeriesOptions(id).Preview);
            }
        };
        field.KeyDown += (_, args) =>
        {
            if (args.Key != Windows.System.VirtualKey.Enter || !confirm.IsEnabled)
                return;
            args.Handled = true;
            Confirm();
        };
        fly.Closing += (_, _) =>
        {
            if (selected != seed)
                preview(WuhuiAppMethods.SeriesOptions(seed).Preview);
        };
        var content = Kit.Column(N("space.s"), field, hint, confirm);
        content.Width = 240;
        fly.Content = content;
        fly.ShowAt(anchor);
    }
}
