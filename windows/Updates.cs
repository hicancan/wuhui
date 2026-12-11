// Keeping the installed app current: Velopack looks for a newer release on the download store when the app starts
// and every six hours while it stays open, fetches it quietly and says so once; a restart applies it.
using Velopack;
using Velopack.Sources;

namespace Verum;

internal static class Updates
{
    static readonly UpdateManager Manager = new(new SimpleWebSource(Design.Product.GetProperty("downloadOrigin").GetString() + "/windows"));
    /** The fetched release waiting for a restart. */
    public static string? Ready { get; private set; }
    public static event Action? Changed;

    public enum Outcome { NotInstalled, Latest, Ready, Offline }

    public static async Task<Outcome> Check()
    {
        if (!Manager.IsInstalled) return Outcome.NotInstalled;
        try
        {
            if (Manager.UpdatePendingRestart is { } pending) { Found(pending.Version.ToString()); return Outcome.Ready; }
            if (await Manager.CheckForUpdatesAsync() is not { } update) return Outcome.Latest;
            await Manager.DownloadUpdatesAsync(update);
            Found(update.TargetFullRelease.Version.ToString());
            return Outcome.Ready;
        }
        catch (Exception e) when (e is HttpRequestException or IOException or TaskCanceledException or InvalidOperationException) { return Outcome.Offline; }
    }

    static void Found(string version)
    {
        if (Ready == version) return;
        Ready = version;
        Changed?.Invoke();
    }

    /** Looks now, then again every six hours while the window stays open. */
    public static void Keep(Microsoft.UI.Dispatching.DispatcherQueue queue)
    {
        _ = Check();
        var timer = queue.CreateTimer();
        timer.Interval = TimeSpan.FromHours(6);
        timer.Tick += (_, _) => _ = Check();
        timer.Start();
    }

    public static void RestartNow()
    {
        if (Manager.UpdatePendingRestart is { } pending) Manager.ApplyUpdatesAndRestart(pending);
    }
}
