using Linen.UI;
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
    Action? resizeSetup;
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

    static SolidColorBrush Ink(string role) => Linen.UI.Paint.Brush(role);

    static void Identify(DependencyObject e, string name) =>
        AutomationProperties.SetAutomationId(e, name);

    static StackPanel Stack(double gap = 0, bool row = false) =>
        row ? Kit.Line(gap) : Kit.Column(gap);

    static TextBlock Text(string label, string style = "body", string color = "ink")
    {
        var role = style switch
        {
            "title" or "display" => Role.Title,
            "heading" => Role.Heading,
            "label" => Role.Label,
            "caption" => Role.Caption,
            _ => Role.Body,
        };
        var text = Kit.Text(label, role, color, wrap: true);
        text.VerticalAlignment = VerticalAlignment.Center;
        if (style == "display")
        {
            text.FontSize = N("type.display.size");
            text.LineHeight = N("type.display.line");
        }
        return text;
    }

    static Tap Button(string label, Action click, string id = "", bool primary = false)
    {
        var button = Kit.Action(label, click, primary);
        button.HorizontalAlignment = HorizontalAlignment.Left;
        if (id.Length > 0)
            Identify(button, id);
        return button;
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
            if (!loaded)
                return;
            if (resizeSetup != null)
            {
                Header();
                resizeSetup();
            }
            else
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
        // Fast seats can play again before the live controls even finish layout.
        // Coalesce only painting. The first board, human turns and final result never wait.
        var frame = DispatcherQueue.CreateTimer();
        frame.Interval = TimeSpan.FromMilliseconds(N("motion.standard"));
        bool dirty = false;
        frame.Tick += (_, _) =>
        {
            if (dirty && page == "series")
                Draw();
            else
                frame.Stop();
            dirty = false;
        };
        competition.Changed += () =>
        {
            if (page != "series")
                return;
            if (
                competition.CanPlay
                || competition.Contest == null
                || competition.Turn is Turn.Over && competition.Contest.View().Current == null
            )
            {
                frame.Stop();
                dirty = false;
            }
            else if (frame.IsRunning)
            {
                dirty = true;
                return;
            }
            else
                frame.Start();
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
            frame.Stop();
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
                || mods == VirtualKeyModifiers.None && focus is SelectionButton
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

    void Save(Preferences p, bool redraw = true)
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
        if (redraw)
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
        inspector = null;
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
    readonly StackPanel brandSlot = Stack(8, true);
    SelectionGroup? tabs;

    static SolidColorBrush ClearBrush() => Linen.UI.Paint.Clear;

    void Header()
    {
        if (tabs != null && headerNarrow == Narrow)
        {
            tabs.SelectedKey = "nav-" + page;
            return;
        }
        headerNarrow = Narrow;
        if (header.ColumnDefinitions.Count == 0)
        {
            header.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
            header.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
            header.ColumnDefinitions.Add(new());
            header.Children.Add(brandSlot);
            Grid.SetColumn(dragRegion, 2);
            header.Children.Add(dragRegion);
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
        brandSlot.VerticalAlignment = VerticalAlignment.Center;
        brandSlot.Margin = new(0, 0, N(Narrow ? "space.l" : "space.xxl"), 0);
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
        if (tabs != null)
            header.Children.Remove(tabs);
        tabs = Kit.Tabs(
            new[] { "play", "series", "review", "settings" }
                .Select(k => ("nav-" + k, T("nav." + k)))
                .ToArray(),
            "nav-" + page,
            key => Go(key[4..]),
            Narrow ? 12 : 28,
            label: Design.Name
        );
        tabs.VerticalAlignment = VerticalAlignment.Center;
        tabs.BorderThickness = new(0);
        Grid.SetColumn(tabs, 1);
        header.Children.Add(tabs);
    }

    static Tap Tool(string key, string glyph, Action action, string id, bool iconOnly = false)
    {
        var button = Kit.Button(T(key), action, At("glyph." + glyph).GetString(), 24, iconOnly);
        Identify(button, id);
        button.MinHeight = N("size.control");
        return button;
    }

    bool restorePlotFocus;
    bool paintingQueued;
    bool headerNarrow;
    ScrollViewer? inspector;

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
        var focused = FocusManager.GetFocusedElement(root.XamlRoot)
            is Button { FocusState: FocusState.Keyboard } b
            ? AutomationProperties.GetAutomationId(b)
            : null;
        resizeSetup = null;
        var next = page switch
        {
            "review" => ReviewPage(),
            "settings" => Settings(),
            "series" when competition.Contest == null => SeriesSetup(),
            _ => GamePage(),
        };
        if (!ReferenceEquals(viewport.Content, next))
            viewport.Content = next;
        if (!string.IsNullOrEmpty(focused))
            DispatcherQueue.TryEnqueue(() =>
            {
                if (ReferenceEquals(viewport.Content, next))
                    FindBoardButton(next, focused)?.Focus(FocusState.Keyboard);
            });
    }

    ScrollViewer Inspector(StackPanel content, double height)
    {
        var offset = inspector?.VerticalOffset ?? 0;
        var side = Scroll(content);
        side.MaxHeight = Math.Max(300, height);
        if (offset > 0)
            side.Loaded += (_, _) => side.ChangeView(null, offset, null, true);
        inspector = side;
        return side;
    }

    FrameworkElement GamePage()
    {
        var wide = !Narrow;
        double space = N(wide && root.ActualHeight >= 740 ? "space.xl" : "space.m");
        var gap = wide ? N("space.xxl") : space;
        var available = root.ActualWidth - space * 2 - gap;
        double w = wide
            ? Math.Min(
                N("size.boardMax"),
                Math.Min(Math.Max(316, root.ActualHeight - 258), available * .59)
            )
            : Math.Max(
                220,
                Math.Min(root.ActualWidth - space * 2 - 16, Math.Max(312, root.ActualHeight - 240))
            );
        double iw = wide
            ? Math.Max(240, Math.Min(N("size.inspector"), available - w))
            : w;
        var pane = Stack(gap, wide);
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
            var side = Inspector(inspect, root.ActualHeight - N("size.header") - 2 * space);
            side.VerticalAlignment = VerticalAlignment.Center;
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
        var series = table.Contest?.View();
        stage.Children.Add(Seats(v, p, w, series));
        // A board instance belongs to a single host between renders.
        board = new Board(colors) { Previous = board.Previous };
        board.Width = board.Height = w;
        stage.Children.Add(board);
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
            var tools = new WrapRow { Gap = N("space.s") };
            tools.HorizontalAlignment = HorizontalAlignment.Center;
            var undo = Tool("action.undo", "undo", table.Undo, "undo");
            undo.IsEnabled = v.UndoAt != null;
            tools.Children.Add(undo);
            if (v.Result == null)
            {
                var study = Tool("nav.review", "branch", ReviewCurrent, "review");
                study.IsEnabled = i > 0;
                tools.Children.Add(study);
                var advice = Kit.Pick(
                    T("action.hint"),
                    table.Heat,
                    table.HintMode,
                    N("size.control")
                );
                Identify(advice, "hint");
                advice.IsEnabled = table.CanPlay;
                tools.Children.Add(advice);
                tools.Children.Add(Tool("action.new", "new", NewGame, "new"));
            }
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
            inspect.Children.Add(Text(table.Notice, "heading"));
        if (page == "play" && v.Result != null)
        {
            var over = Stack(N("space.m"));
            over.Children.Add(Text(Table.Result(v), "title"));
            over.Children.Add(Button(T("play.over.review"), ReviewCurrent, "over-review", true));
            over.Children.Add(Button(T("play.over.again"), NewGame, "again"));
            inspect.Children.Add(over);
        }
        if (series != null)
            SeriesPanel(inspect, stage, series);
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
                var side = p.Turn == Side.Black ? Side.White : Side.Black;
                var opponent = side == Side.Black ? v.Black : v.White;
                var second = side == Side.White && v.Black is Seat.Human;
                ListEntry? change = null;
                change = Kit.ListRow(
                    Table.Name(opponent, second),
                    SeatNote(opponent),
                    Stone(side, 24),
                    value: Kit.Text(T("play.switch"), Role.Label, "brand"),
                    open: () => Choose(change!.Command!, opponent, x => ChooseSeat(side, x), second)
                );
                Identify(change.Command!, "change-opponent");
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
            if (v.Plies.Count(x => x.Value != null) > 1 || v.Result?.BlackDiscs != null)
                Chart(inspect, line, i, iw, n => ReviewCurrent(n));
            Moves(inspect, v, i);
        }
        return pane;
    }

    static ScrollViewer Scroll(UIElement e) =>
        new()
        {
            Content = e,
            HorizontalScrollMode = ScrollMode.Disabled,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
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

    Grid Seats(GameView v, PositionView p, double width, SeriesView? series)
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
            var alignment = black ? HorizontalAlignment.Left : HorizontalAlignment.Right;
            var title = Text(name, compact ? "label" : "body");
            title.FontWeight = Microsoft.UI.Text.FontWeights.SemiBold;
            if (page == "play")
            {
                var pad = N(compact ? "space.xs" : "space.s");
                var seatButton = new Tap(Ink("surface"), Ink("brandContainer"))
                {
                    Content = title,
                    Padding = new(pad, 3, pad, 3),
                    MinWidth = N("size.control"),
                    MinHeight = compact ? 28 : 32,
                    CornerRadius = new(N("radius.control")),
                    HorizontalAlignment = alignment,
                    HorizontalContentAlignment = HorizontalAlignment.Center,
                };
                Identify(seatButton, black ? "black-seat" : "white-seat");
                AutomationProperties.SetName(
                    seatButton,
                    $"{Table.SideName(side)} · {name} · {T("seat.title")}"
                );
                ToolTipService.SetToolTip(seatButton, T("seat.title"));
                seatButton.Click += (_, _) =>
                    Choose(seatButton, seat, x => ChooseSeat(side, x), second);
                labels.Children.Add(seatButton);
            }
            else
            {
                title.HorizontalAlignment = alignment;
                labels.Children.Add(title);
            }
            var color = T(black ? "seat.plays_black" : "seat.plays_white");
            var turn = seat switch
            {
                _ when !active => color,
                Seat.Human when series == null && v.Plies.Length == 0 && table.Hint == null =>
                    color,
                Seat.Human when second => T("play.turn.side", ("side", Table.SideName(side))),
                Seat.Human => T("play.turn.yours"),
                _ => T(table.Paused ? "action.pause" : "seat.thinking"),
            };
            var status = Text(turn, "caption", active ? "brand" : "muted");
            status.HorizontalAlignment = alignment;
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
                BorderBrush = Ink("brand"),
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
                Fill = Ink(index == n ? "brand" : "ink"),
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
            var b = new Tap(
                current ? colors.Brush("board.disc.black.mid") : ClearBrush(),
                current ? null : Ink("surfaceSunken")
            );
            Identify(b, "move-" + n);
            b.Click += (_, _) => ReviewCurrent(n - 1);
            b.Padding = new(4, 1, 4, 1);
            b.MinHeight = 28;
            b.CornerRadius = new(N("radius.tile"));
            b.HorizontalAlignment = HorizontalAlignment.Stretch;
            if (current)
            {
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
