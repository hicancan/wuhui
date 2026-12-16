using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using Windows.Foundation;
using Windows.System;
using Wuhui.Kernel;
using static Wuhui.Design;
using GridLength = Microsoft.UI.Xaml.GridLength;

namespace Wuhui;

internal sealed partial class TableWindow : Window
{
    int sounded;
    readonly Grid root = new(),
        header = new(),
        body = new();
    readonly Table practice = new(),
        competition = new(true);
    readonly Notebook notebook = new();
    Table table => page == "series" ? competition : practice;
    readonly ScrollViewer viewport = Scroll(new Grid());
    Board board;
    Preferences pref = Preferences.Load();
    string page = "play";
    bool loaded;
    static readonly SeriesOptions Options = WuhuiAppMethods.SeriesOptions();
    SeriesPlan plan = Options.Plan;
    int cursor = -1;
    Flyout? chooser;
    readonly InfoBar notice = new()
    {
        IsOpen = false,
        Severity = InfoBarSeverity.Informational,
        VerticalAlignment = VerticalAlignment.Top,
        HorizontalAlignment = HorizontalAlignment.Center,
        MaxWidth = 560,
    };
    string? checkNote;
    static Geometry Wordmark =>
        (Geometry)
            Microsoft.UI.Xaml.Markup.XamlBindingHelper.ConvertValue(typeof(Geometry), Outline);
    readonly Palette colors = new();
    bool Dark => root.ActualTheme == ElementTheme.Dark;
    bool Narrow => root.ActualWidth < N("breakpoint.medium");

    SolidColorBrush Ink(string role) => colors.Brush("color.$." + role);

    static void Identify(DependencyObject e, string name) =>
        AutomationProperties.SetAutomationId(e, name);

    static StackPanel Stack(double gap = 0, bool row = false) =>
        new() { Spacing = gap, Orientation = row ? Orientation.Horizontal : Orientation.Vertical };

    TextBlock Text(string label, string style = "body", string color = "ink")
    {
        var t = new TextBlock
        {
            Text = label,
            FontSize = N("type." + style + ".size"),
            Foreground = Ink(color),
            FontFamily = new FontFamily("Segoe UI Variable, Microsoft YaHei UI"),
            TextWrapping = TextWrapping.Wrap,
            VerticalAlignment = VerticalAlignment.Center,
        };
        if (style is "heading" or "title")
            t.FontWeight = Microsoft.UI.Text.FontWeights.SemiBold;
        Microsoft.UI.Xaml.Documents.Typography.SetNumeralAlignment(t, FontNumeralAlignment.Tabular);
        return t;
    }

    Button Button(string label, Action? click = null, string id = "", bool primary = false)
    {
        var b = new Button
        {
            Content = label,
            MinHeight = N("size.control"),
            CornerRadius = new(N("radius.control")),
            Padding = new(N("space.m"), N("space.xs"), N("space.m"), N("space.xs")),
            Foreground = Ink(primary ? "onAction" : "ink"),
            Background = Ink(primary ? "action" : "surface"),
            BorderThickness = new(0),
        };
        if (id != "")
            Identify(b, id);
        if (click != null)
            b.Click += (_, _) => click();
        return b;
    }

    public TableWindow()
    {
        board = new(colors);
        Title = Design.Name;
        SystemBackdrop = new MicaBackdrop();
        ExtendsContentIntoTitleBar = true;
        AppWindow.SetIcon(System.IO.Path.Combine(AppContext.BaseDirectory, "Assets/Wuhui.ico"));
        root.RowDefinitions.Add(new() { Height = new GridLength(N("size.header")) });
        root.RowDefinitions.Add(new() { Height = new GridLength(1, GridUnitType.Star) });
        root.Children.Add(header);
        root.Children.Add(body);
        Grid.SetRow(body, 1);
        body.Children.Add(viewport);
        Content = root;
        SetTheme();
        practice.Suggest = pref.Suggest;
        root.Loaded += (_, _) =>
        {
            FitDisplay();
            loaded = true;
            ApplyTheme();
            practice.Run();
        };
        root.SizeChanged += (_, _) =>
        {
            if (loaded)
                Draw();
        };
        root.ActualThemeChanged += (_, _) =>
        {
            if (loaded)
                ApplyTheme();
        };
        notice.Margin = new(N("space.l"));
        notice.Background = Ink("surfaceRaised");
        notice.BorderBrush = Ink("line");
        notice.CornerRadius = new(N("radius.card"));
        notice.Translation = new System.Numerics.Vector3(0, 0, 32);
        root.Children.Add(notice);
        Grid.SetRow(notice, 1);
        if (Installation.Updates is { } updates)
            updates.Changed += () => DispatcherQueue.TryEnqueue(() => Offer(updates));
        practice.Changed += () =>
        {
            if (page == "play")
                Draw();
        };
        competition.Changed += () =>
        {
            if (page == "series")
                Draw();
        };
        notebook.Changed += () =>
        {
            if (page == "review")
                Draw();
        };
        Closed += (_, _) =>
        {
            loaded = false;
            notebook.Dispose();
            competition.Dispose();
            practice.Dispose();
        };
        Key(VirtualKey.Z, VirtualKeyModifiers.Control, () =>
        {
            if (page == "play")
                practice.Undo();
            else if (page == "review" && notebook.View?.Draft?.Plies.Length > 0)
                notebook.Act(new StudyAction.Undo());
        });
        Key(VirtualKey.N, VirtualKeyModifiers.Control, () =>
        {
            if (page == "play")
                NewGame();
        });
        foreach (
            var k in new[] { VirtualKey.Left, VirtualKey.Right, VirtualKey.Up, VirtualKey.Down }
        )
            Key(k, VirtualKeyModifiers.None, () => Arrow(k));
    }

