using System;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Threading;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Interop;
using System.Windows.Markup;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

namespace PCTuneUp
{
    /// <summary>The window and every page except Network, which has its own class.</summary>
    public class MainView
    {
        // Same order as the menu.
        static readonly string[] Pages = { "Overview", "Cleanup", "Large", "Startup", "Running", "Network", "Settings" };
        const int AppsShown = 30;
        const long LargeFileBytes = 250L * 1024 * 1024;
        const long GB = 1L << 30;

        // Glyphs from the Windows icon font, for rows without a real icon.
        const string WindowsGlyph = "\uE770", MissingGlyph = "\uE7BA", FileGlyph = "\uE8A5";
        static readonly Dictionary<string, string> CleanGlyphs = new Dictionary<string, string>
        {
            { "temp", "\uE8A5" }, { "reports", "\uEBE8" }, { "dev", "\uE943" }, { "shaders", "\uE7FC" }, { "bin", "\uE74D" }
        };

        public readonly Window Window;
        /// <summary>Asks a yes or no question. Tests replace it so no message box waits for a person.</summary>
        public Func<string, bool> Ask;

        readonly Services pc;
        readonly NetworkPage network;
        readonly bool elevated = Admin.IsElevated();
        readonly DispatcherTimer timer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(2) };
        readonly HistoryChart memoryChart, cpuChart;

        readonly ObservableCollection<Row> findings = new ObservableCollection<Row>();
        readonly ObservableCollection<Row> cleanRows = new ObservableCollection<Row>();
        readonly ObservableCollection<Row> startupRows = new ObservableCollection<Row>();
        readonly ObservableCollection<Row> appRows = new ObservableCollection<Row>();
        readonly ObservableCollection<Row> planRows = new ObservableCollection<Row>();
        readonly ObservableCollection<Row> tweakRows = new ObservableCollection<Row>();
        readonly Dictionary<Row, long> cleanBytes = new Dictionary<Row, long>();

        List<RunningApp> apps = new List<RunningApp>();
        Vitals vitals;
        Headline headline;
        string memoryHover, cpuHover;
        bool sampling, cleaning, scanning, scanned, searched;
        long junkBytes, shaderBytes;
        CancellationTokenSource search;

        /// <param name="dark">null follows the Windows app theme.</param>
        public MainView(bool? dark, Services services)
        {
            pc = services;
            Ask = ShowQuestion;
            Assembly assembly = Assembly.GetExecutingAssembly();
            using (Stream xaml = assembly.GetManifestResourceStream("MainWindow.xaml"))
                Window = (Window)XamlReader.Load(xaml);
            using (Stream icon = assembly.GetManifestResourceStream("app.ico"))
                Window.Icon = BitmapFrame.Create(icon, BitmapCreateOptions.None, BitmapCacheOption.OnLoad);

            bool isDark = dark ?? Tweaks.ReadDword(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "AppsUseLightTheme", 1) == 0;
            ApplyTheme(isDark);

            memoryChart = AddChart("MemChart", 1, 1, s => s.ToString("P0"), s => { memoryHover = s; ShowMeterText(0); });
            cpuChart = AddChart("CpuChart", 1, 1, s => s.ToString("P0"), s => { cpuHover = s; ShowMeterText(0); });

            Items("Findings").ItemsSource = findings;
            Items("CleanList").ItemsSource = cleanRows;
            Items("StartupList").ItemsSource = startupRows;
            Items("AppList").ItemsSource = appRows;
            Items("PlanList").ItemsSource = planRows;
            Items("TweakList").ItemsSource = tweakRows;

            Text("AdminText").Text = elevated
                ? "Running as administrator."
                : "Some system files and startup apps need administrator rights.";
            if (elevated) Get<Button>("AdminButton").Visibility = Visibility.Collapsed;

            BuildCleanRows();
            LoadStartup();
            WireEvents();
            network = new NetworkPage(this, pc.Proxy, pc.Proxies);

            Get<ListBox>("Nav").SelectedIndex = 0;
            timer.Tick += async delegate
            {
                if (Window.WindowState == WindowState.Minimized) return;
                if (Get<FrameworkElement>("PageNetwork").IsVisible) await Task.WhenAll(Sample(), network.Sample());
                else await Sample();
            };
            Window.Loaded += async delegate
            {
                timer.Start();
                await Sample();
                await Scan();
                ShowOverview();
            };
            Window.Closed += delegate
            {
                timer.Stop();
                if (search != null) search.Cancel();
            };
        }

