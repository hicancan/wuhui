using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Velopack;

namespace Wuhui;

internal static class Program
{
    [STAThread]
    public static void Main()
    {
        VelopackApp.Build().Run();
        WinRT.ComWrappersSupport.InitializeComWrappers();
        Application.Start(_ =>
        {
            SynchronizationContext.SetSynchronizationContext(
                new DispatcherQueueSynchronizationContext(DispatcherQueue.GetForCurrentThread())
            );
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
        Linen.UI.Paint.Configure(Design.At("color"));
        Resources.MergedDictionaries.Add(Linen.UI.LinenTheme.Build());
        window = new TableWindow();
        window.Activate();
        Installation.Updates?.Keep(window.DispatcherQueue);
    }
}
