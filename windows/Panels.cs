using Linen.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.Storage.Pickers;
using Wuhui.Kernel;
using static Wuhui.Design;

namespace Wuhui;

internal sealed partial class TableWindow
{
    static string? SeatNote(Seat seat) =>
        seat switch
        {
            Seat.Wuhui local => T("level." + local.Level.ToString().ToLowerInvariant() + ".note"),
            Seat.Remote remote => remote.Url,
            _ => null,
        };

    void Choose(FrameworkElement anchor, Seat current, Action<Seat> apply, bool second = false)
    {
        chooser?.Hide();
        var fly = new Flyout();
        chooser = fly;
        var s = Stack(N("space.s"));
        s.Width = Math.Min(304, root.ActualWidth - 96);
        s.Children.Add(Text(T("seat.title"), "heading"));
        var field = Kit.Field("", T("seat.remote.placeholder"), T("seat.remote"));
        CancellationTokenSource? pending = null;
        bool submitted = false;
        void Cancel()
        {
            var previous = pending;
            pending = null;
            previous?.Cancel();
            submitted = false;
        }
        // Invalidate before a new click. TextChanged arrives after rendering.
        field.TextChanging += (_, _) => Cancel();
        field.TextChanged += (_, _) =>
        {
            if (!submitted)
                field.Description = null;
        };
        fly.Closing += (_, _) => Cancel();
        async Task Connect(string value)
        {
            Cancel();
            submitted = true;
            if (
                !Uri.TryCreate(value.Trim(), UriKind.Absolute, out var uri)
                || uri.Scheme is not ("ws" or "wss")
                || uri.Host.Length == 0
                || uri.UserInfo.Length > 0
                || uri.Fragment.Length > 0
            )
            {
                field.Description = T("seat.remote.failed");
                return;
            }
            var url = uri.AbsoluteUri;
            using var deadline = new CancellationTokenSource(3500);
            pending = deadline;
            field.Description = T("seat.remote.connecting");
            bool? ok;
            try
            {
                var reply = await Table.Exchange(url, WuhuiAppMethods.Ping(), deadline.Token);
                ok = WuhuiAppMethods.AcceptsPong(reply);
            }
            catch (Exception)
            {
                ok = null;
            }
            if (pending != deadline || chooser != fly)
                return;
            pending = null;
            if (ok != true)
            {
                field.Description = T(
                    ok == false ? "seat.remote.incompatible" : "seat.remote.failed"
                );
                return;
            }
            fly.Hide();
            if (!(pref.Remotes ?? []).Contains(url))
                Save(pref with { Remotes = (pref.Remotes ?? []).Append(url).ToArray() });
            apply(new Seat.Remote(url));
        }
        var choices = Stack();
        void Option(Seat seat, string id)
        {
            string name = seat is Seat.Remote remote ? remote.Url : Table.Name(seat, second);
            var selected = seat == current;
            var role = seat switch
            {
                Seat.Human => "human",
                Seat.Remote => "remote",
                _ => "engine",
            };
            var entry = Kit.ListRow(
                name,
                seat is Seat.Wuhui ? SeatNote(seat) : null,
                leading: Kit.Icon(At("glyph." + role).GetString()!, 18, "muted", 24),
                value: selected ? Kit.Text("✓", Role.Body, "brand", true) : null,
                open: () =>
                {
                    if (seat is Seat.Remote target)
                    {
                        field.Text = target.Url;
                        _ = Connect(target.Url);
                        return;
                    }
                    Cancel();
                    fly.Hide();
                    apply(seat);
                }
            );
            Identify(entry.Command!, "choice-" + id);
            choices.Children.Add(entry);
        }
        s.Children.Add(choices);
        Option(new Seat.Human(), "human");
        foreach (var level in Enum.GetValues<Level>())
            Option(new Seat.Wuhui(level), level.ToString().ToLowerInvariant());
        foreach (var url in pref.Remotes ?? [])
            Option(new Seat.Remote(url), "remote-" + choices.Children.Count);
        choices.Children.Add(Kit.Hairline());
        field.KeyDown += (_, args) =>
        {
            if (args.Key != Windows.System.VirtualKey.Enter)
                return;
            args.Handled = true;
            _ = Connect(field.Text);
        };
        Identify(field, "remote-url");
        s.Children.Add(field);
        var add = Button(T("seat.remote.add"), () => _ = Connect(field.Text), "remote-add");
        add.HorizontalAlignment = HorizontalAlignment.Stretch;
        s.Children.Add(add);
        var options = Scroll(s);
        options.MaxHeight = Math.Max(200, root.ActualHeight - 140);
        fly.Content = options;
        fly.ShowAt(anchor);
    }