    void FitDisplay()
    {
        var area = Microsoft
            .UI.Windowing.DisplayArea.GetFromWindowId(
                AppWindow.Id,
                Microsoft.UI.Windowing.DisplayAreaFallback.Nearest
            )
            .WorkArea;
        double scale = root.XamlRoot.RasterizationScale;
        int width = Math.Min((int)(1220 * scale), area.Width - 32);
        int height = Math.Min((int)(840 * scale), area.Height - 32);
        if (AppWindow.Presenter is Microsoft.UI.Windowing.OverlappedPresenter presenter)
        {
            presenter.PreferredMinimumWidth = Math.Min(width, (int)(456 * scale));
            presenter.PreferredMinimumHeight = Math.Min(height, (int)(500 * scale));
        }
        AppWindow.MoveAndResize(
            new Windows.Graphics.RectInt32(
                area.X + (area.Width - width) / 2,
                area.Y + (area.Height - height) / 2,
                width,
                height
            )
        );
    }

    /** A fetched release is offered once, over whatever page is open. */
    void Offer(Updates updates)
    {
        notice.Title = T("update.ready", ("version", updates.Ready!));
        notice.Message = T("update.ready.detail");
        notice.ActionButton = Button(
            T("update.restart"),
            updates.RestartNow,
            "update-restart",
            true
        );
        notice.IsOpen = true;
    }

    async Task CheckNow(Updates updates)
    {
        checkNote = T("update.checking");
        Draw();
        var found = await updates.Check();
        checkNote = found switch
        {
            Updates.Outcome.Ready => T("update.ready", ("version", updates.Ready!)),
            Updates.Outcome.Latest => T("update.latest"),
            Updates.Outcome.Offline => T("update.offline"),
            _ => T("update.failed"),
        };
        Draw();
    }

    void Key(VirtualKey k, VirtualKeyModifiers mods, Action call)
    {
        var acc = new KeyboardAccelerator { Key = k, Modifiers = mods };
        acc.Invoked += (_, e) =>
        {
            if (page is not ("play" or "review" or "series") || root.XamlRoot == null)
                return;
            var focus = FocusManager.GetFocusedElement(root.XamlRoot);
            if (
                focus is TextBox or NumberBox or Slider or ComboBox
                || root.XamlRoot.Content is null
            )
                return;
            if (mods != VirtualKeyModifiers.None && page == "series")
                return;
            if (
                mods == VirtualKeyModifiers.None
                && focus is Button b
                && !AutomationProperties.GetAutomationId(b).StartsWith("square-")
            )
                return;
            call();
            e.Handled = true;
        };
        root.KeyboardAccelerators.Add(acc);
    }

    void Arrow(VirtualKey k)
    {
        var v = notebook.View;
        var cells = page switch
        {
            "review" when v != null => (
                v.Draft?.Positions[^1].Legal ?? v.Original.Positions[v.At].Legal
            )
                .Select(m => m.Mv)
                .ToArray(),
            _ when table.CanPlay && table.Turn is Turn.Human h => h.Legal,
            _ => [],
        };
        if (cells.Length == 0)
            return;
        var order = k is VirtualKey.Up or VirtualKey.Down
            ? cells.OrderBy(n => n % 8).ThenBy(n => n / 8).ToArray()
            : cells;
        var step = k is VirtualKey.Left or VirtualKey.Up ? -1 : 1;
        var start = Array.IndexOf(order, (byte)cursor);
        cursor = order[
            (
                start < 0
                    ? (step > 0 ? 0 : order.Length - 1)
                    : (start + step + order.Length) % order.Length
            )
        ];
        FindBoardButton(board, "square-" + cursor)?.Focus(FocusState.Keyboard);
    }

    static Button? FindBoardButton(DependencyObject o, string id)
    {
        if (o is Button b && AutomationProperties.GetAutomationId(b) == id)
            return b;
        for (int i = 0; i < VisualTreeHelper.GetChildrenCount(o); i++)
        {
            var found = FindBoardButton(VisualTreeHelper.GetChild(o, i), id);
            if (found != null)
                return found;
        }
        return null;
    }

