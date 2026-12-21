using System;
using System.Threading;
using System.Windows;

namespace YyIme;

public partial class App : Application
{
    private Mutex? singleInstance;
    private bool ownsMutex;

    protected override void OnStartup(StartupEventArgs e)
    {
        base.OnStartup(e);
        singleInstance = new Mutex(true, @"Local\YYIme.Desktop.70E2220D", out ownsMutex);
        if (!ownsMutex)
        {
            MessageBox.Show("YY IME は起動済みです。通知領域または Ctrl+Alt+K で開けます。", "YY IME");
            Shutdown();
            return;
        }
        try
        {
            MainWindow = new Panel();
            MainWindow.Show();
        }
        catch (Exception exception)
        {
            MessageBox.Show(exception.Message, "YY IME を開けませんでした", MessageBoxButton.OK, MessageBoxImage.Error);
            Shutdown(1);
        }
    }

    protected override void OnExit(ExitEventArgs e)
    {
        if (ownsMutex) singleInstance?.ReleaseMutex();
        singleInstance?.Dispose();
        base.OnExit(e);
    }
}
