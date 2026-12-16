using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Windows.Storage.Pickers;
using Wuhui.Kernel;
using static Wuhui.Design;

namespace Wuhui;

internal sealed partial class TableWindow
{
    void Choose(FrameworkElement anchor, Seat current, Action<Seat> apply, bool second = false)
    {
        chooser?.Hide();
        var fly = new Flyout();
        chooser = fly;
        var s = Stack(N("space.xs"));
        s.Width = 248;
        s.Children.Add(Text(T("seat.title"), "heading"));
        var field = new TextBox { PlaceholderText = T("seat.remote.placeholder") };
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
        void Option(Seat seat, string id)
        {
            var item = Button(
                Table.Name(seat, second),
                () =>
                {
                    Cancel();
                    fly.Hide();
                    apply(seat);
                },
                "choice-" + id,
                seat == current
            );
            item.HorizontalAlignment = HorizontalAlignment.Stretch;
            s.Children.Add(item);
        }
        Option(new Seat.Human(), "human");
        foreach (var level in Enum.GetValues<Level>())
            Option(new Seat.Wuhui(level), level.ToString().ToLowerInvariant());
        foreach (var url in pref.Remotes ?? [])
            s.Children.Add(Button(url, () => _ = Connect(url)));
        Identify(field, "remote-url");
        s.Children.Add(field);
        s.Children.Add(Button(T("seat.remote.add"), () => _ = Connect(field.Text), "remote-add"));
        var options = Scroll(s);
        options.Background = Ink("surfaceRaised");
        fly.Content = options;
        fly.ShowAt(anchor);
    }