        // ---- Helpers shared with the Network page ------------------------------------------

        public T Get<T>(string name) where T : class
        {
            var found = Window.FindName(name) as T;
            if (found == null) throw new InvalidOperationException("Missing element " + name);
            return found;
        }

        public TextBlock Text(string name) { return Get<TextBlock>(name); }
        public ItemsControl Items(string name) { return Get<ItemsControl>(name); }

        /// <summary>Shows a status line, or hides it when there is nothing to say.</summary>
        public void Say(string element, string message)
        {
            TextBlock text = Text(element);
            text.Text = message;
            text.Visibility = message.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
        }

        public HistoryChart AddChart(string host, double fixedMax, double smallestMax, Func<double, string> format, Action<string> hovered)
        {
            var chart = new HistoryChart(fixedMax, smallestMax, format, hovered);
            Get<Decorator>(host).Child = chart;
            return chart;
        }

        void ApplyTheme(bool dark)
        {
            // name, dark, light
            string[,] colors =
            {
                { "Bg", "#141517", "#EEEFF1" },         // window
                { "Surface", "#1E2023", "#FFFFFF" },    // panels
                { "Raised", "#2C2F33", "#D9DCE1" },     // buttons, icon plates, selected menu item
                { "Line", "#2C2F33", "#E3E5E8" },
                { "Edge", "#50545B", "#B9BDC4" },
                { "Control", "#8C9198", "#6B7078" },    // outlines of unticked boxes and switches
                { "Ink", "#F4F4F1", "#16181B" },
                { "Muted", "#A4A8AE", "#5A5F67" },
                { "Accent", "#FFC61A", "#FFC61A" },
                { "AccentEdge", "#FFC61A", "#16181B" }, // yellow alone is too faint on white, so light mode outlines it
                { "OnAccent", "#16181B", "#16181B" },
                { "Data", "#C6CAD0", "#3B4048" },
                { "DataSoft", "#34383D", "#DDE0E4" },
                { "Bad", "#FF8272", "#BF2A1B" }
            };
            for (int i = 0; i < colors.GetLength(0); i++)
            {
                var brush = new SolidColorBrush((Color)ColorConverter.ConvertFromString(colors[i, dark ? 1 : 2]));
                brush.Freeze();
                Window.Resources[colors[i, 0]] = brush;
            }
            Window.SourceInitialized += delegate
            {
                // Makes the title bar part of the window. Windows 10 ignores the color and keeps its own.
                const int DarkMode = 20, CaptionColor = 35;
                IntPtr handle = new WindowInteropHelper(Window).Handle;
                Color bg = ((SolidColorBrush)Window.Resources["Bg"]).Color;
                int on = dark ? 1 : 0, color = bg.R | bg.G << 8 | bg.B << 16;
                Native.DwmSetWindowAttribute(handle, DarkMode, ref on, 4);
                Native.DwmSetWindowAttribute(handle, CaptionColor, ref color, 4);
            };
        }

        void WireEvents()
        {
            Get<ListBox>("Nav").SelectionChanged += async delegate { await ShowPage(Get<ListBox>("Nav").SelectedIndex); };

            OnRowClick<Button>("Findings", row => Go(((Finding)row.Source).Page));
            OnRowClick<Button>("AppList", async row => await CloseApp(row));
            OnRowClick<Button>("FileList", row => Open("explorer.exe", "/select,\"" + ((LargeFile)row.Source).FullPath + "\""));

            Get<Button>("VerdictButton").Click += delegate { Go("Cleanup"); };
            Get<Button>("ScanButton").Click += async delegate { Text("CleanStatus").Text = ""; await Scan(); };
            Get<Button>("CleanButton").Click += async delegate { await Clean(); };
            Get<Button>("StorageButton").Click += delegate { Open("ms-settings:storagesense", null); };
            Get<Button>("StartupSettingsButton").Click += delegate { Open("ms-settings:startupapps", null); };
            Get<Button>("FindButton").Click += async delegate { await FindLargeFiles(); };
            Get<Button>("AdminButton").Click += delegate { RestartAsAdmin(); };
        }