    void ApplyTheme()
    {
        colors.Use(Dark);
        body.Background = Ink("paper");
        header.Background = colors.Brush("title-wash");
        root.Background = Microsoft.UI.Composition.SystemBackdrops.MicaController.IsSupported()
            ? null
            : Ink("paper");
        var chrome = AppWindow.TitleBar;
        chrome.ButtonBackgroundColor = Microsoft.UI.Colors.Transparent;
        chrome.ButtonInactiveBackgroundColor = Microsoft.UI.Colors.Transparent;
        chrome.ButtonForegroundColor = Ink("ink").Color;
        chrome.ButtonInactiveForegroundColor = Ink("muted").Color;
        chrome.ButtonHoverBackgroundColor = Ink("surfaceRaised").Color;
        chrome.ButtonHoverForegroundColor = Ink("ink").Color;
        chrome.ButtonPressedBackgroundColor = Ink("surfaceSunken").Color;
        chrome.ButtonPressedForegroundColor = Ink("ink").Color;
        int darkCaption = Dark ? 1 : 0;
        DwmSetWindowAttribute(
            WinRT.Interop.WindowNative.GetWindowHandle(this),
            20,
            ref darkCaption,
            sizeof(int)
        );
    }

    [System.Runtime.InteropServices.LibraryImport("dwmapi.dll")]
    private static partial int DwmSetWindowAttribute(
        nint handle,
        int attribute,
        ref int value,
        int size
    );

    void SetTheme() =>
        root.RequestedTheme = pref.Theme switch
        {
            "light" => ElementTheme.Light,
            "dark" => ElementTheme.Dark,
            _ => ElementTheme.Default,
        };

    void Save(Preferences p)
    {
        pref = p;
        try
        {
            pref.Save();
        }
        catch (Exception)
        {
            ShowFailure("storage.failed");
        }
        SetTheme();
        if (practice.Suggest != pref.Suggest)
        {
            practice.Suggest = pref.Suggest;
            if (page == "play")
                practice.Live();
        }
        Draw();
    }

    void ShowFailure(string key)
    {
        notice.Title = T(key);
        notice.Message = "";
        notice.ActionButton = null;
        notice.IsOpen = true;
    }

    void Top()
    {
        viewport.ChangeView(null, 0, null, true);
        cursor = -1;
    }

    void NewGame()
    {
        Top();
        practice.New();
    }

    void Go(string next)
    {
        if (page == next)
            return;
        if (page == "play")
            practice.Suspend();
        if (page == "review")
            notebook.Stop();
        page = next;
        Top();
        if (next == "review")
            notebook.Enter(practice.Game);
        if (next == "play")
            practice.Live();
        Draw();
    }

    void ReviewCurrent() => ReviewCurrent(null);

    void ReviewCurrent(int? at)
    {
        practice.Suspend();
        page = "review";
        Top();
        notebook.Current(practice.Game);
        if (at is int i && notebook.View != null)
            notebook.Act(new StudyAction.Seek((uint)i));
        Draw();
    }

    void PracticeHere()
    {
        try
        {
            var next = notebook.Practice(practice.View);
            notebook.Stop();
            page = "play";
            Top();
            practice.Replace(next);
        }
        catch (WuhuiException)
        {
            ShowFailure("review.invalid");
        }
    }

    void ReviewGame(int i)
    {
        try
        {
            notebook.Contest(competition.Contest!, competition.SeriesFile!, (uint)i);
            page = "review";
            Top();
            Draw();
        }
        catch (Exception)
        {
            ShowFailure("review.file_failed");
        }
    }

    readonly Grid dragRegion = new();
    readonly StackPanel brandSlot = Stack(8, true),
        navSlot = Stack(4, true),
        settingsSlot = Stack(0, true);

    static SolidColorBrush ClearBrush() => new(Microsoft.UI.Colors.Transparent);

