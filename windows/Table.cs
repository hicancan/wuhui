using System.Net.WebSockets;
using System.Text;
using Wuhui.Kernel;
using static Wuhui.Design;

namespace Wuhui;

// A practice board and a series each own a match. Only the issued turn may submit a reply.
internal sealed class Table : IDisposable
{
    public Match Game { get; private set; }
    public Series? Contest { get; private set; }
    public string? SeriesFile { get; private set; }
    public GameView View { get; private set; }
    public Turn Turn { get; private set; }
    public Analysis? Hint { get; private set; }
    public bool Heat { get; private set; }
    public bool Suggest { get; set; }
    public bool Paused { get; private set; }
    public long? Deadline { get; private set; }
    public string? Notice { get; private set; }
    public event Action? Changed;
    readonly bool competitive;
    readonly Engine engine = new(16, 1);
    CancellationTokenSource generation = new();
    int passStamp;
    bool needsReset;
    public bool CanPlay => !Paused && !needsReset && Turn is Turn.Human;
    public string? StorageError { get; private set; }

    public Table(bool competition = false)
    {
        competitive = competition;
        var prefs = Preferences.Load();
        var black = Local(prefs.Black, Side.Black);
        var white = Local(prefs.White, Side.White);
        try
        {
            Game = competitive
                ? new(new Start.Initial(), black, white, null)
                : Library.Restore(black, white);
        }
        catch (Exception)
        {
            Game = new(new Start.Initial(), black, white, null);
            StorageError = T("storage.failed");
        }
        Turn = Game.Turn();
        View = Game.View();
    }

    static Seat Local(string? name, Side side) =>
        name == null ? WuhuiAppMethods.PracticeSeat(side)
        : Enum.TryParse<Level>(name, out var level) && Enum.IsDefined(level) ? new Seat.Wuhui(level)
        : new Seat.Human();

    public static string LocalName(Seat seat) =>
        seat is Seat.Wuhui local ? local.Level.ToString() : "human";

    void Refresh() => Changed?.Invoke();

    void Save(Action action)
    {
        try
        {
            action();
        }
        catch (Exception)
        {
            StorageError = T("storage.failed");
        }
    }

    void Cancel()
    {
        var old = generation;
        generation = new();
        old.Cancel();
        old.Dispose();
        engine.Stop();
        Game.Cancel();
        Hint = null;
        ++passStamp;
        Notice = null;
    }

    public void New() => Replace(new(new Start.Initial(), View.Black, View.White, null));

    public void Replace(Match next)
    {
        Cancel();
        if (!competitive)
            Save(() => Library.Archive(Game));
        Game.Dispose();
        Game = next;
        View = Game.View();
        Paused = Heat = false;
        if (!competitive)
            Save(() => Library.Save(Game));
        Run(clear: true);
    }

    public void StartSeries(SeriesPlan plan)
    {
        if (!competitive || Contest?.View().Current != null)
            return;
        var next = new Series(plan);
        Contest?.Dispose();
        Contest = next;
        SeriesFile = Library.Book();
        Replace(next.Game());
    }

    public void ResetSeries()
    {
        if (Contest?.View().Current != null)
            return;
        Contest?.Dispose();
        Contest = null;
        SeriesFile = null;
        Refresh();
    }

    public void SeatAt(Side side, Seat seat)
    {
        if (competitive)
            return;
        Cancel();
        Game.SetSeat(side, seat);
        View = Game.View();
        Paused = false;
        Run(clear: true);
    }

    public void Undo()
    {
        if (competitive || View.UndoAt == null)
            return;
        Cancel();
        Game.Undo();
        Paused = false;
        Run(clear: true);
    }

    public void Live()
    {
        Cancel();
        Run();
    }

    public void Pause()
    {
        if (competitive)
            return;
        Cancel();
        Paused = !Paused;
        Run();
    }

    public void HintMode()
    {
        if (competitive || !CanPlay)
            return;
        Cancel();
        Heat = !Heat;
        Run();
    }

    public void Play(byte square)
    {
        if (!CanPlay || Turn is not Turn.Human h || !h.Legal.Contains(square))
            return;
        Game.Play(h.Ticket, new Reply(square, null, null, false));
        Cancel();
        Run();
    }

    public void Suspend()
    {
        if (!competitive)
            Cancel();
    }

    public void Run(bool clear = false)
    {
        needsReset |= clear;
        _ = Drive(generation.Token);
    }

