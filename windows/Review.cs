using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Wuhui.Kernel;
using static Wuhui.Design;

namespace Wuhui;

internal sealed partial class TableWindow
{
    bool allChoices;

    static bool Proved(Interval range) => range.Lower == range.Upper;

    static string Score(int cents, bool exact) =>
        (exact ? "" : "≈") + (cents / 100d).ToString("+0.##;-0.##;0");

    static string Lost(AuditView row) =>
        row.Loss.Upper == 0
            ? T("review.zero")
            : T(
                "review.loss",
                ("n", (Proved(row.Loss) ? "" : "≈") + (row.Regret / 100d).ToString("0.##"))
            );

    static string Outcome(LineView line, Side side)
    {
        if (line.Result?.BlackDiscs is not int n)
            return Table.Result(line.Result!, line.Positions[^1]);
        if (n == 0)
            return T("review.draw");
        string key =
            side == Side.Black
                ? (n > 0 ? "black_win" : "black_loss")
                : (n > 0 ? "white_loss" : "white_win");
        return T("review." + key, ("n", Math.Abs(n)));
    }

    static string Moment(StudyView v, AuditView a)
    {
        if (a.Ply == v.LastChance)
            return T("review.last_win");
        if (a.Ply == v.Largest)
            return T("review.largest");
        if (a.Ply == v.LargestKnown)
            return T("review.largest_known");
        if (a.LostLead)
            return T("review.lead_lost", ("side", Table.SideName(a.Side)));
        if (a.Loss.Upper == 0)
            return T("review.good");
        return a.Regret > 0
            ? Lost(a)
            : T("review.position", ("n", a.Ply + 1), ("move", Table.Square(a.Played)));
    }

    void Seek(int i)
    {
        notebook.Act(new StudyAction.Seek((uint)i));
        if (!restorePlotFocus)
            Top();
    }

    void Place(byte mv) => notebook.Act(new StudyAction.Place(mv));