        /// <summary>Handles clicks on a control inside a list row and passes on the row it belongs to.</summary>
        void OnRowClick<T>(string list, Action<Row> handler) where T : ButtonBase
        {
            Items(list).AddHandler(ButtonBase.ClickEvent, new RoutedEventHandler(delegate(object sender, RoutedEventArgs e)
            {
                var control = e.OriginalSource as T;
                var row = control == null ? null : control.DataContext as Row;
                if (row != null) handler(row);
            }));
        }

        /// <summary>For rows with more than one button: passes on which one, by its Tag.</summary>
        public void OnRowButton(string list, Action<Row, string> handler)
        {
            Items(list).AddHandler(ButtonBase.ClickEvent, new RoutedEventHandler(delegate(object sender, RoutedEventArgs e)
            {
                var button = e.OriginalSource as Button;
                var row = button == null ? null : button.DataContext as Row;
                if (row != null) handler(row, button.Tag as string);
            }));
        }

        /// <summary>Waits until the click itself is finished, so a handler can safely show a message.</summary>
        public Action<Row> Later(Action<Row> handler)
        {
            return row => Window.Dispatcher.BeginInvoke(new Action(() => handler(row)));
        }

        public void Go(string page)
        {
            Get<ListBox>("Nav").SelectedIndex = Array.IndexOf(Pages, page);
        }

        async Task ShowPage(int index)
        {
            for (int i = 0; i < Pages.Length; i++)
                Get<FrameworkElement>("Page" + Pages[i]).Visibility = i == index ? Visibility.Visible : Visibility.Collapsed;
            if (index < 0) return;
            if (Window.IsLoaded && SystemParameters.ClientAreaAnimation)
                Get<FrameworkElement>("Page" + Pages[index]).BeginAnimation(UIElement.OpacityProperty, new DoubleAnimation(0.2, 1, TimeSpan.FromMilliseconds(140)));

            switch (Pages[index])
            {
                case "Startup": LoadStartup(); break;
                case "Settings": LoadSettings(); break;
                case "Running": ShowApps(true); break;
                case "Network": await network.Open(); break;
                case "Cleanup": if (Window.IsLoaded) await Scan(); break;
                case "Large": if (!searched) await FindLargeFiles(); break;
            }
        }

        bool ShowQuestion(string question)
        {
            return MessageBox.Show(Window, question, "PC Tune-Up", MessageBoxButton.YesNo, MessageBoxImage.Warning, MessageBoxResult.No) == MessageBoxResult.Yes;
        }

        public void Tell(string message)
        {
            MessageBox.Show(Window, message, "PC Tune-Up", MessageBoxButton.OK, MessageBoxImage.Information);
        }

        public void Open(string file, string arguments)
        {
            try { Process.Start(new ProcessStartInfo(file, arguments ?? "") { UseShellExecute = true }); }
            catch (Exception e) { Tell("Windows could not open that. " + e.Message); }
        }

        void RestartAsAdmin()
        {
            if (cleaning) { Tell("Wait for the cleanup to finish first."); return; }
            try
            {
                Process.Start(new ProcessStartInfo(Assembly.GetExecutingAssembly().Location) { UseShellExecute = true, Verb = "runas" });
                Window.Close();
            }
            catch (Win32Exception) { } // the user said no to the Windows prompt
        }

        // ---- Overview ----------------------------------------------------------------------

        internal async Task Sample()
        {
            if (sampling) return;
            sampling = true;
            try
            {
                Reading now = await Task.Run(pc.Read);
                apps = now.Apps;
                vitals = now.Vitals;
                memoryChart.Add(now.Vitals.MemoryUsedShare);
                cpuChart.Add(now.Cpu);
                Text("MemValue").Text = now.Vitals.MemoryUsedShare.ToString("P0");
                Text("CpuValue").Text = now.Cpu.ToString("P0");
                ShowMeterText(now.Cpu);
                ShowOverview();
                ShowApps(false);
                ShowStartupMemory();
            }
            finally { sampling = false; }
        }