    void Header()
    {
        var style = (Narrow, page);
        if (headerStyle == style)
            return;
        headerStyle = style;
        if (header.ColumnDefinitions.Count == 0)
        {
            foreach (
                var col in new[]
                {
                    GridLength.Auto,
                    GridLength.Auto,
                    new GridLength(1, GridUnitType.Star),
                    GridLength.Auto,
                }
            )
                header.ColumnDefinitions.Add(new() { Width = col });
            var parts = new FrameworkElement[] { brandSlot, navSlot, dragRegion, settingsSlot };
            for (int n = 0; n < parts.Length; n++)
            {
                Grid.SetColumn(parts[n], n);
                header.Children.Add(parts[n]);
            }
            dragRegion.Background = ClearBrush();
            SetTitleBar(dragRegion);
        }
        header.Padding = new(
            N("space.l"),
            0,
            Math.Max(
                N("space.m"),
                AppWindow.TitleBar.RightInset / (root.XamlRoot?.RasterizationScale ?? 1)
            ),
            0
        );
        header.BorderBrush = Ink("line");
        header.BorderThickness = new(0, 0, 0, 1);
        brandSlot.Children.Clear();
        navSlot.Children.Clear();
        settingsSlot.Children.Clear();
        brandSlot.VerticalAlignment = VerticalAlignment.Center;
        brandSlot.Margin = new(0, 0, N(Narrow ? "space.xs" : "space.xl"), 0);
        var mark = new Microsoft.UI.Xaml.Shapes.Path
        {
            Data = Wordmark,
            Fill = Ink("ink"),
            Stretch = Stretch.Uniform,
            Width = 36,
            Height = 26,
        };
        AutomationProperties.SetName(mark, Design.Name);
        brandSlot.Children.Add(mark);
        if (!Narrow)
            brandSlot.Children.Add(Text(Design.Latin, "label", "muted"));
        foreach (var key in new[] { "play", "series", "review", "settings" })
        {
            var btn = Button(T("nav." + key), () => Go(key), "nav-" + key);
            Flat(btn);
            btn.Foreground = Ink(key == page ? "ink" : "muted");
            var caption = Text(T("nav." + key), "body", key == page ? "ink" : "muted");
            if (key == page)
                caption.FontWeight = Microsoft.UI.Text.FontWeights.SemiBold;
            btn.UseSystemFocusVisuals = false;
            btn.CornerRadius = new(0);
            btn.Content = caption;
            AutomationProperties.SetName(btn, T("nav." + key));
            btn.GotFocus += (_, _) =>
                caption.TextDecorations =
                    btn.FocusState == FocusState.Keyboard
                        ? Windows.UI.Text.TextDecorations.Underline
                        : Windows.UI.Text.TextDecorations.None;
            btn.LostFocus += (_, _) =>
                caption.TextDecorations = Windows.UI.Text.TextDecorations.None;
            (key == "settings" ? settingsSlot : navSlot).Children.Add(btn);
        }
    }

    void Flat(Button button)
    {
        button.Background = ClearBrush();
        button.BorderThickness = new(0);
        button.FocusVisualPrimaryThickness = new(0, 0, 0, 1);
        button.FocusVisualSecondaryThickness = new(0);
        button.FocusVisualPrimaryBrush = Ink("muted");
    }

    Microsoft.UI.Xaml.Shapes.Path Glyph(string glyph, Brush ink) =>
        new()
        {
            Data = (Geometry)
                Microsoft.UI.Xaml.Markup.XamlBindingHelper.ConvertValue(
                    typeof(Geometry),
                    At("glyph." + glyph).GetString()!
                ),
            Stroke = ink,
            StrokeThickness = 1.4,
            Stretch = Stretch.Uniform,
            Width = 15,
            Height = 15,
            VerticalAlignment = VerticalAlignment.Center,
        };

    Button Tool(
        string key,
        string glyph,
        Action action,
        string id,
        bool primary = false,
        bool selected = false
    )
    {
        var button = Button(T(key), action, id, primary);
        Flat(button);
        if (primary)
            button.Background = Ink("action");
        else if (selected)
            button.Background = Ink("ink");
        var ink = Ink(
            primary ? "onAction"
            : selected ? "paper"
            : "ink"
        );
        var row = Stack(N("space.xs"), true);
        var icon = Glyph(glyph, ink);
        row.Children.Add(icon);
        row.Children.Add(
            Text(
                T(key),
                "label",
                primary ? "onAction"
                    : selected ? "paper"
                    : "ink"
            )
        );
        button.Content = row;
        AutomationProperties.SetName(button, T(key));
        return button;
    }

    bool restorePlotFocus;
    bool paintingQueued;
    (bool narrow, string page)? headerStyle;

    void Draw()
    {
        if (paintingQueued || !loaded)
            return;
        paintingQueued = true;
        DispatcherQueue.TryEnqueue(() =>
        {
            paintingQueued = false;
            if (loaded)
                Paint();
        });
    }