    async Task Drive(CancellationToken token)
    {
        try
        {
            while (!token.IsCancellationRequested)
            {
                // Turn starts the referee's clock. Both seats must be ready first.
                if (needsReset)
                {
                    Deadline = null;
                    var black = competitive && View.Black is Seat.Wuhui;
                    var white = competitive && View.White is Seat.Wuhui;
                    await Task.Run(() => engine.Reset(black, white), token);
                    token.ThrowIfCancellationRequested();
                    needsReset = false;
                }
                int previous = View.Plies.Length;
                var wasOver = View.Result != null;
                Turn = Game.Turn();
                View = Game.View();
                Deadline = View.Clocks?.LimitMs is ulong remaining
                    ? Environment.TickCount64 + (long)remaining
                    : null;
                Hint = null;
                if (
                    !competitive
                    && (previous != View.Plies.Length || !wasOver && View.Result != null)
                )
                    Save(() => Library.Save(Game));
                var pass = Array.FindLastIndex(View.Plies, p => p.Mv == 64);
                if (pass >= previous)
                {
                    var side = View.Positions[pass].Turn;
                    Notice = T(
                        "play.pass",
                        ("side", SideName(side)),
                        ("other", SideName(side == Side.Black ? Side.White : Side.Black))
                    );
                    _ = ExpirePass(++passStamp);
                }
                Refresh();
                if (Paused)
                    return;
                if (Turn is Turn.Over)
                {
                    if (Contest?.View().Current == null)
                        return;
                    var next = Contest.NextGame();
                    Save(() => Library.Write(SeriesFile!, Contest.Export()));
                    if (next == null)
                    {
                        Refresh();
                        return;
                    }
                    Game.Dispose();
                    Game = next;
                    View = Game.View();
                    needsReset = true;
                    continue;
                }
                if (Turn is Turn.Human human)
                {
                    if (View.Clocks?.LimitMs is ulong ms)
                    {
                        await Task.Delay(TimeSpan.FromMilliseconds(ms + 2), token);
                        continue;
                    }
                    if (!competitive && (Suggest || Heat))
                    {
                        var alternatives = Heat;
                        var advice = await Task.Run(
                            () => engine.Hint(human.Position, alternatives),
                            token
                        );
                        token.ThrowIfCancellationRequested();
                        Hint = advice;
                        Refresh();
                    }
                    return;
                }
                await Answer(Game, Turn, token);
            }
        }
        catch (Exception) when (token.IsCancellationRequested) { }
        catch (Exception)
        {
            Paused = true;
            Notice = T(Turn is Turn.Remote ? "seat.remote.failed" : "app.unavailable");
            Refresh();
        }
    }

    async Task Answer(Match game, Turn request, CancellationToken token)
    {
        var timer = System.Diagnostics.Stopwatch.StartNew();
        uint ticket = request is Turn.Engine local ? local.Ticket : ((Turn.Remote)request).Ticket;
        Analysis analysis;
        try
        {
            // A timed reply goes straight back to the referee, independent of UI painting.
            if (request is Turn.Engine e)
                analysis = await Task.Run(() => engine.Think(e.Position, e.Budget), token)
                    .ConfigureAwait(!competitive);
            else
            {
                using var deadline = CancellationTokenSource.CreateLinkedTokenSource(token);
                deadline.CancelAfter(
                    TimeSpan.FromMilliseconds((View.Clocks?.LimitMs ?? 30_000) + 2)
                );
                analysis = await Task.Run(() => Fetch((Turn.Remote)request, deadline.Token), token)
                    .ConfigureAwait(!competitive);
            }
        }
        catch (Exception) when (competitive && !token.IsCancellationRequested)
        {
            game.Fail(ticket);
            return;
        }
        token.ThrowIfCancellationRequested();
        if (!competitive && View.Black is not Seat.Human && View.White is not Seat.Human)
        {
            var wait = (int)(N("motion.flip") + N("motion.flipDelay") - timer.ElapsedMilliseconds);
            if (wait > 0)
                await Task.Delay(wait, token);
        }
        game.Play(ticket, analysis.Reply);
    }

    public void Dispose()
    {
        Cancel();
        generation.Dispose();
        Contest?.Dispose();
        Game.Dispose();
        engine.Dispose();
    }

    async Task ExpirePass(int stamp)
    {
        await Task.Delay((int)N("motion.pass"));
        if (stamp == passStamp && Notice != null)
        {
            Notice = null;
            Refresh();
        }
    }

    static async Task<Analysis> Fetch(Turn.Remote remote, CancellationToken token) =>
        WuhuiAppMethods.ReadReply(await Exchange(remote.Url, remote.Request, token), remote.Ticket);

    internal static async Task<string> Exchange(string url, string request, CancellationToken token)
    {
        using var socket = new ClientWebSocket();
        await socket.ConnectAsync(new Uri(url), token);
        await socket.SendAsync(
            Encoding.UTF8.GetBytes(request).AsMemory(),
            WebSocketMessageType.Text,
            true,
            token
        );
        using var output = new MemoryStream();
        var data = new byte[8192];
        while (true)
        {
            var part = await socket.ReceiveAsync(data.AsMemory(), token);
            if (
                part.MessageType != WebSocketMessageType.Text
                || output.Length + part.Count > 1_048_576
            )
                throw new InvalidDataException();
            output.Write(data, 0, part.Count);
            if (part.EndOfMessage)
                return Encoding.UTF8.GetString(output.ToArray());
        }
    }

    public static string SideName(Side side) => T(side == Side.Black ? "side.black" : "side.white");

    public static string Name(Seat seat, bool second = false) =>
        seat switch
        {
            Seat.Human => T(second ? "seat.opponent" : "seat.you"),
            Seat.Wuhui v => T(
                "seat.wuhui",
                ("level", T("level." + v.Level.ToString().ToLowerInvariant()))
            ),
            _ => T("seat.remote"),
        };

    public static string Square(byte sq) =>
        sq == 64 ? T("move.pass_short") : WuhuiAppMethods.MoveName(sq).ToUpperInvariant();

    public static string Result(GameView v) => Result(v.Result!, v.Positions[^1]);

    public static string Result(GameResult r, PositionView p)
    {
        if (r.Forfeit is { } loss)
            return T(
                loss.Cause switch
                {
                    Fault.Illegal => "play.over.illegal",
                    Fault.Timeout => "play.over.time",
                    _ => "play.over.failure",
                },
                ("side", SideName(loss.Side))
            );
        return T(
            r.BlackPoints == 1 ? "play.over.black"
                : r.BlackPoints == 0 ? "play.over.white"
                : "play.over.draw",
            ("black", p.BlackCount),
            ("white", p.WhiteCount)
        );
    }
}