        void ShowMeterText(double load)
        {
            if (vitals == null) return;
            Text("MemSub").Text = memoryHover ?? Format.Size(vitals.MemoryAvailable) + " free of " + Format.Size(vitals.MemoryTotal);
            RunningApp busiest = apps.OrderByDescending(a => a.Cpu).FirstOrDefault();
            Text("CpuSub").Text = cpuHover ?? (busiest != null && busiest.Cpu >= 0.03
                ? "Busiest: " + busiest.Name + ", " + busiest.Cpu.ToString("P0")
                : "Nothing is working it hard");
        }

        void ShowOverview()
        {
            if (vitals == null) return;
            List<Finding> review = Advisor.Review(vitals, apps, StartupCount());
            headline = scanned ? Advisor.Summarize(review, junkBytes, shaderBytes)
                : new Headline { Title = "Checking this PC", Detail = "Looking for files that can go..." };
            Text("Verdict").Text = headline.Title;
            Text("VerdictSub").Text = headline.Detail;
            Get<Button>("VerdictButton").Visibility = headline.OffersCleanup ? Visibility.Visible : Visibility.Collapsed;
            ShowDriveMap(headline.OffersCleanup ? junkBytes + shaderBytes : 0);
            ShowFindings(review);
        }

        void ShowDriveMap(long clearable)
        {
            long used = Math.Max(0, vitals.DiskTotal - vitals.DiskFree - clearable);
            ColumnDefinitionCollection columns = Get<Grid>("DriveMap").ColumnDefinitions;
            columns[0].Width = new GridLength(used, GridUnitType.Star);
            columns[1].Width = new GridLength(clearable, GridUnitType.Star);
            columns[2].Width = new GridLength(vitals.DiskFree, GridUnitType.Star);
            columns[1].MinWidth = clearable > 0 ? 9 : 0; // stays visible on a very large drive
            Visibility show = clearable > 0 ? Visibility.Visible : Visibility.Collapsed;
            Get<FrameworkElement>("MapClear").Visibility = Get<FrameworkElement>("KeyClearRow").Visibility = show;
            Text("KeyUsed").Text = Format.Size(used) + " in use on " + vitals.DiskName;
            Text("KeyClear").Text = Format.Size(clearable) + " you can clear";
            Text("KeyFree").Text = Format.Size(vitals.DiskFree) + " free";
            Get<FrameworkElement>("MapUsed").ToolTip = Text("KeyUsed").Text;
            Get<FrameworkElement>("MapClear").ToolTip = Text("KeyClear").Text;
            Get<FrameworkElement>("MapFree").ToolTip = Text("KeyFree").Text;
        }

        void ShowFindings(List<Finding> review)
        {
            Get<FrameworkElement>("FindingsBlock").Visibility = review.Count == 0 ? Visibility.Collapsed : Visibility.Visible;
            // Rows are reused, so a focused button does not vanish every two seconds.
            while (findings.Count > review.Count) findings.RemoveAt(findings.Count - 1);
            while (findings.Count < review.Count) findings.Add(new Row());
            for (int i = 0; i < review.Count; i++)
            {
                Finding f = review[i];
                Row row = findings[i];
                row.Source = f;
                row.Figure = f.Figure;
                row.Urgent = f.Level == Level.Bad;
                row.Name = f.Title;
                row.Detail = f.Detail;
                row.Action = f.Action;
            }
        }

        // ---- Running apps ------------------------------------------------------------------

