using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Velopack;
using Velopack.Sources;

namespace Verum;

internal static class Program
{
    [STAThread]
    public static void Main()
    {
        VelopackApp.Build().Run();
        WinRT.ComWrappersSupport.InitializeComWrappers();
        Application.Start(_ => {
            SynchronizationContext.SetSynchronizationContext(new DispatcherQueueSynchronizationContext(DispatcherQueue.GetForCurrentThread()));
            new App();
        });
    }
}
public sealed partial class App : Application
{
    private Window? window;
    public App() => InitializeComponent();
    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        window = new TableWindow();
        window.Activate();
        var area=Microsoft.UI.Windowing.DisplayArea.GetFromWindowId(window.AppWindow.Id,Microsoft.UI.Windowing.DisplayAreaFallback.Primary).WorkArea;
        window.AppWindow.Resize(new Windows.Graphics.SizeInt32(Math.Min(1220,area.Width),Math.Min(840,area.Height)));
        _ = CheckUpdates();
    }
    static async Task CheckUpdates()
    {
        try {
            var manager = new UpdateManager(new SimpleWebSource(Design.Product.GetProperty("downloadOrigin").GetString() + "/windows"));
            if (manager.IsInstalled && await manager.CheckForUpdatesAsync() is {} update)
                await manager.DownloadUpdatesAsync(update);
        } catch (Exception e) when (e is IOException or HttpRequestException or TaskCanceledException or InvalidOperationException) { }
    }
}