    UIElement ReviewPage()
    {
        var v = notebook.View;
        double gap = N(Narrow ? "space.m" : "space.xl");
        double width = Math.Max(240, Math.Min(1110, root.ActualWidth - gap * 2 - 16));
        var all = Stack(N("space.l"));
        all.Width = width;
        all.Margin = new(gap);
        all.HorizontalAlignment = HorizontalAlignment.Center;
        var toolbar = Stack(N("space.xs"), true);
        toolbar.Children.Add(Button(T("review.library"), () => _ = Shelf(), "library"));
        toolbar.Children.Add(Tool("action.import", "import", () => _ = FileIn(), "import"));
        if (v != null)
            toolbar.Children.Add(
                Tool("action.export", "export", () => _ = FileOut(notebook.Export), "export")
            );
        all.Children.Add(toolbar);
        if (notebook.Error != null)
            all.Children.Add(Text(notebook.Error, "label", "regret"));
        if (v == null)
        {
            all.Children.Add(Text(T("review.empty")));
            return all;
        }
        if (v.Count > 1)
        {
            var select = new ComboBox
            {
                ItemsSource = Enumerable
                    .Range(1, (int)v.Count)
                    .Select(n => T("review.game", ("n", n)))
                    .ToArray(),
                SelectedIndex = (int)v.Index,
            };
            AutomationProperties.SetName(select, T("review.choose"));
            Identify(select, "select-game");
            select.SelectionChanged += (_, _) =>
            {
                if (select.SelectedIndex >= 0 && select.SelectedIndex != v.Index)
                {
                    notebook.Act(new StudyAction.Select((uint)select.SelectedIndex));
                    Top();
                }
            };
            (Narrow ? all : toolbar).Children.Add(select);
        }
        var columns = Stack(gap, !Narrow);
        all.Children.Add(columns);
        var stage = Stack(N("space.s"));
        stage.Width = Narrow
            ? width
            : Math.Min((width - gap) * .57, Math.Max(300, root.ActualHeight - 251));
        var details = Stack(N("space.m"));
        details.Width = Narrow ? width : width - gap - stage.Width;
        columns.Children.Add(stage);
        if (Narrow)
            columns.Children.Add(details);
        else
        {
            var scroll = Scroll(details);
            scroll.MaxHeight = Math.Max(315, root.ActualHeight - 165);
            columns.Children.Add(scroll);
        }
        var g = v.Original;
        int i = (int)v.At;
        var draft = v.Draft;
        var line = draft ?? g;
        int index = draft == null ? i : draft.Plies.Length;
        var p = line.Positions[index];
        var decision = v.Rows.FirstOrDefault(r => r.Ply == v.At);
        bool hide = notebook.Concealed;
        var at = Stack(N("space.s"), true);
        int last = draft == null ? -1 : Array.FindLastIndex(draft.Plies, x => x.Mv != 64);
        string name =
            draft != null
                ? (
                    last < 0
                        ? T("review.try")
                        : T(
                            "review.trying",
                            ("side", Table.SideName(draft.Positions[last].Turn)),
                            ("move", Table.Square(draft.Plies[last].Mv))
                        )
                )
            : i < g.Plies.Length ? T("review.before", ("n", i + 1))
            : g.Result != null ? T("review.end")
            : T(i == 0 ? "review.start" : "review.latest");
        at.Children.Add(Text(name, "heading"));
        at.Children.Add(Stone(Side.Black, 15));
        at.Children.Add(Text(p.BlackCount.ToString(), "heading"));
        at.Children.Add(Stone(Side.White, 15));
        at.Children.Add(Text(p.WhiteCount.ToString(), "heading"));
        stage.Children.Add(at);
        board = new Board(colors)
        {
            Previous = board.Previous,
            Width = stage.Width,
            Height = stage.Width,
        };
        board.Draw(
            line.Positions,
            index,
            pref,
            Place,
            loss: hide || draft != null ? null : decision
        );
        stage.Children.Add(board);
        string side = Table.SideName(p.Turn);
        string other = Table.SideName(p.Turn == Side.Black ? Side.White : Side.Black);
        if (draft != null)
        {
            var passed = draft.Plies.LastOrDefault()?.Mv == 64;
            details.Children.Add(
                Text(
                    draft.Result != null ? Outcome(draft, g.Positions[i].Turn)
                        : passed ? T("review.stopped", ("side", other))
                        : T("review.turn", ("side", side)),
                    "title"
                )
            );
            if (notebook.Answer is byte answer && decision?.Best is byte suggestion)
            {
                details.Children.Add(
                    Text(
                        answer == suggestion
                            ? T("review.correct")
                            : T(
                                "review.answer",
                                ("move", Table.Square(answer)),
                                ("best", Table.Square(suggestion))
                            )
                    )
                );
            }
            if (passed)
                details.Children.Add(
                    Text(
                        T("review.passed", ("side", other), ("other", side))
                            + (
                                p.Legal.Length == 1
                                    ? T("review.only", ("move", Table.Square(p.Legal[0].Mv)))
                                    : ""
                            )
                    )
                );
            if (g.Result != null)
                details.Children.Add(
                    Text(
                        T("review.original", ("result", Outcome(g, g.Positions[i].Turn))),
                        "body",
                        "muted"
                    )
                );
            if (p.Legal.Length == 1)
                details.Children.Add(
                    Button(
                        T("review.play_move", ("move", Table.Square(p.Legal[0].Mv))),
                        () => Place(p.Legal[0].Mv),
                        "only-move",
                        true
                    )
                );
            var navigate = Stack(N("space.s"), true);
            navigate.Children.Add(
                Button(
                    i < g.Plies.Length ? T("review.back", ("n", i + 1)) : T("review.return"),
                    () => notebook.Act(new StudyAction.Return()),
                    "return"
                )
            );
            if (last >= 0)
                navigate.Children.Add(
                    Button(
                        T("review.undo"),
                        () => notebook.Act(new StudyAction.Undo()),
                        "trial-undo"
                    )
                );
            details.Children.Add(navigate);
            if (last >= 0)
                details.Children.Add(
                    Button(
                        T("review.keep"),
                        () => notebook.Act(new StudyAction.Keep()),
                        "keep",
                        draft.Result != null
                    )
                );
            if (draft.Result == null)
                details.Children.Add(Button(T("review.practice"), PracticeHere, "practice"));
            return all;
        }
        if (hide)
        {
            details.Children.Add(Text(T("review.guess"), "title"));
            details.Children.Add(Button(T("review.show"), notebook.Quiz, "reveal"));
            return all;
        }
        if (g.Plies.Length > 0)
        {
            var controls = Stack(N("space.xs"), true);
            controls.HorizontalAlignment = HorizontalAlignment.Center;
            foreach (
                var (key, step) in new[]
                {
                    ("first", 0),
                    ("prev", i - 1),
                    ("next", i + 1),
                    ("last", g.Plies.Length),
                }
            )
            {
                var btn = Button("", () => Seek(step), "step-" + key);
                btn.IsEnabled = step >= 0 && step <= g.Plies.Length && step != i;
                btn.Content = Glyph(key, Ink(btn.IsEnabled ? "ink" : "faint"));
                AutomationProperties.SetName(btn, T("action." + key));
                controls.Children.Add(btn);
            }
            stage.Children.Add(controls);
        }
        details.Children.Add(
            Text(
                decision != null ? Moment(v, decision)
                    : i == g.Plies.Length && g.Result != null ? Table.Result(g.Result, p)
                    : p.Legal.Length == 1
                        ? T("review.forced", ("move", Table.Square(p.Legal[0].Mv)))
                    : p.Legal.Length == 0 ? T("review.stopped", ("side", side))
                    : T("review.turn", ("side", side)),
                "title"
            )
        );
        if (decision != null)
        {
            string played = Table.Square(decision.Played);
            string first =
                v.LastChance == decision.Ply && g.Result != null
                    ? T(
                        "review.played_outcome",
                        ("move", played),
                        ("result", Outcome(g, decision.Side))
                    )
                    : T("review.played_line", ("played", played));
            if (v.Comparison is { } c && decision.Best is byte recommended)
            {
                string best = Table.Square(recommended);
                var description =
                    c.PlayedFlips == c.BestFlips
                        ? T("review.same_flips", ("best", best), ("n", c.BestFlips))
                        : T(
                            decision.BestProved && decision.Loss.Lower > 0
                                ? "review.better"
                                : "play.suggest",
                            ("move", best)
                        );
                details.Children.Add(Text(first + description));
                var actions = Stack(N("space.s"), true);
                actions.Children.Add(
                    Button(
                        T("review.try_move", ("move", best)),
                        () => Place(recommended),
                        "trial-best",
                        true
                    )
                );
                actions.Children.Add(
                    Button(
                        T("review.compare"),
                        () =>
                        {
                            notebook.Comparing = !notebook.Comparing;
                            Draw();
                        },
                        "compare"
                    )
                );
                details.Children.Add(actions);
                if (notebook.Comparing)
                {
                    details.Children.Add(Text(T("review.value", ("side", side)), "label", "muted"));
                    details.Children.Add(
                        Text(
                            played
                                + "    "
                                + Score(decision.PlayedValue, Proved(decision.After))
                                + "        "
                                + best
                                + "    "
                                + Score(
                                    decision.BestValue,
                                    decision.BestProved && Proved(decision.Before)
                                ),
                            "heading"
                        )
                    );
                    if (c.ForcesPass)
                        details.Children.Add(
                            Text(
                                T("review.next", ("move", best), ("side", other))
                                    + (
                                        c.NextOnly is byte only
                                            ? T("review.only", ("move", Table.Square(only)))
                                            : ""
                                    )
                            )
                        );
                }
            }
            else
                details.Children.Add(
                    Text(first + (decision.Best == null ? T("review.unknown") : ""))
                );
        }
        else if (i < g.Plies.Length)
            details.Children.Add(
                Text(
                    T(
                        i < v.OpeningLen ? "review.prescribed" : "review.played_line",
                        ("played", Table.Square(g.Plies[i].Mv))
                    )
                )
            );
        if (p.Legal.Length > 0)
        {
            var row = Stack(N("space.s"), true);
            row.Children.Add(
                decision?.Best == null
                    ? Button(T("review.try"), () => notebook.Act(new StudyAction.Begin()), "trial")
                    : Button(T("review.quiz"), notebook.Quiz, "quiz")
            );
            row.Children.Add(Button(T("review.practice"), PracticeHere, "practice"));
            details.Children.Add(row);
        }
        if (v.Saved.Length > 0)
        {
            details.Children.Add(Text(T("review.saved"), "heading"));
            for (int j = 0; j < v.Saved.Length; j++)
            {
                uint idx = (uint)j;
                var variation = v.Saved[j];
                var row = Stack(N("space.s"), true);
                var caption =
                    T("review.before", ("n", variation.At + 1))
                    + "   "
                    + string.Join("  ", variation.Moves.Select(Table.Square));
                var open = Button(
                    caption,
                    () =>
                    {
                        notebook.Act(new StudyAction.Revisit(idx));
                        Top();
                    },
                    "saved-" + j
                );
                open.MaxWidth = details.Width - 90;
                row.Children.Add(open);
                row.Children.Add(
                    Button(
                        T("action.remove"),
                        () => notebook.Act(new StudyAction.Remove(idx)),
                        "remove-" + j
                    )
                );
                details.Children.Add(row);
            }
        }
        Decisions(details, v);
        return all;
    }