        void ShowApps(bool forceSort)
        {
            List<RunningApp> top = apps.Take(AppsShown).ToList();
            long total = Math.Max(1, vitals == null ? 1 : vitals.MemoryTotal), largest = Math.Max(1, apps.Select(a => a.Memory).FirstOrDefault());

            // Never move rows under the pointer: a reorder could put a different app's Close button there.
            ItemsControl list = Items("AppList");
            bool busy = !forceSort && (list.IsMouseOver || list.IsKeyboardFocusWithin);
            if (busy)
            {
                var byName = apps.ToDictionary(a => a.ProcessName, StringComparer.OrdinalIgnoreCase);
                foreach (Row row in appRows)
                {
                    RunningApp now;
                    if (byName.TryGetValue(((RunningApp)row.Source).ProcessName, out now)) FillApp(row, now, total, largest);
                    else { row.Allowed = false; row.Detail = "Closed"; row.Value = ""; row.Value2 = ""; row.Share = 0; }
                }
                return;
            }
            while (appRows.Count > top.Count) appRows.RemoveAt(appRows.Count - 1);
            while (appRows.Count < top.Count) appRows.Add(new Row { Action = "Close" });
            for (int i = 0; i < top.Count; i++) FillApp(appRows[i], top[i], total, largest);
        }

        static void FillApp(Row row, RunningApp app, long total, long largest)
        {
            row.Source = app;
            row.Name = app.Name;
            row.Detail = (app.CanClose ? "" : "Part of Windows or protected. ") + app.ProcessName
                         + (app.Pids.Count > 1 ? ", " + app.Pids.Count + " processes" : "");
            row.Share = (double)app.Memory / largest;
            row.Tip = ((double)app.Memory / total).ToString("P1") + " of all memory in this PC";
            row.Value = Format.Size(app.Memory);
            row.Value2 = app.Cpu < 0.0005 ? "0%" : app.Cpu.ToString("P1");
            row.Allowed = app.CanClose;
            Icons.Load(row, app.Path, WindowsGlyph);
        }

        async Task CloseApp(Row row)
        {
            var app = (RunningApp)row.Source;
            string name = app.Name;
            Say("RunningStatus", "Closing " + name + "...");
            int left = await Task.Run(() => ProcessMonitor.Close(app, false, 5000));
            if (left > 0)
            {
                bool force = Ask(name + " is still running. It may be waiting for you to save something, or it may run in the background.\n\nEnd it now? Any unsaved work in it will be lost.");
                if (!force) { Say("RunningStatus", name + " was left open."); return; }
                RunningApp current = apps.FirstOrDefault(a => a.ProcessName.Equals(app.ProcessName, StringComparison.OrdinalIgnoreCase));
                left = current == null ? 0 : await Task.Run(() => ProcessMonitor.Close(current, true, 3000));
            }
            Say("RunningStatus", left == 0
                ? name + " closed. That frees about " + Format.Size(app.Memory) + "."
                : "Windows would not let " + name + " be closed. Try again as administrator.");
            await Sample();
        }

        // ---- Cleanup -----------------------------------------------------------------------

        void BuildCleanRows()
        {
            foreach (CleanTarget t in pc.CleanTargets())
            {
                var row = new Row { Source = t, Name = t.Name, Detail = t.Detail, On = t.OnByDefault, Value = "Scanning..." };
                row.Toggled = delegate { ShowCleanTotal(); };
                string glyph;
                Icons.Load(row, t.IconPath, CleanGlyphs.TryGetValue(t.Id, out glyph) ? glyph : WindowsGlyph);
                cleanRows.Add(row);
                cleanBytes[row] = 0;
            }
            ShowCleanTotal();
        }

        async Task Scan()
        {
            if (scanning || cleaning) return;
            scanning = true;
            Get<Button>("ScanButton").IsEnabled = false;
            Get<Button>("CleanButton").IsEnabled = false;
            Text("CleanTotal").Text = "Scanning...";
            try
            {
                foreach (Row row in cleanRows.ToList())
                {
                    var target = (CleanTarget)row.Source;
                    CleanResult r = await Task.Run(() => pc.ScanTarget(target));
                    row.Allowed = r.Blocked == null;
                    row.Detail = r.Blocked ?? target.Detail;
                    row.Value = r.Files == 0 ? "Nothing" : Format.Size(r.Bytes);
                    cleanBytes[row] = r.Bytes;
                }
                junkBytes = cleanRows.Where(r => ((CleanTarget)r.Source).OnByDefault && r.Allowed).Sum(r => cleanBytes[r]);
                shaderBytes = cleanRows.Where(r => ((CleanTarget)r.Source).Id == "shaders").Sum(r => cleanBytes[r]);
                if (!scanned && !Items("CleanList").IsMouseOver) PutLargestFirst();
                scanned = true;
            }
            finally
            {
                scanning = false;
                Get<Button>("ScanButton").IsEnabled = true;
                ShowCleanTotal();
            }
        }