    void Paint()
    {
        if (table.View == null || root.ActualWidth < 1)
            return;
        Header();
        if (page == "review")
        {
            viewport.Content = ReviewPage();
            return;
        }
        if (page == "settings")
        {
            viewport.Content = Settings();
            return;
        }
        if (page == "series" && table.Contest == null)
        {
            var setup = Stack(N("space.l"));
            setup.Width = Math.Max(220, Math.Min(540, root.ActualWidth - 2 * N("space.xl")));
            setup.Margin = new(N("space.xl"));
            setup.HorizontalAlignment = HorizontalAlignment.Center;
            SeriesPanel(setup);
            viewport.Content = setup;
            return;
        }
        var wide = !Narrow;
        double space = N(wide && root.ActualHeight >= 740 ? "space.xl" : "space.m");
        double w = wide
            ? Math.Min(
                N("size.boardMax"),
                Math.Min(
                    Math.Max(316, root.ActualHeight - 258),
                    (root.ActualWidth - space * 4) * .59
                )
            )
            : Math.Max(
                220,
                Math.Min(root.ActualWidth - space * 2 - 16, Math.Max(340, root.ActualHeight - 240))
            );
        double iw = wide
            ? Math.Max(240, Math.Min(N("size.inspector"), root.ActualWidth - w - space * 4))
            : w;
        var pane = Stack(wide ? N("space.xxl") : space, wide);
        pane.HorizontalAlignment = HorizontalAlignment.Center;
        pane.VerticalAlignment = VerticalAlignment.Top;
        pane.Margin = new(space);
        var stage = Stack(N("space.s"));
        stage.Width = w;
        pane.Children.Add(stage);
        var inspect = Stack(N("space.l"));
        inspect.Width = iw;
        if (wide)
        {
            var side = Scroll(inspect);
            side.MaxHeight = Math.Max(350, root.ActualHeight - N("size.header") - 2 * space);
            pane.Children.Add(side);
        }
        else
            pane.Children.Add(inspect);
        var v = table.View;
        if (pref.Sound && v.Plies.Length > sounded)
        {
            ElementSoundPlayer.State = ElementSoundPlayerState.On;
            ElementSoundPlayer.Play(ElementSoundKind.Invoke);
        }
        sounded = v.Plies.Length;
        int i = v.Plies.Length;
        var p = v.Positions[i];
        stage.Children.Add(Seats(v, p, w));
        // A board instance belongs to a single host between renders.
        board = new Board(colors) { Previous = board.Previous };
        var area = new Grid { Width = w, Height = w };
        area.Children.Add(board);
        stage.Children.Add(area);
        var hint = table.Hint;
        board.Draw(v.Positions, i, pref, table.CanPlay ? table.Play : null, hint, table.Heat);
        var line = new LineView(v.Positions, v.Plies, v.Result);
        var value = ReadScore(line, i, hint);
        if (value is { } verdict)
        {
            var bar = new Grid
            {
                Height = N("board.valueBar.height"),
                Background = Ink("surfaceSunken"),
                Margin = new(N("space.l"), 0, 0, 0),
            };
            var fill = new Border
            {
                Width = Math.Max(
                    1,
                    (w - N("space.l")) * (.5 + .5 * Math.Tanh((value?.score ?? 0) / 2000.0))
                ),
                HorizontalAlignment = HorizontalAlignment.Left,
                Background = Ink("ink"),
            };
            bar.Children.Add(fill);
            stage.Children.Add(bar);
            var lead = Text(Lead(verdict), "label");
            lead.Margin = new(N("space.l"), N("space.xs"), 0, 0);
            stage.Children.Add(lead);
        }
        if (page == "play")
        {
            var tools = Stack(N("space.xs"), true);
            tools.HorizontalAlignment = HorizontalAlignment.Center;
            var undo = Tool("action.undo", "undo", table.Undo, "undo");
            undo.IsEnabled = v.UndoAt != null;
            tools.Children.Add(undo);
            var study = Tool("nav.review", "branch", ReviewCurrent, "review");
            study.IsEnabled = i > 0;
            tools.Children.Add(study);
            var advice = Tool("action.hint", "hint", table.HintMode, "hint", false, table.Heat);
            advice.IsEnabled = table.CanPlay;
            tools.Children.Add(advice);
            tools.Children.Add(Tool("action.new", "new", NewGame, "new", true));
            stage.Children.Add(tools);
            if (
                (v.Black is not Seat.Human && v.White is not Seat.Human && v.Result == null)
                || table.Paused
            )
                stage.Children.Add(
                    Button(T(table.Paused ? "action.resume" : "action.pause"), table.Pause, "pause")
                );
        }
        if (table.StorageError != null)
            inspect.Children.Add(Text(table.StorageError, "label", "regret"));
        if (table.Notice != null && v.Result == null)
        {
            var notice = Card(table.Notice);
            notice.VerticalAlignment = VerticalAlignment.Top;
            area.Children.Add(notice);
        }
        if (page == "play" && v.Result != null)
        {
            var over = Stack(N("space.m"));
            over.Children.Add(Text(Table.Result(v), "title"));
            over.Children.Add(Button(T("play.over.review"), ReviewCurrent, "over-review", true));
            over.Children.Add(Button(T("play.over.again"), NewGame, "again"));
            inspect.Children.Add(over);
        }
        if (page == "series")
            SeriesPanel(inspect);
        if (page == "play")
        {
            if (hint?.Reply.Best is { } best && (pref.Suggest || table.Heat))
            {
                inspect.Children.Add(Text(T("play.suggestion"), "heading"));
                var rec = Stack(N("space.m"), true);
                rec.Children.Add(Stone(p.Turn, 34));
                var summary = Stack(0);
                summary.Children.Add(Text(Table.Square(best), "title"));
                if (p.Legal.FirstOrDefault(x => x.Mv == best) is { } placement)
                    summary.Children.Add(
                        Text(T("play.flips", ("n", placement.Flips)), "label", "muted")
                    );
                rec.Children.Add(summary);
                inspect.Children.Add(rec);
                if (table.Heat && hint.HigherEstimate is { } other)
                    inspect.Children.Add(
                        Text(
                            T(
                                other.Fewer > 0 ? "play.shallower" : "play.higher",
                                ("move", Table.Square(other.Mv)),
                                ("n", other.Fewer)
                            ),
                            "label",
                            "muted"
                        )
                    );
            }
            else if (i == 0 && v.Result == null && table.CanPlay)
            {
                inspect.Children.Add(
                    Text(T("play.opening", ("side", Table.SideName(p.Turn))), "title")
                );
                inspect.Children.Add(Text(T("play.opening_rule"), "body", "muted"));
                var change = Button(T("play.switch"), null, "change-opponent");
                var side = p.Turn == Side.Black ? Side.White : Side.Black;
                change.Click += (_, _) =>
                    Choose(
                        change,
                        side == Side.Black ? v.Black : v.White,
                        x => ChooseSeat(side, x),
                        side == Side.White && v.Black is Seat.Human
                    );
                inspect.Children.Add(change);
            }
            if (pref.Details && hint != null)
                inspect.Children.Add(
                    Text(
                        T(
                            "play.details",
                            ("depth", hint.Depth),
                            ("seconds", (hint.ElapsedMs / 1000).ToString("0.00"))
                        ),
                        "caption",
                        "muted"
                    )
                );
        }
        if (page == "play" && i > 0)
        {
            if (v.Plies.Any(x => x.Value != null) || v.Result?.BlackDiscs != null)
                Chart(inspect, line, i, iw, n => ReviewCurrent(n));
            Moves(inspect, v, i);
        }
        viewport.Content = pane;
    }