    static StackPanel Standing(SeriesView s)
    {
        var summary = Stack(N("space.s"));
        var score = new Grid { ColumnSpacing = N("space.s") };
        score.ColumnDefinitions.Add(new());
        score.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        score.ColumnDefinitions.Add(new());
        void Column(int column, string main, string label)
        {
            var align = column switch
            {
                0 => HorizontalAlignment.Left,
                1 => HorizontalAlignment.Center,
                _ => HorizontalAlignment.Right,
            };
            var value = Text(main, column == 1 ? "title" : "heading");
            value.HorizontalAlignment = align;
            if (column == 1)
                Identify(value, "series-points");
            var caption = Text(label, "caption", "muted");
            caption.HorizontalAlignment = align;
            var entry = Kit.Column(2, value, caption);
            entry.VerticalAlignment = VerticalAlignment.Center;
            Grid.SetColumn(entry, column);
            score.Children.Add(entry);
        }
        var half = s.Draws * .5;
        Column(0, Table.Name(s.A), T("series.first"));
        Column(1, $"{s.Wins + half:0.#} : {s.Losses + half:0.#}", T("series.points"));
        Column(2, Table.Name(s.B, s.A is Seat.Human), T("series.second"));
        summary.Children.Add(score);
        if (s.Rate is not double rate)
            return summary;

        static string Percent(double fraction) => $"{fraction * 100:0.#}%";
        void Line(string value, string id, string role = "label", string color = "muted")
        {
            var line = Text(value, role, color);
            Identify(line, id);
            summary.Children.Add(line);
        }
        summary.Children.Add(Kit.Hairline());
        var counts =
            $"{s.Wins} {T("series.win")}   {s.Draws} {T("series.draw")}   {s.Losses} {T("series.loss")}";
        var rateText = $"{T("series.rate")} {Percent(rate)}";
        Line($"{T("series.first")}  ·  {counts}  ·  {rateText}", "series-rate", "body", "ink");
        var counted = T("series.counted", ("n", s.Paired?.Count ?? 0));
        if (s.Paired is { } paired)
        {
            var margin = T(
                "series.margin_per_game",
                ("discs", paired.Margin.ToString("+0.##;-0.##;0"))
            );
            counted = margin + "  ·  " + counted;
        }
        Line(counted, "series-counted");
        if (s.Score95 is { } interval)
        {
            Line(
                $"{T("series.score95")}  {Percent(interval.Low)} – {Percent(interval.High)}",
                "series-range"
            );
            summary.Children.Add(Text(T("series.intervalHint"), "caption", "muted"));
        }
        if (s.Forfeits > 0)
            Line(T("series.forfeits", ("n", s.Forfeits)), "series-forfeits");
        var assessment = s.Assessment switch
        {
            Assessment.OnePair => T("series.one_pair"),
            Assessment.Stopped => T("series.stopped"),
            Assessment.Uncertain => T("series.uncertain"),
            Assessment.First => T("series.advantage", ("seat", T("series.first"))),
            Assessment.Second => T("series.advantage", ("seat", T("series.second"))),
            _ => null,
        };
        if (assessment != null)
            Line(assessment, "series-assessment", "label", "ink");
        if (s.Current == null && s.Paired is { } p && (p.AMin > 0 || p.BMin > 0))
            Line(T("series.lower", ("a", p.AMin), ("b", p.BMin)), "series-lower", "caption");
        return summary;
    }