        /// <summary>Only once, after the first scan. Later the order stays put, so rows don't move while someone is choosing.</summary>
        void PutLargestFirst()
        {
            List<Row> sorted = cleanRows.OrderByDescending(r => cleanBytes[r]).ToList();
            for (int i = 0; i < sorted.Count; i++) cleanRows.Move(cleanRows.IndexOf(sorted[i]), i);
        }

        List<Row> SelectedClean()
        {
            return cleanRows.Where(r => r.On && r.Allowed && cleanBytes[r] > 0).ToList();
        }

        void ShowCleanTotal()
        {
            if (scanning || cleaning) return;
            long bytes = SelectedClean().Sum(r => cleanBytes[r]);
            Text("CleanTotal").Text = bytes == 0 ? "Nothing selected" : Format.Size(bytes) + " selected";
            Get<Button>("CleanButton").IsEnabled = bytes > 0;
        }

        async Task Clean()
        {
            List<Row> chosen = SelectedClean();
            if (chosen.Count == 0 || scanning || cleaning) return;
            string names = string.Join("\n", chosen.Select(r => "  \u2022  " + r.Name + " (" + r.Value + ")").ToArray());
            if (!Ask("Permanently delete these files?\n\n" + names + "\n\nThis can't be undone.")) return;

            cleaning = true;
            Get<Button>("ScanButton").IsEnabled = false;
            Get<Button>("CleanButton").IsEnabled = false;
            long bytes = 0;
            int left = 0;
            var blocked = new List<string>();
            try
            {
                foreach (Row row in chosen)
                {
                    var target = (CleanTarget)row.Source;
                    Text("CleanTotal").Text = "Cleaning " + target.Name.ToLowerInvariant() + "...";
                    CleanResult r = await Task.Run(() => Cleaner.Clean(target, CancellationToken.None));
                    if (r.Blocked != null) blocked.Add(r.Blocked);
                    bytes += r.Bytes;
                    left += r.LeftAlone;
                }
            }
            finally { cleaning = false; }

            Text("CleanStatus").Text = "Freed " + Format.Size(bytes) + "."
                + (left > 0 ? " " + Format.Count(left, "item") + " in use or protected, so left alone." : "")
                + (blocked.Count > 0 ? " " + string.Join(" ", blocked.ToArray()) : "");
            await Scan();
            await Sample();
        }

        // ---- Startup apps ------------------------------------------------------------------

        void LoadStartup()
        {
            startupRows.Clear();
            // Apps that are on come first, and among those the ones using most memory: that is where turning off helps.
            foreach (StartupEntry e in pc.Startup.List().OrderByDescending(e => e.Enabled && e.ExePath != null).ThenByDescending(MemoryOf))
            {
                bool locked = e.ForAllUsers && !elevated;
                string who = e.ExePath == null ? "Program not found, so this entry does nothing" : e.Publisher ?? "Unknown publisher";
                var row = new Row
                {
                    Source = e,
                    Name = e.Name,
                    Detail = who + (locked ? ". Needs administrator rights to change" : ""),
                    Tip = e.Command,
                    On = e.Enabled,
                    Allowed = !locked
                };
                row.Toggled = Later(ToggleStartup);
                Icons.Load(row, e.IconPath, MissingGlyph);
                startupRows.Add(row);
            }
            ShowStartupMemory();
            ShowStartupCount();
        }

        long MemoryOf(StartupEntry e)
        {
            RunningApp app = e.ProcessName == null ? null : apps.FirstOrDefault(a => a.ProcessName.Equals(e.ProcessName, StringComparison.OrdinalIgnoreCase));
            return app == null ? 0 : app.Memory;
        }

        void ShowStartupMemory()
        {
            foreach (Row row in startupRows)
            {
                long memory = MemoryOf((StartupEntry)row.Source);
                row.Value = memory == 0 ? "Not running" : Format.Size(memory);
            }
        }

