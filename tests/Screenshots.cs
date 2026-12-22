using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Microsoft.Win32;

namespace PCTuneUp
{
    /// <summary>Draws the README pictures with made-up data, so nobody's real files or apps end up in them.</summary>
    static class Screenshots
    {
        const long GB = 1L << 30, MB = 1L << 20;
        const string Root = @"Software\PCTuneUpDemo";

        public static int Draw(string folder)
        {
            Directory.CreateDirectory(folder);
            try
            {
                using (RegistryKey run = Registry.CurrentUser.CreateSubKey(Root + @"\Run"))
                    foreach (string exe in new[] { "notepad", "charmap", "mspaint", "calc", "write", "osk", "magnify", "msinfo32", "cleanmgr", "dfrgui", "mstsc" })
                        run.SetValue(exe, exe + ".exe");
                foreach (bool dark in new[] { true, false })
                {
                    MainView view = Demo(dark);
                    string suffix = dark ? "-dark.png" : "-light.png";
                    Save(view, "Overview", Path.Combine(folder, "overview" + suffix));
                    Save(view, "Cleanup", Path.Combine(folder, "cleanup" + suffix));
                    Save(view, "Running", Path.Combine(folder, "running" + suffix));
                    view.Window.Close();
                }
            }
            finally { Registry.CurrentUser.DeleteSubKeyTree(Root, false); }
            return 0;
        }

        static MainView Demo(bool dark)
        {
            int step = 0;
            Services s = Services.Real();
            s.Startup = new StartupManager(Root, true);
            s.Read = delegate
            {
                step++;
                double wave = Math.Sin(step / 5.0) + Math.Sin(step / 2.3) / 2;
                return new Reading
                {
                    Vitals = new Vitals
                    {
                        MemoryTotal = 16 * GB, MemoryAvailable = (long)((4.6 - 0.5 * wave) * GB), DiskTotal = 476 * GB, DiskFree = 58 * GB,
                        DiskName = "C:", Uptime = TimeSpan.FromHours(30)
                    },
                    Cpu = Math.Max(0.04, 0.19 + 0.09 * wave),
                    Apps = Apps()
                };
            };
            s.CleanTargets = delegate
            {
                List<CleanTarget> all = Cleaner.BuildTargets().Where(t => !new[] { "chrome", "brave", "firefox", "msedge", "dev", "shaders" }.Contains(t.Id)).ToList();
                all.Add(new CleanTarget { Id = "web", Name = "Browser cache", Detail = "Saved copies of web pages. Passwords, history and sign-ins are not touched.", OnByDefault = true });
                all.Add(new CleanTarget { Id = "dev", Name = "npm and pip download caches", Detail = "Packages are downloaded again the next time a project needs them." });
                all.Add(new CleanTarget { Id = "shaders", Name = "Graphics shader cache", Detail = "Can grow very large. Games rebuild it, so they may stutter the first time you play again." });
                return all;
            };
            var sizes = new Dictionary<string, long> { { "shaders", 38 * GB }, { "temp", 5 * GB + 300 * MB }, { "web", 2 * GB + 100 * MB }, { "dev", 940 * MB }, { "bin", 610 * MB }, { "reports", 85 * MB } };
            s.ScanTarget = t => new CleanResult { Bytes = sizes[t.Id], Files = 100 };

            var view = new MainView(dark, s);
            view.Window.Width = 1100;
            view.Window.Height = 800;
            Tests.ShowHidden(view);
            for (int i = 0; i < 60; i++) { var ignored = view.Sample(); Settle(15); }
            Settle(300);
            return view;
        }

        static List<RunningApp> Apps()
        {
            string system = Environment.SystemDirectory + "\\";
            var list = new List<RunningApp>
            {
                App("browser", "Web browser", system + "magnify.exe", 2300, 0.021, 24), App("photos", "Photo editor", system + "charmap.exe", 890, 0.048, 1),
                App("explorer", "Windows Explorer", null, 412, 0.004, 1), App("svchost", "Windows services", null, 388, 0.003, 71),
                App("MsMpEng", "Microsoft Defender Antivirus", null, 341, 0.012, 1), App("notepad", "Notepad", system + "notepad.exe", 164, 0, 3),
                App("dwm", "Windows desktop display", null, 142, 0.009, 1), App("mstsc", "Remote Desktop", system + "mstsc.exe", 118, 0.001, 1),
                App("osk", "On-Screen Keyboard", system + "osk.exe", 46, 0, 1), App("calc", "Calculator", system + "calc.exe", 38, 0, 1)
            };
            return list;
        }

        static RunningApp App(string process, string name, string path, long mb, double cpu, int count)
        {
            return new RunningApp { ProcessName = process, Name = name, Path = path, Memory = mb * MB, Cpu = cpu, CanClose = path != null, Pids = Enumerable.Range(1, count).ToList() };
        }

        static void Settle(int ms)
        {
            var clock = System.Diagnostics.Stopwatch.StartNew();
            do { Tests.Pump(); System.Threading.Thread.Sleep(5); } while (clock.ElapsedMilliseconds < ms);
        }

        static void Save(MainView view, string page, string file)
        {
            view.Go(page);
            Settle(700);
            const double Scale = 1.5;
            var root = (FrameworkElement)view.Window.Content;
            var drawing = new DrawingVisual();
            var area = new Rect(0, 0, root.ActualWidth, root.ActualHeight);
            using (DrawingContext dc = drawing.RenderOpen())
            {
                dc.DrawRectangle(view.Window.Background, null, area);
                dc.DrawRectangle(new VisualBrush(root) { Stretch = Stretch.Fill, ViewboxUnits = BrushMappingMode.Absolute, Viewbox = area }, null, area);
            }
            var bitmap = new RenderTargetBitmap((int)(area.Width * Scale), (int)(area.Height * Scale), 96 * Scale, 96 * Scale, PixelFormats.Pbgra32);
            bitmap.Render(drawing);
            var png = new PngBitmapEncoder();
            png.Frames.Add(BitmapFrame.Create(bitmap));
            using (FileStream stream = File.Create(file)) png.Save(stream);
            Console.WriteLine("Drew " + file);
        }
    }
}