    void SeriesPanel(StackPanel host, StackPanel stage, SeriesView s)
    {
        var progress = T(
            "series.progress",
            ("n", (s.Current ?? (uint)(s.Games.Length - 1)) + 1),
            ("total", s.Total)
        );
        var opening = s.Seed == null ? T("series.standard") : T("series.xot");
        host.Children.Add(Kit.Heading(T("series.title"), opening + "  ·  " + progress));
        if (
            s.Current != null
            && competition.Deadline is long end
            && competition.View.Clocks?.Running is Side running
        )
        {
            var clock = Text("", "heading", "brand");
            var timer = DispatcherQueue.CreateTimer();
            timer.Interval = TimeSpan.FromMilliseconds(100);
            void Tick()
            {
                var seconds = Math.Max(0, end - Environment.TickCount64) / 1000d;
                clock.Text = T(
                    "play.over.clock",
                    ("side", Table.SideName(running)),
                    ("seconds", seconds.ToString("0.0"))
                );
                if (seconds == 0)
                    timer.Stop();
            }
            timer.Tick += (_, _) => Tick();
            clock.Loaded += (_, _) =>
            {
                timer.Start();
                Tick();
            };
            clock.Unloaded += (_, _) => timer.Stop();
            if (Narrow)
                stage.Children.Insert(0, clock);
            else
                host.Children.Add(clock);
        }
        host.Children.Add(Standing(s));
        if (s.Seed is uint id)
        {
            var seed = Text($"{T("series.seed")}  {id}", "caption", "muted");
            seed.IsTextSelectionEnabled = true;
            Identify(seed, "series-seed");
            host.Children.Add(seed);
        }
        if (s.Current == null)
            host.Children.Add(
                Button(
                    T("series.new"),
                    () =>
                    {
                        Top();
                        if (plan?.Opening is Opening.Xot draw)
                            plan = plan with { Opening = draw with { Seed = NewSeed(draw.Seed) } };
                        competition.ResetSeries();
                    },
                    "series-new",
                    true
                )
            );
        else if (s.Games.Length < s.Total)
            host.Children.Add(
                Button(
                    T("series.finish"),
                    () =>
                    {
                        competition.Contest!.FinishPair();
                        Draw();
                    },
                    "series-finish"
                )
            );
        int played = (int)(s.Current ?? (uint)s.Games.Length);
        if (played == 0)
            return;
        var export = Tool(
            "action.export",
            "export",
            () => _ = FileOut(competition.Contest!.Export),
            "series-export"
        );
        export.HorizontalAlignment = HorizontalAlignment.Right;
        host.Children.Add(Kit.ListRow(T("series.results"), trailing: export));
        // A long tournament can contain thousands of games. Only its recent games
        // belong on the live table; the full index is built on demand.
        const int recent = 8;
        var list = Stack();
        if (played > recent)
        {
            var choose = Kit.TextAction(T("review.choose"), () => _ = GameIndex(s.Games, played));
            Identify(choose, "series-games");
            list.Children.Add(choose);
        }
        for (int i = Math.Max(0, played - recent); i < played; i++)
        {
            int idx = i;
            var game = s.Games[i];
            var item = Kit.ListRow(
                T("review.game", ("n", i + 1)),
                T(game.ABlack ? "seat.plays_black" : "seat.plays_white"),
                Stone(game.ABlack ? Side.Black : Side.White, 18),
                value: Kit.Text(Standing(game), Role.Body, bold: true),
                open: () => ReviewGame(idx)
            );
            Identify(item.Command!, "game-" + idx);
            list.Children.Add(item);
        }
        host.Children.Add(list);
    }

    static string Standing(SeriesGame game)
    {
        var result = game.Score!;
        var margin = result.Discs is int score ? score.ToString("+0;-0;0") : T("series.forfeit");
        var outcome = T(
            result.Points == 1 ? "series.win"
            : result.Points == 0 ? "series.loss"
            : "series.draw"
        );
        return $"{outcome}   {margin}";
    }

    async Task GameIndex(SeriesGame[] games, int played)
    {
        var dialog = new ContentDialog
        {
            XamlRoot = root.XamlRoot,
            RequestedTheme = root.ActualTheme,
            Title = T("series.results"),
            CloseButtonText = T("action.cancel"),
        };
        var rows = games
            .Take(played)
            .Select(
                (game, i) =>
                    new Option(
                        "game-" + i,
                        T("review.game", ("n", i + 1)),
                        T(game.ABlack ? "seat.plays_black" : "seat.plays_white")
                            + " · "
                            + Standing(game)
                    )
            )
            .ToArray();
        dialog.Content = new OptionList(
            T("review.choose"),
            rows,
            null,
            key =>
            {
                dialog.Hide();
                ReviewGame(int.Parse(key[5..]));
            },
            T("action.search"),
            T("search.empty")
        );
        await dialog.ShowAsync();
    }

    async Task FileIn()
    {
        try
        {
            var pick = new FileOpenPicker();
            WinRT.Interop.InitializeWithWindow.Initialize(
                pick,
                WinRT.Interop.WindowNative.GetWindowHandle(this)
            );
            pick.FileTypeFilter.Add(".games");
            if (await pick.PickSingleFileAsync() is { } file)
            {
                var data = await File.ReadAllBytesAsync(file.Path);
                notebook.Import(data);
                Top();
            }
        }
        catch (Exception)
        {
            ShowFailure("review.file_failed");
        }
    }