        /// <summary>Leaves out entries whose program is gone, since nothing starts.</summary>
        int StartupCount()
        {
            return startupRows.Count(r => r.On && ((StartupEntry)r.Source).ExePath != null);
        }

        void ShowStartupCount()
        {
            int n = StartupCount();
            Text("StartupStatus").Text = n == 0 ? "No apps start with Windows" : n == 1 ? "1 app starts with Windows" : n + " apps start with Windows";
        }

        void ToggleStartup(Row row)
        {
            var entry = (StartupEntry)row.Source;
            try { pc.Startup.SetEnabled(entry, row.On); }
            catch (Exception e) { Tell("Windows would not change " + row.Name + ". " + e.Message); }
            row.ShowOn(entry.Enabled);
            ShowStartupCount();
        }

        // ---- Large files -------------------------------------------------------------------

        async Task FindLargeFiles()
        {
            var button = Get<Button>("FindButton");
            if (search != null) { search.Cancel(); return; }

            searched = true;
            search = new CancellationTokenSource();
            CancellationToken token = search.Token;
            button.Content = "Stop";
            TextBlock status = Text("FindStatus");
            status.Text = "Looking through your drives...";
            IProgress<string> progress = new Progress<string>(delegate(string s) { if (search != null) status.Text = s; });
            try
            {
                string[] drives = DriveInfo.GetDrives().Where(d => d.DriveType == DriveType.Fixed && d.IsReady).Select(d => d.Name).ToArray();
                List<LargeFile> files = await Task.Run(() => LargeFileFinder.Find(drives, LargeFileBytes, 100,
                    (seen, dir) => progress.Report(seen.ToString("N0") + " files checked. " + dir), token));
                var rows = new List<Row>();
                foreach (LargeFile f in files)
                {
                    var row = new Row
                    {
                        Source = f,
                        Name = Path.GetFileName(f.FullPath),
                        Detail = Path.GetDirectoryName(f.FullPath),
                        Tip = f.FullPath,
                        Value = Format.Size(f.Size),
                        Value2 = f.Modified.ToShortDateString(),
                        Action = "Show in folder"
                    };
                    Icons.Load(row, f.FullPath, FileGlyph);
                    rows.Add(row);
                }
                Items("FileList").ItemsSource = rows;
                Get<Grid>("FileHead").Visibility = files.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
                search = null;
                status.Text = files.Count == 0 ? "No files over 250 MB."
                    : Format.Count(files.Count, "file") + ", " + Format.Size(files.Sum(f => f.Size)) + " in total.";
            }
            catch (OperationCanceledException) { search = null; status.Text = "Stopped."; }
            finally { search = null; button.Content = "Search again"; }
        }

        // ---- Speed settings ----------------------------------------------------------------

        void LoadSettings()
        {
            planRows.Clear();
            foreach (PowerPlan p in Power.List())
            {
                var row = new Row { Source = p, Name = p.Name, Detail = p.Detail, On = p.Active };
                row.Toggled = Later(ChoosePlan);
                planRows.Add(row);
            }
            tweakRows.Clear();
            foreach (Tweak t in Tweaks.List())
            {
                var row = new Row { Source = t, Name = t.Name, Detail = t.Detail, On = t.Read() };
                row.Toggled = Later(ToggleTweak);
                tweakRows.Add(row);
            }
        }

        void ChoosePlan(Row row)
        {
            if (!row.On) return; // the plan being switched away from
            try { Power.Activate(((PowerPlan)row.Source).Id); }
            catch (Exception e) { Tell("Windows would not switch the power plan. " + e.Message); }
            foreach (PowerPlan p in Power.List())
                foreach (Row r in planRows.Where(r => ((PowerPlan)r.Source).Id == p.Id)) r.ShowOn(p.Active);
        }

        void ToggleTweak(Row row)
        {
            var tweak = (Tweak)row.Source;
            try { tweak.Write(row.On); }
            catch (Exception e) { Tell("Windows would not change that setting. " + e.Message); }
            row.ShowOn(tweak.Read());
        }
    }
}