    static ScrollViewer Scroll(UIElement e) =>
        new()
        {
            Content = e,
            HorizontalScrollMode = ScrollMode.Disabled,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
        };

    Border Card(object content) =>
        new()
        {
            Child = content is UIElement u ? u : Text(content.ToString()!, "heading"),
            CornerRadius = new(N("radius.card")),
            Padding = new(N("space.l")),
            Margin = new(N("space.l")),
            Background = Ink("surfaceRaised"),
            HorizontalAlignment = HorizontalAlignment.Center,
            VerticalAlignment = VerticalAlignment.Center,
            BorderBrush = Ink("line"),
            BorderThickness = new(1),
        };

    Microsoft.UI.Xaml.Shapes.Ellipse Stone(Side side, double size = 12) =>
        new()
        {
            Width = size,
            Height = size,
            VerticalAlignment = VerticalAlignment.Center,
            Fill = Board.Material(side == Side.Black ? "black" : "white"),
            Stroke = Ink("faint"),
            StrokeThickness = .55,
        };

    void ChooseSeat(Side side, Seat seat)
    {
        practice.SeatAt(side, seat);
        Save(
            pref with
            {
                Black = Table.LocalName(practice.View.Black),
                White = Table.LocalName(practice.View.White),
            }
        );
    }

    Grid Seats(GameView v, PositionView p, double width)
    {
        bool compact = width < 465;
        var row = new Grid();
        foreach (
            var column in new[]
            {
                new GridLength(1, GridUnitType.Star),
                GridLength.Auto,
                new GridLength(1, GridUnitType.Star),
            }
        )
            row.ColumnDefinitions.Add(new() { Width = column });
        var series = table.Contest?.View();
        var firstBlack =
            series == null
            || series.Games[(int)(series.Current ?? (uint)(series.Games.Length - 1))].ABlack;
        foreach (var side in new[] { Side.Black, Side.White })
        {
            bool black = side == Side.Black,
                active = p.Turn == side && v.Result == null;
            var seat = black ? v.Black : v.White;
            bool second = black != firstBlack && (firstBlack ? v.Black : v.White) is Seat.Human;
            var name = Table.Name(seat, second);
            var labels = Stack(1);
            labels.VerticalAlignment = VerticalAlignment.Center;
            var btn = Button(
                name + (page == "play" ? " ⌄" : ""),
                null,
                black ? "black-seat" : "white-seat"
            );
            Flat(btn);
            btn.Padding = new(0);
            btn.MinHeight = 0;
            btn.FontSize = N(compact ? "type.label.size" : "type.body.size");
            btn.FontWeight = Microsoft.UI.Text.FontWeights.SemiBold;
            btn.HorizontalAlignment = black ? HorizontalAlignment.Left : HorizontalAlignment.Right;
            if (page == "play")
            {
                btn.Click += (_, _) => Choose(btn, seat, x => ChooseSeat(side, x), second);
                labels.Children.Add(btn);
            }
            else
            {
                var title = Text(name, "label");
                title.HorizontalAlignment = btn.HorizontalAlignment;
                labels.Children.Add(title);
            }
            var status = Text(
                active
                    ? (
                        seat is Seat.Human && !second
                            ? T("play.turn.yours")
                            : T("play.turn.side", ("side", Table.SideName(side)))
                    )
                    : T(black ? "seat.plays_black" : "seat.plays_white"),
                "caption",
                active ? "action" : "muted"
            );
            status.HorizontalAlignment = btn.HorizontalAlignment;
            labels.Children.Add(status);
            var count = Text(
                (black ? p.BlackCount : p.WhiteCount).ToString(),
                compact ? "title" : "display",
                active ? "ink" : "muted"
            );
            double d = compact ? 20 : 32;
            var disc = new Border
            {
                Width = d + 6,
                Height = d + 6,
                CornerRadius = new(d),
                BorderThickness = new(active ? 1.7 : 0),
                BorderBrush = Ink("action"),
                Child = Stone(side, d),
                VerticalAlignment = VerticalAlignment.Center,
            };
            var stripe = Stack(N(compact ? "space.xs" : "space.s"), true);
            stripe.VerticalAlignment = VerticalAlignment.Center;
            stripe.HorizontalAlignment = black
                ? HorizontalAlignment.Left
                : HorizontalAlignment.Right;
            if (black)
            {
                stripe.Children.Add(disc);
                stripe.Children.Add(labels);
                stripe.Children.Add(count);
            }
            else
            {
                stripe.Children.Add(count);
                stripe.Children.Add(labels);
                stripe.Children.Add(disc);
            }
            Grid.SetColumn(stripe, black ? 0 : 2);
            row.Children.Add(stripe);
        }
        if (width < 380)
            return row;
        var ply = Text(
            T("play.move_number", ("n", v.Plies.Length + (v.Result == null ? 1 : 0))),
            "label",
            "ink"
        );
        Grid.SetColumn(ply, 1);
        row.Children.Add(ply);
        return row;
    }