    async Task FileOut(Func<byte[]> export)
    {
        try
        {
            var bytes = export();
            var pick = new FileSavePicker { SuggestedFileName = Design.Latin };
            WinRT.Interop.InitializeWithWindow.Initialize(
                pick,
                WinRT.Interop.WindowNative.GetWindowHandle(this)
            );
            pick.FileTypeChoices.Add(T("play.moves"), new List<string> { ".games" });
            if (await pick.PickSaveFileAsync() is { } file)
                await File.WriteAllBytesAsync(file.Path, bytes);
        }
        catch (Exception)
        {
            ShowFailure("file.failed");
        }
    }

    UIElement Settings()
    {
        var s = Stack(N("space.l"));
        s.Width = Math.Max(280, Math.Min(620, root.ActualWidth - 2 * N("space.xl")));
        s.HorizontalAlignment = HorizontalAlignment.Center;
        s.Margin = new(N("space.xl"));
        s.Children.Add(Kit.Heading(T("nav.settings")));
        var theme = Kit.Choice(
            new[] { "system", "light", "dark" }
                .Select(key => ("theme-" + key, T("settings.theme." + key)))
                .ToArray(),
            "theme-" + pref.Theme,
            key => Save(pref with { Theme = key[6..] }, redraw: false),
            label: T("settings.appearance")
        );
        s.Children.Add(Kit.ListRow(T("settings.appearance"), trailing: theme));
        s.Children.Add(Text(T("settings.board"), "heading"));
        var boardSettings = Stack();
        void Toggle(string key, bool on, Func<Preferences, bool, Preferences> change)
        {
            var title = T("settings." + key);
            var control = Kit.Switch(on, value => Save(change(pref, value), redraw: false), title);
            Identify(control, "settings-" + key);
            boardSettings.Children.Add(Kit.ListRow(title, trailing: control));
        }
        Toggle("show_legal", pref.Legal, (p, x) => p with { Legal = x });
        Toggle("show_suggestion", pref.Suggest, (p, x) => p with { Suggest = x });
        Toggle("show_coords", pref.Coordinates, (p, x) => p with { Coordinates = x });
        Toggle("show_details", pref.Details, (p, x) => p with { Details = x });
        Toggle("sound", pref.Sound, (p, x) => p with { Sound = x });
        s.Children.Add(boardSettings);

        var engines = Stack();
        var docs = new HyperlinkButton
        {
            Content = T("settings.integration"),
            NavigateUri = new Uri(Product.GetProperty("origin").GetString() + "/protocol/"),
        };
        engines.Children.Add(
            Kit.ListRow(
                T("settings.engines"),
                pref.Remotes is { Length: > 0 } ? null : T("settings.engines.none"),
                trailing: docs
            )
        );
        foreach (var address in pref.Remotes ?? [])
        {
            var remove = Kit.TextAction(T("action.remove"), () =>
                Save(
                    pref with
                    {
                        Remotes = (pref.Remotes ?? []).Where(x => x != address).ToArray(),
                    }
                )
            );
            engines.Children.Add(Kit.ListRow(address, trailing: remove));
        }
        s.Children.Add(engines);
        s.Children.Add(Text(T("settings.about"), "heading"));
        var about = Stack();
        var version = T(
            "settings.version",
            ("version", Product.GetProperty("version").GetString()!)
        );
        if (Installation.Updates is { } updates)
        {
            var check = Button(T("update.check"), () => _ = CheckNow(updates), "update-check");
            check.IsEnabled = checkNote != T("update.checking");
            about.Children.Add(Kit.ListRow(version, checkNote, trailing: check));
        }
        else
            about.Children.Add(
                Kit.ListRow(
                    version,
                    T("update.portable"),
                    trailing: new HyperlinkButton
                    {
                        Content = T("update.page"),
                        NavigateUri = new Uri(
                            Product.GetProperty("origin").GetString() + "/download/"
                        ),
                    }
                )
            );
        ListEntry? license = null;
        license = Kit.ListRow(T("settings.license"), open: () =>
            new Flyout
            {
                Content = Scroll(
                    new TextBlock
                    {
                        Text = File.ReadAllText(Path.Combine(AppContext.BaseDirectory, "LICENSE")),
                        MaxWidth = Math.Min(420, root.ActualWidth - 112),
                        TextWrapping = TextWrapping.Wrap,
                        IsTextSelectionEnabled = true,
                    }
                ),
            }.ShowAt(license!.Command)
        );
        Identify(license.Command!, "license");
        about.Children.Add(license);
        s.Children.Add(about);
        return s;
    }
}