    void Decisions(StackPanel host, StudyView v)
    {
        if (v.OpeningLen > 0)
            host.Children.Add(Text(T("review.opening", ("n", v.OpeningLen)), "body", "muted"));
        if (v.Decisions == 0)
        {
            if (v.Original.Plies.Length > v.OpeningLen)
                host.Children.Add(Text(T("review.untouched"), "body", "muted"));
            return;
        }
        host.Children.Add(Text(T("review.decisions"), "heading"));
        host.Children.Add(
            Text(
                T("review.checked", ("n", v.Rows.Length), ("total", v.Decisions))
                    + "     "
                    + T("review.proved", ("n", v.Losses.Sum(x => (int)x.Proved))),
                "label",
                "muted"
            )
        );
        if (v.Rows.Length < v.Decisions || v.Rows.Any(r => !Proved(r.Loss)))
            host.Children.Add(Text(T("review.estimates"), "caption", "muted"));
        var links = Stack(N("space.xs"));
        var used = new HashSet<uint>();
        void Jump(uint? at, string key)
        {
            if (at is not uint i || !used.Add(i))
                return;
            var name =
                T(key, ("n", i + 1))
                + "   "
                + T(
                    "review.position",
                    ("n", i + 1),
                    ("move", Table.Square(v.Original.Plies[i].Mv))
                );
            links.Children.Add(Button(name, () => Seek((int)i), "jump-" + i));
        }
        Jump(v.LastChance, "review.last_win");
        Jump(v.PreviousLoss, "review.swings");
        Jump(
            v.Largest ?? v.LargestKnown,
            v.Largest == null ? "review.largest_known" : "review.largest"
        );
        if (links.Children.Count > 0)
            host.Children.Add(links);
        Chart(host, v.Original, (int)v.At, host.Width, Seek, v.Rows);
        foreach (var x in v.Losses.Where(x => x.Checked > 0))
        {
            var amount = (x.Cents / 100d).ToString("0.##");
            var label =
                Table.SideName(x.Side)
                + "   "
                + (
                    x.Proved == x.Checked
                        ? T("review.total_lost", ("count", x.Mistakes), ("discs", amount))
                        : T("review.loss", ("n", (x.Lower == x.Upper ? "" : "≈") + amount))
                );
            if (x.Lower < x.Upper && x.Lower > 0)
                label += "   ·   " + T("review.minimum", ("n", x.Lower / 100));
            host.Children.Add(Text(label, "body"));
        }
        host.Children.Add(
            Button(
                T(allChoices ? "review.key" : "review.all"),
                () =>
                {
                    allChoices = !allChoices;
                    Draw();
                },
                "decisions"
            )
        );
        var rows = Stack(N("space.xs"));
        var displayed = allChoices ? v.Rows.OrderBy(a => a.Ply) : v.Rows.Where(a => a.Regret > 0);
        foreach (var a in displayed)
        {
            var name = T("review.position", ("n", a.Ply + 1), ("move", Table.Square(a.Played)));
            var item = Button(name, () => Seek((int)a.Ply), "decision-" + a.Ply);
            var content = Stack(3);
            var move = Stack(N("space.s"), true);
            move.Children.Add(Stone(a.Side, 14));
            move.Children.Add(Text(name, "label"));
            if (a.Best is byte recommendation && recommendation != a.Played)
                move.Children.Add(
                    Text(
                        T(
                            a.BestProved && a.Loss.Lower > 0 ? "review.better" : "play.suggest",
                            ("move", Table.Square(recommendation))
                        ),
                        "caption",
                        "muted"
                    )
                );
            content.Children.Add(move);
            content.Children.Add(Text(Lost(a), "label", a.Regret > 0 ? "regret" : "muted"));
            item.Content = content;
            item.HorizontalAlignment = HorizontalAlignment.Stretch;
            item.HorizontalContentAlignment = HorizontalAlignment.Left;
            AutomationProperties.SetName(item, name + "  " + Lost(a));
            rows.Children.Add(item);
        }
        if (rows.Children.Count == 0)
            rows.Children.Add(
                Text(
                    T(v.Rows.Length < v.Decisions ? "review.analyzing" : "review.none"),
                    "label",
                    "muted"
                )
            );
        host.Children.Add(rows);
    }

