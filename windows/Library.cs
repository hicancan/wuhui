using System.Security.Cryptography;
using Wuhui.Kernel;
using static Wuhui.Design;

namespace Wuhui;

/// The files on the shelf are the same ones opened by all three clients.
internal static class Library
{
    static string Home => Path.Combine(Installation.Data, "games");
    static string Practice => Path.Combine(Installation.Data, "practice.games");

    public static string Book() => Path.Combine(Home, Guid.NewGuid().ToString("N") + ".games");

    public static string Snapshot(byte[] data) =>
        Path.Combine(Home, Convert.ToHexStringLower(SHA256.HashData(data)) + ".games");

    public static IEnumerable<FileInfo> Books() =>
        Directory.Exists(Home)
            ? new DirectoryInfo(Home)
                .EnumerateFiles("*.games")
                .OrderByDescending(f => f.LastWriteTimeUtc)
            : [];

    public static void Write(string file, byte[] bytes)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(file)!);
        string staging = file + "." + Guid.NewGuid().ToString("N") + ".part";
        try
        {
            File.WriteAllBytes(staging, bytes);
            File.Move(staging, file, true);
        }
        finally
        {
            File.Delete(staging);
        }
    }

    public static void Save(Match game) => Write(Practice, game.Export());

    public static void Archive(Match game)
    {
        var view = game.View();
        if (view.Plies.Length == 0 && view.Result == null)
            return;
        var bytes = game.Export();
        var file = Snapshot(bytes);
        if (!File.Exists(file))
            Write(file, bytes);
    }

    public static Match Restore(Seat black, Seat white) =>
        File.Exists(Practice)
            ? Match.Restore(File.ReadAllBytes(Practice), black, white)
            : new Match(new Start.Initial(), black, white, null);
}

internal sealed class Notebook : IDisposable
{
    readonly Engine engine = new(12, 1);
    Study? study;
    int generation;
    public string? FileName { get; private set; }
    public StudyView? View { get; private set; }
    public string? Error { get; private set; }
    public bool Concealed { get; private set; }
    public bool Comparing { get; set; }
    public byte? Answer { get; private set; }
    public event Action? Changed;

    public void Enter(Match live)
    {
        if (study != null)
        {
            Resume();
            return;
        }
        var latest = Library.Books().FirstOrDefault();
        if (latest != null)
            Open(latest.FullName);
        if (study == null)
            Current(live);
    }

    public void Current(Match game)
    {
        string path = Library.Snapshot(game.Export());
        if (File.Exists(path))
            Open(path);
        else
            Attach(Study.FromMatch(game), path);
    }

    public void Open(string path)
    {
        try
        {
            Attach(Study.Open(File.ReadAllBytes(path)), path);
        }
        catch (Exception)
        {
            Error = T("review.file_failed");
            Changed?.Invoke();
        }
    }

    public void Import(byte[] bytes)
    {
        var path = Library.Snapshot(bytes);
        if (File.Exists(path))
            Open(path);
        else
            Attach(Study.Open(bytes), path);
    }

    public void Diagram(string position) => Attach(Study.Diagram(position.Trim()), Library.Book());

    public void Contest(Series series, string file, uint index)
    {
        var bytes = series.Export();
        var path = series.View().Current == null ? file : Library.Snapshot(bytes);
        var next = Study.Open(File.Exists(path) ? File.ReadAllBytes(path) : bytes);
        next.Act(new StudyAction.Select(index));
        Attach(next, path);
    }

    void Attach(Study next, string path)
    {
        Stop();
        study?.Dispose();
        study = next;
        FileName = path;
        View = next.View();
        Error = null;
        Concealed = Comparing = false;
        Answer = null;
        Save();
        Resume();
    }

    void Save()
    {
        try
        {
            Library.Write(FileName!, Export());
        }
        catch (Exception)
        {
            Error = T("storage.failed");
        }
    }

    public byte[] Export() => study!.Export();

    public Match Practice(GameView live) => study!.Practice(live.Black, live.White);

    public void Quiz()
    {
        Answer = null;
        Concealed = !Concealed;
        Changed?.Invoke();
    }

    public void Act(StudyAction action)
    {
        if (study == null)
            return;
        try
        {
            var v = study.Act(action);
            if (action is StudyAction.Place p && Concealed)
                Answer = p.Mv;
            if (action is not StudyAction.Place)
                Answer = null;
            if (action is StudyAction.Select or StudyAction.Seek)
                Comparing = false;
            Concealed = false;
            Error = null;
            View = v;
            Save();
            if (action is StudyAction.Select)
            {
                Resume();
                return;
            }
        }
        catch (WuhuiException)
        {
            Error = T("review.invalid");
        }
        Changed?.Invoke();
    }

    public void Stop()
    {
        ++generation;
        engine.Stop();
    }

    public void Resume()
    {
        Stop();
        Changed?.Invoke();
        if (study != null)
            _ = Solve(study, generation);
    }

    async Task Solve(Study book, int id)
    {
        try
        {
            while (id == generation && View!.Rows.Length < View.Decisions)
            {
                bool more = await Task.Run(() => book.AuditStep(engine));
                if (id != generation)
                    break;
                View = book.View();
                if (!more || View.Rows.Length <= 6 || View.Rows.Length % 5 == 0)
                    Changed?.Invoke();
                if (!more)
                    break;
            }
        }
        catch (Exception)
        {
            if (id == generation)
            {
                Error = T("app.unavailable");
                Changed?.Invoke();
            }
        }
    }

    public void Dispose()
    {
        Stop();
        study?.Dispose();
        engine.Dispose();
    }
}