    void SeriesPanel(StackPanel host)
    {
        host.Children.Add(Text(T("series.title"), "title"));
        if (table.Contest == null)
        {
            host.Children.Add(Text(T("series.setup"), "body", "muted"));
            var row = Stack(N("space.s"), true);
            foreach (var first in new[] { true, false })
            {
                var second = !first && plan.A is Seat.Human;
                var btn = Button(
                    Table.Name(first ? plan.A : plan.B, second),
                    null,
                    first ? "series-a" : "series-b"
                );
                btn.Click += (_, _) =>
                    Choose(
                        btn,
                        first ? plan.A : plan.B,
                        x =>
                        {
                            plan = first ? plan with { A = x } : plan with { B = x };
                            Draw();
                        },
                        second
                    );
                row.Children.Add(btn);
            }
            host.Children.Add(row);
            var inputs = Stack(N("space.m"), true);
            var np = new NumberBox
            {
                Header = T("series.pairs"),
                Minimum = 1,
                Maximum = Options.Openings - plan.First,
                Value = plan.Pairs,
                Width = 110,
                SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Compact,
            };
            Identify(np, "series-pairs");
            np.ValueChanged += (_, e) =>
            {
                if (double.IsFinite(e.NewValue))
                    plan = plan with
                    {
                        Pairs = (uint)Math.Clamp(Math.Round(e.NewValue), 1, np.Maximum),
                    };
                if (e.NewValue != plan.Pairs)
                    np.Value = plan.Pairs;
            };
            inputs.Children.Add(np);
            var limits = new ComboBox { Header = T("series.per_move") };
            Identify(limits, "series-time");
            for (uint n = 1; n <= Options.MaxSeconds; n++)
                limits.Items.Add(T("unit.seconds", ("n", n)));
            limits.SelectedIndex = (int)plan.Seconds - 1;
            limits.SelectionChanged += (_, _) =>
            {
                if (limits.SelectedIndex >= 0)
                    plan = plan with { Seconds = (uint)limits.SelectedIndex + 1 };
            };
            inputs.Children.Add(limits);
            host.Children.Add(inputs);
            host.Children.Add(
                Button(T("action.start"), () => table.StartSeries(plan), "start-series", true)
            );
            return;
        }
        var s = competition.Contest!.View();
        host.Children.Add(
            Text(
                T(
                    "series.progress",
                    ("n", (s.Current ?? (uint)(s.Games.Length - 1)) + 1),
                    ("total", s.Total)
                ),
                "body",
                "muted"
            )
        );
        if (
            s.Current != null
            && competition.Deadline is long end
            && competition.View.Clocks?.Running is Side running
        )
        {
            var clock = Text("", "heading", "action");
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
            host.Children.Add(clock);
        }
        var tally = Stack(N("space.xs"));
        tally.Children.Add(
            Text(
                T(
                    "seat.versus",
                    ("first", Table.Name(s.A)),
                    ("second", Table.Name(s.B, s.A is Seat.Human))
                ),
                "heading"
            )
        );
        tally.Children.Add(Text(T("series.perspective"), "caption", "muted"));
        tally.Children.Add(
            Text(
                $"{s.Wins} {T("series.win")}   {s.Draws} {T("series.draw")}   {s.Losses} {T("series.loss")}",
                "heading"
            )
        );
        if (s.Paired is { } paired)
        {
            tally.Children.Add(
                Text(
                    T("series.margin_per_game", ("discs", paired.Margin.ToString("+0.##;-0.##;0")))
                        + " · "
                        + T("series.counted", ("n", paired.Count))
                )
            );
            foreach (
                var (seat, n) in new[]
                {
                    ("series.first", paired.AMin),
                    ("series.second", paired.BMin),
                }
            )
                if (n > 0)
                    tally.Children.Add(
                        Text(T("series.lower", ("seat", T(seat)), ("n", n)), "caption", "muted")
                    );
        }
        host.Children.Add(tally);
        if (s.Games[0].Score != null)
        {
            var list = Stack(2);
            for (int i = 0; i < s.Games.Length && s.Games[i].Score != null; i++)
            {
                int idx = i;
                var game = s.Games[i];
                var result = game.Score!;
                var margin = result.Discs is int score
                    ? score.ToString("+0;-0;0")
                    : T("series.forfeit");
                var desc =
                    T("review.game", ("n", i + 1))
                    + "    "
                    + T(game.ABlack ? "seat.plays_black" : "seat.plays_white")
                    + "    "
                    + T(
                        result.Points == 1 ? "series.win"
                        : result.Points == 0 ? "series.loss"
                        : "series.draw"
                    )
                    + "    "
                    + margin;
                var item = Button(desc, () => ReviewGame(idx), "game-" + idx);
                item.HorizontalAlignment = HorizontalAlignment.Stretch;
                list.Children.Add(item);
            }
            var scroll = Scroll(list);
            scroll.MaxHeight = 210;
            host.Children.Add(scroll);
            host.Children.Add(
                Tool(
                    "action.export",
                    "export",
                    () => _ = FileOut(competition.Contest.Export),
                    "series-export"
                )
            );
        }
        if (s.Games.Length < s.Total)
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
        if (s.Current == null)
            host.Children.Add(Button(T("series.new"), competition.ResetSeries, "series-new", true));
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
        s.Width = Math.Max(280, Math.Min(580, root.ActualWidth - 2 * N("space.xl")));
        s.Margin = new(N("space.xl"));
        s.HorizontalAlignment = HorizontalAlignment.Center;
        s.Children.Add(Text(T("nav.settings"), "title"));
        s.Children.Add(Text(T("settings.appearance"), "heading"));
        var themes = Stack(N("space.s"), true);
        foreach (var key in new[] { "system", "light", "dark" })
            themes.Children.Add(
                Button(
                    T("settings.theme." + key),
                    () => Save(pref with { Theme = key }),
                    "theme-" + key,
                    pref.Theme == key
                )
            );
        s.Children.Add(themes);
        s.Children.Add(Text(T("settings.board"), "heading"));
        void Toggle(string key, bool on, Func<Preferences, bool, Preferences> change)
        {
            var cb = new CheckBox { Content = T("settings." + key), IsChecked = on };
            cb.Resources["CheckBoxCheckBackgroundFillChecked"] = Ink("action");
            cb.Resources["CheckBoxCheckBackgroundStrokeChecked"] = Ink("action");
            cb.Resources["CheckBoxCheckGlyphForegroundChecked"] = Ink("onAction");
            cb.Click += (_, _) => Save(change(pref, cb.IsChecked == true));
            s.Children.Add(cb);
        }
        Toggle("show_legal", pref.Legal, (p, x) => p with { Legal = x });
        Toggle("show_suggestion", pref.Suggest, (p, x) => p with { Suggest = x });
        Toggle("show_coords", pref.Coordinates, (p, x) => p with { Coordinates = x });
        Toggle("show_details", pref.Details, (p, x) => p with { Details = x });
        Toggle("sound", pref.Sound, (p, x) => p with { Sound = x });
        s.Children.Add(Text(T("settings.engines"), "heading"));
        if (pref.Remotes is not { Length: > 0 })
            s.Children.Add(Text(T("settings.engines.none"), "body", "muted"));
        else
            foreach (var u in pref.Remotes)
            {
                var row = Stack(N("space.xs"), true);
                var label = Text(u, "label");
                label.MaxWidth = 190;
                row.Children.Add(label);
                row.Children.Add(
                    Button(T("action.remove"), () =>
                        Save(
                            pref with
                            {
                                Remotes = (pref.Remotes ?? []).Where(x => x != u).ToArray(),
                            }
                        )
                    )
                );
                s.Children.Add(row);
            }
        s.Children.Add(Text(T("settings.about"), "heading"));
        s.Children.Add(
            Text(
                T("settings.version", ("version", Product.GetProperty("version").GetString()!)),
                "body",
                "muted"
            )
        );
        var update = Stack(N("space.s"), true);
        if (Installation.Updates is { } updates)
        {
            update.Children.Add(
                Button(T("update.check"), () => _ = CheckNow(updates), "update-check")
            );
            if (checkNote != null)
                update.Children.Add(Text(checkNote, "label", "muted"));
        }
        else
        {
            update.Children.Add(Text(T("update.portable"), "label", "muted"));
            update.Children.Add(
                new HyperlinkButton
                {
                    Content = T("update.page"),
                    NavigateUri = new Uri(Product.GetProperty("origin").GetString() + "/download/"),
                }
            );
        }
        s.Children.Add(update);
        var links = Stack(N("space.s"), true);
        var license = Button(T("settings.license"));
        license.Click += (_, _) =>
            new Flyout
            {
                Content = Scroll(
                    new TextBlock
                    {
                        Text = File.ReadAllText(Path.Combine(AppContext.BaseDirectory, "LICENSE")),
                        MaxWidth = 420,
                        TextWrapping = TextWrapping.Wrap,
                    }
                ),
            }.ShowAt(license);
        links.Children.Add(license);
        links.Children.Add(
            new HyperlinkButton
            {
                Content = T("settings.integration"),
                NavigateUri = new Uri(Product.GetProperty("origin").GetString() + "/protocol/"),
            }
        );
        s.Children.Add(links);
        return s;
    }
}
