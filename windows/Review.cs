using Linen.UI;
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

    readonly StackPanel reviewSheet = Stack(N("space.l"));
    (uint count, uint index, bool narrow, string? error)? reviewScope;
    StackPanel reviewStage = null!,
        reviewDetails = null!;

    PageHeader ReviewHeader(uint count, uint index)
    {
        var toolbar = new WrapRow { Gap = N("space.s") };
        toolbar.Children.Add(Tool("review.library", "library", () => _ = Shelf(), "library"));
        toolbar.Children.Add(Tool("action.import", "import", () => _ = FileIn(), "import"));
        if (count > 0)
            toolbar.Children.Add(
                Tool("action.export", "export", () => _ = FileOut(notebook.Export), "export")
            );
        UIElement? games = null;
        if (count > 1)
        {
            void SelectGame(uint n)
            {
                if (index == n)
                    return;
                notebook.Act(new StudyAction.Select(n));
                Top();
            }
            var prev = Tool(
                "review.prev_game",
                "prev",
                () => SelectGame(index - 1),
                "prev-game",
                true
            );
            var next = Tool(
                "review.next_game",
                "next",
                () => SelectGame(index + 1),
                "next-game",
                true
            );
            prev.IsEnabled = index > 0;
            next.IsEnabled = index + 1 < count;
            ToolTipService.SetToolTip(prev, T("review.prev_game"));
            ToolTipService.SetToolTip(next, T("review.next_game"));
            var chapters = Enumerable
                .Range(0, (int)count)
                .Select(i => new Option(i.ToString(), T("review.game", ("n", i + 1))))
                .ToArray();
            var picker = Kit.TextPicker(
                T("review.choose"),
                chapters,
                index.ToString(),
                key => SelectGame(uint.Parse(key)),
                search: count > 8 ? (T("action.search"), T("search.empty")) : null
            );
            Identify(picker, "select-game");
            games = Kit.Line(N("space.s"), prev, picker, next);
        }
        return new PageHeader(T("nav.review"), scope: games, actions: toolbar);
    }

    FrameworkElement ReviewPage()
    {
        var v = notebook.View;
        double gap = N(Narrow ? "space.m" : "space.xl");
        double width = Math.Max(240, Math.Min(1110, root.ActualWidth - gap * 2 - 16));
        var all = reviewSheet;
        all.Width = width;
        all.Margin = new(gap);
        all.HorizontalAlignment = HorizontalAlignment.Center;
        // Keep the chapter picker and the scroll host alive while the audit advances.
        // A new result changes their contents, never the reader's place in the list.
        var scope = (count: v?.Count ?? 0, index: v?.Index ?? 0, Narrow, notebook.Error);
        if (scope != reviewScope || (!Narrow && inspector == null))
        {
            all.Children.Clear();
            all.Children.Add(ReviewHeader(scope.count, scope.index));
            if (notebook.Error != null)
                all.Children.Add(Text(notebook.Error, "label", "regret"));
            if (v == null)
            {
                all.Children.Add(Text(T("review.empty")));
                reviewScope = null;
                return all;
            }
            var columns = Stack(gap, !Narrow);
            all.Children.Add(columns);
            reviewStage = Stack(N("space.s"));
            reviewDetails = Stack(N("space.m"));
            columns.Children.Add(reviewStage);
            columns.Children.Add(
                Narrow ? reviewDetails : Inspector(reviewDetails, root.ActualHeight - 165)
            );
            reviewScope = scope;
        }
        if (v == null)
            return all;
        var stage = reviewStage;
        var details = reviewDetails;
        stage.Children.Clear();
        details.Children.Clear();
        stage.Width = Narrow
            ? width
            : Math.Min((width - gap) * .57, Math.Max(300, root.ActualHeight - 251));
        details.Width = Narrow ? width : width - gap - stage.Width;
        if (!Narrow)
            inspector!.MaxHeight = Math.Max(300, root.ActualHeight - 165);
        var g = v.Original;
        int i = (int)v.At;
        var draft = v.Draft;
        var line = draft ?? g;
        int index = draft == null ? i : draft.Plies.Length;
        var p = line.Positions[index];
        var decision = v.Rows.FirstOrDefault(r => r.Ply == v.At);
        bool hide = notebook.Concealed;
        var at = new WrapRow { Gap = N("space.s") };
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
            var navigate = new WrapRow { Gap = N("space.s") };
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
                var btn = Tool("action." + key, key, () => Seek(step), "step-" + key, true);
                btn.IsEnabled = step >= 0 && step <= g.Plies.Length && step != i;
                btn.MinWidth = N("size.target");
                ToolTipService.SetToolTip(btn, T("action." + key));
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
                var actions = new WrapRow { Gap = N("space.s") };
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
            var row = new WrapRow { Gap = N("space.s") };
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
            var saved = Stack();
            for (int j = 0; j < v.Saved.Length; j++)
            {
                uint idx = (uint)j;
                var variation = v.Saved[j];
                var remove = Kit.TextAction(T("action.remove"), () =>
                    notebook.Act(new StudyAction.Remove(idx))
                );
                Identify(remove, "remove-" + j);
                var entry = Kit.ListRow(
                    T("review.before", ("n", variation.At + 1)),
                    string.Join("  ", variation.Moves.Select(Table.Square)),
                    trailing: remove,
                    open: () =>
                    {
                        notebook.Act(new StudyAction.Revisit(idx));
                        Top();
                    }
                );
                Identify(entry.Command!, "saved-" + j);
                saved.Children.Add(entry);
            }
            details.Children.Add(saved);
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
        var rows = Stack();
        var displayed = allChoices ? v.Rows.OrderBy(a => a.Ply) : v.Rows.Where(a => a.Regret > 0);
        foreach (var a in displayed)
        {
            var name = T("review.position", ("n", a.Ply + 1), ("move", Table.Square(a.Played)));
            string? alternative =
                a.Best is byte recommendation && recommendation != a.Played
                    ? T(
                        a.BestProved && a.Loss.Lower > 0 ? "review.better" : "play.suggest",
                        ("move", Table.Square(recommendation))
                    )
                    : null;
            var item = Kit.ListRow(
                name,
                alternative,
                Stone(a.Side, 14),
                value: Kit.Text(Lost(a), Role.Label, a.Regret > 0 ? "regret" : "muted"),
                open: () => Seek((int)a.Ply)
            );
            Identify(item.Command!, "decision-" + a.Ply);
            if (a.Ply == v.At)
                item.Command!.Ground(Ink("surface"));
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
            RequestedTheme = root.ActualTheme,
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
        var text = Kit.Field("", T("review.paste"), T("review.diagram"));
        text.Header = T("review.diagram");
        text.TextWrapping = TextWrapping.Wrap;
        text.Description = T("review.format");
        text.TextChanging += (_, _) => text.Description = T("review.format");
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
                "open-diagram",
                true
            )
        );
        try
        {
            var books = Stack();
            content.Children.Add(books);
            foreach (var file in Library.Books())
            {
                var name = file.LastWriteTime.ToString("yyyy-MM-dd    HH:mm:ss");
                var row = Stack(N("space.s"));
                var active = file.FullName == notebook.FileName;
                var id = "book-" + (books.Children.Count + 3);
                void ConfirmRemoval()
                {
                    row.Children.Clear();
                    row.Children.Add(Text(T("review.confirm_remove", ("title", name))));
                    var remove = Kit.Action(
                        T("action.remove"),
                        () =>
                        {
                            try
                            {
                                file.Delete();
                                books.Children.Remove(row);
                            }
                            catch (Exception e)
                                when (e is IOException or UnauthorizedAccessException)
                            {
                                row.Children.Add(Text(T("file.failed"), "label", "regret"));
                            }
                        },
                        colour: "regret"
                    );
                    row.Children.Add(Kit.Picks(Button(T("action.cancel"), ShowBook), remove));
                }
                void ShowBook()
                {
                    row.Children.Clear();
                    var entry = Kit.ListRow(
                        name,
                        trailing: active
                            ? null
                            : Kit.TextAction(T("action.remove"), ConfirmRemoval),
                        value: active ? Kit.Text("✓", Role.Body, "brand", true) : null,
                        open: () =>
                        {
                            dialog.Hide();
                            if (active)
                                return;
                            notebook.Open(file.FullName);
                            Top();
                        }
                    );
                    Identify(entry.Command!, id);
                    row.Children.Add(entry);
                }
                ShowBook();
                books.Children.Add(row);
            }
        }
        catch (Exception)
        {
            content.Children.Add(Text(T("storage.failed"), "body", "regret"));
        }
        await dialog.ShowAsync();
    }
}