    static (int score, bool exact)? ReadScore(LineView v, int i, Analysis? advice)
    {
        if (advice?.Reply.Value is int h)
            return (h * (v.Positions[i].Turn == Side.Black ? 1 : -1), advice.Reply.Exact);
        if (i == v.Plies.Length && v.Result?.BlackDiscs is int final)
            return (final * 100, true);
        if (i < v.Plies.Length && v.Plies[i].Value is int value)
            return (value * (v.Positions[i].Turn == Side.Black ? 1 : -1), v.Plies[i].Exact);
        return null;
    }

    static string Lead((int score, bool exact) v)
    {
        var s = v.score;
        return T(
            v.exact
                ? (
                    s == 0 ? "play.sure.draw"
                    : s > 0 ? "play.sure.black_wins"
                    : "play.sure.white_wins"
                )
                : (
                    s == 0 ? "play.lead.even"
                    : s > 0 ? "play.lead.black"
                    : "play.lead.white"
                ),
            ("discs", Math.Abs(Discs(s)))
        );
    }

    void Chart(
        StackPanel host,
        LineView line,
        int index,
        double width,
        Action<int> seek,
        AuditView[]? audit = null
    )
    {
        string title = T(audit == null ? "play.chart" : "review.chart_title");
        host.Children.Add(Text(title, "heading"));
        var c = new Canvas
        {
            Width = width,
            Height = 168,
            Background = ClearBrush(),
        };
        Identify(c, "chart");
        double span = Math.Max(1, line.Plies.Length);
        var values = new int?[line.Positions.Length];
        if (audit == null)
        {
            for (int i = 0; i < values.Length; i++)
                values[i] = ReadScore(line, i, null)?.score;
        }
        else
        {
            foreach (var row in audit)
                values[row.Ply] = row.BestValue * (row.Side == Side.Black ? 1 : -1);
            if (line.Result?.BlackDiscs is int final)
                values[^1] = final * 100;
        }
        double max = Math.Max(400, values.Max(p => Math.Abs(p ?? 0)));
        double X(int n) => 8 + (width - 16) * n / span;
        void Line(double x, double y, double xx, double yy, string col, double weight) =>
            c.Children.Add(
                new Line
                {
                    X1 = x,
                    Y1 = y,
                    X2 = xx,
                    Y2 = yy,
                    Stroke = Ink(col),
                    StrokeThickness = weight,
                    IsHitTestVisible = false,
                }
            );
        Line(0, 84, width, 84, "line", .7);
        Line(X(index), 16, X(index), 150, "faint", 1);
        for (int n = 0; n < values.Length; n++)
        {
            if (values[n] is not int score)
                continue;
            double y = 84 - score / max * 55;
            if (n > 0 && values[n - 1] is int prior)
            {
                var area = new Polygon
                {
                    Fill = colors.Brush("plot-wash"),
                    IsHitTestVisible = false,
                };
                var prev = 84 - prior / max * 55;
                foreach (
                    var p in new[]
                    {
                        new Point(X(n - 1), 84),
                        new Point(X(n - 1), prev),
                        new Point(X(n), y),
                        new Point(X(n), 84),
                    }
                )
                    area.Points.Add(p);
                c.Children.Add(area);
                Line(X(n - 1), prev, X(n), y, "ink", 1.15);
            }
            var d = index == n ? 6 : 3;
            var mark = new Ellipse
            {
                Width = d,
                Height = d,
                Fill = Ink(index == n ? "action" : "ink"),
                IsHitTestVisible = false,
            };
            Canvas.SetLeft(mark, X(n) - d * .5);
            Canvas.SetTop(mark, y - d * .5);
            c.Children.Add(mark);
        }
        foreach (var (key, y) in new[] { ("black", 0d), ("white", 146d) })
        {
            var l = Text(T("play.chart." + key), "caption", "muted");
            Canvas.SetTop(l, y);
            l.IsHitTestVisible = false;
            c.Children.Add(l);
        }
        var scrub = new Slider
        {
            Width = width - 16,
            Height = c.Height,
            Minimum = 0,
            Maximum = span,
            StepFrequency = 1,
            Value = index,
            Opacity = .001,
            IsEnabled = line.Plies.Length > 0,
        };
        Canvas.SetLeft(scrub, 8);
        AutomationProperties.SetName(scrub, title);
        Identify(scrub, "chart-position");
        c.Children.Add(scrub);
        bool dragging = false;
        scrub.AddHandler(
            UIElement.PointerPressedEvent,
            new PointerEventHandler((_, _) => dragging = true),
            true
        );
        scrub.ValueChanged += (_, e) =>
        {
            if (!dragging && (int)Math.Round(e.NewValue) != index)
            {
                restorePlotFocus = scrub.FocusState == FocusState.Keyboard;
                seek((int)Math.Round(e.NewValue));
            }
        };
        c.AddHandler(
            UIElement.PointerReleasedEvent,
            new PointerEventHandler(
                (_, e) =>
                {
                    dragging = false;
                    if (line.Plies.Length > 0)
                        seek(
                            (int)
                                Math.Round(
                                    Math.Clamp(
                                        (e.GetCurrentPoint(c).Position.X - 8) / (width - 16),
                                        0,
                                        1
                                    ) * span
                                )
                        );
                }
            ),
            true
        );
        if (restorePlotFocus)
        {
            restorePlotFocus = false;
            scrub.Loaded += (_, _) => scrub.Focus(FocusState.Keyboard);
        }
        host.Children.Add(c);
    }

