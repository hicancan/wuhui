using Velopack;
using Velopack.Exceptions;
using Velopack.Locators;
using Velopack.Sources;

namespace Wuhui;

/// Where the player's files live and whether the program can replace itself.
internal static class Installation
{
    static readonly IVelopackLocator Layout = VelopackLocator.Current;

    public static readonly string Data = Environment.GetEnvironmentVariable("WUHUI_DATA_DIR")
        ?? (
            Layout.IsPortable
                ? Path.Combine(Layout.RootAppDir!, "data")
                : Path.Combine(
                    Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                    Design.Latin
                )
        );

    // A portable package also has a version. Only Setup owns an installation.
    public static readonly Updates? Updates = Layout
        is { IsPortable: false, CurrentlyInstalledVersion: not null }
        ? new()
        : null;
}

internal sealed class Updates
{
    readonly UpdateManager manager = new(
        new SimpleWebSource(Design.Product.GetProperty("downloadOrigin").GetString() + "/windows")
    );
    Task<Outcome>? active;

    /** The fetched release waiting for a restart. */
    public string? Ready { get; private set; }
    public event Action? Changed;

    public enum Outcome
    {
        Latest,
        Ready,
        Offline,
        Failed,
    }

    // A scheduled check and a click on the UI thread share the same download.
    public Task<Outcome> Check() => active is { IsCompleted: false } ? active : active = Download();

    async Task<Outcome> Download()
    {
        try
        {
            if (manager.UpdatePendingRestart is { } pending)
            {
                Found(pending.Version.ToString());
                return Outcome.Ready;
            }
            if (await manager.CheckForUpdatesAsync() is not { } update)
                return Outcome.Latest;
            await manager.DownloadUpdatesAsync(update);
            Found(update.TargetFullRelease.Version.ToString());
            return Outcome.Ready;
        }
        catch (Exception e) when (e is HttpRequestException or TaskCanceledException)
        {
            return Outcome.Offline;
        }
        catch (Exception e)
            when (e
                    is IOException
                        or UnauthorizedAccessException
                        or InvalidOperationException
                        or System.Text.Json.JsonException
                        or AcquireLockFailedException
                        or ChecksumFailedException
                        or NotInstalledException
            )
        {
            return Outcome.Failed;
        }
    }

    void Found(string version)
    {
        if (Ready == version)
            return;
        Ready = version;
        Changed?.Invoke();
    }

    /** Looks now, then again every six hours while the window stays open. */
    public void Keep(Microsoft.UI.Dispatching.DispatcherQueue queue)
    {
        _ = Check();
        var timer = queue.CreateTimer();
        timer.Interval = TimeSpan.FromHours(6);
        timer.Tick += (_, _) => _ = Check();
        timer.Start();
    }

    public void RestartNow()
    {
        if (manager.UpdatePendingRestart is { } pending)
            manager.ApplyUpdatesAndRestart(pending);
    }
}