    async Task Shelf()
    {
        var content = Stack(N("space.m"));
        var dialog = new ContentDialog
        {
            XamlRoot = root.XamlRoot,
            Title = T("review.library"),
            Content = Scroll(content),
            CloseButtonText = T("action.cancel"),
        };
        content.Children.Add(
            Button(
                T("review.current"),
                () =>
                {
                    dialog.Hide();
                    ReviewCurrent();
                },
                "current"
            )
        );
        var text = new TextBox
        {
            Header = T("review.diagram"),
            PlaceholderText = T("review.paste"),
            TextWrapping = TextWrapping.Wrap,
            Description = T("review.format"),
        };
        Identify(text, "diagram");
        content.Children.Add(text);
        content.Children.Add(
            Button(
                T("review.open"),
                () =>
                {
                    try
                    {
                        notebook.Diagram(text.Text);
                        dialog.Hide();
                        Top();
                    }
                    catch (Exception)
                    {
                        text.Description = T("review.file_failed");
                    }
                },
                "open-diagram"
            )
        );
        try
        {
            foreach (var file in Library.Books())
            {
                var row = Stack(N("space.s"), true);
                var name = file.LastWriteTime.ToString("yyyy-MM-dd    HH:mm:ss");
                var open = Button(
                    name,
                    () =>
                    {
                        dialog.Hide();
                        notebook.Open(file.FullName);
                        Top();
                    },
                    "book-" + content.Children.Count,
                    file.FullName == notebook.FileName
                );
                row.Children.Add(open);
                if (file.FullName != notebook.FileName)
                {
                    var remove = Button(T("action.remove"));
                    remove.Click += (_, _) =>
                    {
                        row.Children.Clear();
                        row.Orientation = Orientation.Vertical;
                        row.Children.Add(Text(T("review.confirm_remove", ("title", name))));
                        row.Children.Add(Button(T("action.remove"), () =>
                            {
                                try
                                {
                                    file.Delete();
                                    content.Children.Remove(row);
                                }
                                catch (IOException)
                                {
                                    ShowFailure("file.failed");
                                }
                            }));
                        row.Children.Add(Button(T("action.cancel"), () =>
                            {
                                row.Children.Clear();
                                row.Orientation = Orientation.Horizontal;
                                row.Children.Add(open);
                                row.Children.Add(remove);
                            }));
                    };
                    row.Children.Add(remove);
                }
                content.Children.Add(row);
            }
        }
        catch (Exception)
        {
            content.Children.Add(Text(T("storage.failed"), "body", "regret"));
        }
        await dialog.ShowAsync();
    }
}
