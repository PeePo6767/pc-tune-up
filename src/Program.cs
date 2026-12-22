using System;
using System.Collections.Generic;
using System.Linq;
using System.Reflection;
using System.Runtime.Versioning;
using System.Threading;
using System.Windows;
using System.Windows.Threading;

[assembly: AssemblyTitle("PC Tune-Up")]
[assembly: AssemblyProduct("PC Tune-Up")]
[assembly: AssemblyVersion("1.0.0.0")]
[assembly: TargetFramework(".NETFramework,Version=v4.8")]

namespace PCTuneUp
{
    static class Program
    {
        [STAThread]
        static int Main(string[] args)
        {
            // The app starts itself with administrator rights for this one change, then exits.
            if (args.Length > 0 && args[0] == Dns.Argument) return Dns.RunFromArguments(args);

            // Follows the Windows theme unless started with --light or --dark.
            bool? dark = args.Contains("--dark") ? true : args.Contains("--light") ? false : (bool?)null;
            var app = new Application();
            app.DispatcherUnhandledException += delegate(object sender, DispatcherUnhandledExceptionEventArgs e)
            {
                MessageBox.Show("Something went wrong: " + e.Exception.Message, "PC Tune-Up", MessageBoxButton.OK, MessageBoxImage.Error);
                e.Handled = true;
            };
            return app.Run(new MainView(dark, Services.Real()).Window);
        }
    }

    /// <summary>One look at the PC, taken every two seconds.</summary>
    public class Reading
    {
        public Vitals Vitals;
        public double Cpu;
        public List<RunningApp> Apps;
    }

    /// <summary>Everything the window needs from the PC. Tests swap parts of this for harmless stand-ins.</summary>
    public class Services
    {
        public StartupManager Startup;
        public WindowsProxy Proxy;
        public ProxyStore Proxies;
        public Func<Reading> Read;
        public Func<List<CleanTarget>> CleanTargets;
        public Func<CleanTarget, CleanResult> ScanTarget;

        public static Services Real()
        {
            var cpu = new CpuMeter();
            var monitor = new ProcessMonitor();
            return new Services
            {
                Startup = new StartupManager(),
                Proxy = new WindowsProxy(null),
                Proxies = new ProxyStore(ProxyStore.DefaultFile()),
                Read = () => new Reading { Vitals = Vitals.Read(), Cpu = cpu.Next(), Apps = monitor.Read() },
                CleanTargets = Cleaner.BuildTargets,
                ScanTarget = t => Cleaner.Scan(t, CancellationToken.None)
            };
        }
    }
}