    void Moves(StackPanel host, GameView v, int index)
    {
        var head = new Grid();
        head.Children.Add(Text(T("play.moves"), "heading"));
        var total = Text(v.Plies.Length.ToString(), "caption", "muted");
        total.HorizontalAlignment = HorizontalAlignment.Right;
        head.Children.Add(total);
        host.Children.Add(head);
        var grid = new Grid { ColumnSpacing = 3, RowSpacing = 2 };
        const int cols = 4;
        for (int j = 0; j < cols; j++)
            grid.ColumnDefinitions.Add(new() { Width = new(1, GridUnitType.Star) });
        for (int j = 0; j < v.Plies.Length; j++)
        {
            if (j % cols == 0)
                grid.RowDefinitions.Add(new() { Height = GridLength.Auto });
            int n = j + 1;
            bool current = n == index;
            string name = Table.Square(v.Plies[j].Mv);
            var b = Button(name, () => ReviewCurrent(n - 1), "move-" + n);
            Flat(b);
            b.Padding = new(4, 1, 4, 1);
            b.MinHeight = 28;
            b.CornerRadius = new(N("radius.tile"));
            b.HorizontalAlignment = HorizontalAlignment.Stretch;
            if (current)
            {
                b.Background = new SolidColorBrush(ColorOf("board.disc.black.mid"));
                b.BorderBrush = Ink("faint");
                b.BorderThickness = new(1);
            }
            var row = Stack(N("space.xs"), true);
            var ord = Text(n.ToString(), "caption", "muted");
            var coord = Text(name, "label");
            if (current)
            {
                ord.Foreground = new SolidColorBrush(ColorOf("color.dark.muted"));
                coord.Foreground = new SolidColorBrush(ColorOf("color.dark.ink"));
            }
            row.Children.Add(ord);
            row.Children.Add(Stone(v.Positions[j].Turn, 8));
            row.Children.Add(coord);
            b.Content = row;
            AutomationProperties.SetName(b, T("review.position", ("n", n), ("move", name)));
            Grid.SetRow(b, j / cols);
            Grid.SetColumn(b, j % cols);
            grid.Children.Add(b);
        }
        var scroll = Scroll(grid);
        scroll.MaxHeight = 180;
        if (index > 0)
        {
            int row = (index - 1) / cols;
            scroll.Loaded += (_, _) =>
                scroll.ChangeView(
                    null,
                    Math.Clamp((row + 1) * 30 - scroll.ViewportHeight, 0, scroll.ScrollableHeight),
                    null,
                    true
                );
        }
        host.Children.Add(scroll);
    }
}
