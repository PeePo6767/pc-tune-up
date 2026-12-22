using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Sockets;
using System.Threading;
using System.Windows;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Media;
using System.Windows.Threading;
using Microsoft.Win32;

namespace PCTuneUp
{
    /// <summary>
    /// Checks the parts that can do damage. Uses a throwaway folder and a throwaway registry key only:
    /// nothing here touches real temp files or real startup entries, and real settings are only
    /// written back with the value they already have.
    /// </summary>
    static class Tests
    {
        static int failed;

        static void Check(bool ok, string what)
        {
            Console.WriteLine((ok ? "  ok    " : "  FAIL  ") + what);
            if (!ok) failed++;
        }

        [STAThread]
        static int Main(string[] args)
        {
            // The app always runs inside a window loop, which brings async work back to the window. Do the same here.
            SynchronizationContext.SetSynchronizationContext(new DispatcherSynchronizationContext());
            if (args.Length == 2 && args[0] == "--screenshots") return Screenshots.Draw(args[1]);
            string box = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "sandbox-" + Guid.NewGuid().ToString("N"));
            Directory.CreateDirectory(box);
            try
            {
                Cleaning(box);
                SafeRoots(box);
                StartupFlags();
                StartupCommands(box);
                Processes();
                ClosingApps();
                LargeFiles(box);
                Advice();
                Settings();
                StartupSwitch(box);
                NetworkParts(box);
                ProxyChecks();
                ProxyInTheWindow(box);
                CleanupInTheWindow(box);
            }
            finally { Directory.Delete(box, true); }
            Console.WriteLine(failed == 0 ? "All checks passed." : failed + " failed.");
            return failed;
        }

        static string Make(string path, int bytes, int ageDays)
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path));
            File.WriteAllBytes(path, new byte[bytes]);
            DateTime when = DateTime.UtcNow.AddDays(-ageDays);
            File.SetCreationTimeUtc(path, when);
            File.SetLastWriteTimeUtc(path, when);
            return path;
        }

        static void AgeFolder(string path, int days)
        {
            DateTime when = DateTime.UtcNow.AddDays(-days);
            Directory.SetCreationTimeUtc(path, when);
            Directory.SetLastWriteTimeUtc(path, when);
        }

        static void Cleaning(string box)
        {
            Console.WriteLine("Cleaning");
            string junk = Path.Combine(box, "junk"), precious = Path.Combine(box, "precious");
            string old = Make(Path.Combine(junk, "old.tmp"), 1000, 30);
            string nested = Make(Path.Combine(junk, @"a\b\old.tmp"), 2000, 30);
            string readOnly = Make(Path.Combine(junk, "readonly.tmp"), 500, 30);
            File.SetAttributes(readOnly, FileAttributes.ReadOnly);
            string fresh = Make(Path.Combine(junk, "fresh.tmp"), 1000, 1);
            string unpacked = Make(Path.Combine(junk, "unpacked-today.dll"), 1000, 30);
            File.SetCreationTimeUtc(unpacked, DateTime.UtcNow);
            string locked = Make(Path.Combine(junk, "locked.tmp"), 1000, 30);
            string treasure = Make(Path.Combine(precious, "photo.jpg"), 1000, 30);
            string junction = Path.Combine(junk, "link");
            Process.Start(new ProcessStartInfo("cmd.exe", "/c mklink /J \"" + junction + "\" \"" + precious + "\"") { UseShellExecute = false, RedirectStandardOutput = true }).WaitForExit();
            AgeFolder(Path.Combine(junk, @"a\b"), 30);
            AgeFolder(Path.Combine(junk, "a"), 30);

            var target = new CleanTarget { Name = "test" };
            target.Paths.Add(new CleanPath(junk, TimeSpan.FromDays(7)));

            CleanResult scan = Cleaner.Scan(target, CancellationToken.None);
            Check(scan.Files == 4 && scan.Bytes == 4500, "scan counts only old files (" + scan.Files + " files, " + scan.Bytes + " bytes)");
            Check(File.Exists(old) && File.Exists(nested), "scan deletes nothing");
            Check(Directory.Exists(junction), "the junction for this test exists");

            CleanResult clean;
            using (File.Open(locked, FileMode.Open, FileAccess.Read, FileShare.None))
                clean = Cleaner.Clean(target, CancellationToken.None);
            Check(!File.Exists(old) && !File.Exists(nested), "old files are removed, including nested ones");
            Check(!File.Exists(readOnly), "old read-only files are removed");
            Check(File.Exists(fresh), "a recent file is kept");
            Check(File.Exists(unpacked), "a file unpacked today with an old modified date is kept");
            Check(File.Exists(locked) && clean.LeftAlone == 1, "a file in use is skipped and reported");
            Check(clean.Files == 3 && clean.Bytes == 3500, "freed space counts only what was really deleted");
            Check(File.Exists(treasure), "files behind a junction are never touched");
            Check(Directory.Exists(junk), "the cleaned folder itself stays");

            var busy = new CleanTarget { Name = "busy", BlockedByProcess = Process.GetCurrentProcess().ProcessName, BlockedByName = "Test" };
            string cache = Make(Path.Combine(box, @"cache\data"), 100, 30);
            busy.Paths.Add(new CleanPath(Path.Combine(box, "cache"), TimeSpan.Zero));
            CleanResult blocked = Cleaner.Clean(busy, CancellationToken.None);
            Check(blocked.Blocked != null && File.Exists(cache), "a browser cache is not touched while the browser is open");
            Directory.Delete(junction);
        }

        static void SafeRoots(string box)
        {
            Console.WriteLine("Folders the cleaner must refuse");
            string profile = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
            string[] refuse =
            {
                @"C:\", "", null, profile, Path.GetDirectoryName(profile),
                Environment.GetFolderPath(Environment.SpecialFolder.Windows),
                Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments),
                Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory),
                Path.Combine(profile, "Downloads"), Path.Combine(profile, "does-not-exist"), @"\\server\share"
            };
            foreach (string path in refuse) Check(!Cleaner.IsSafeRoot(path), "refuses " + (path == null ? "null" : path.Length == 0 ? "an empty path" : path));
            Check(Cleaner.IsSafeRoot(Path.GetTempPath()), "accepts the real temp folder");
            foreach (CleanTarget t in Cleaner.BuildTargets())
                foreach (CleanPath p in t.Paths.Where(p => Directory.Exists(p.Root)))
                    Check(Cleaner.IsSafeRoot(p.Root), "accepts " + t.Id + ": " + p.Root.Replace(profile, "~"));
        }

        static void StartupFlags()
        {
            Console.WriteLine("Startup on/off");
            const string root = @"Software\PCTuneUpTest";
            try
            {
                using (RegistryKey run = Registry.CurrentUser.CreateSubKey(root + @"\Run")) run.SetValue("Demo", "\"C:\\Windows\\System32\\notepad.exe\" /x");
                var manager = new StartupManager(root, true);
                StartupEntry e = manager.List().Single();
                Check(e.Enabled, "an entry with no flag counts as on");
                manager.SetEnabled(e, false);
                Check(!manager.List().Single().Enabled, "switching off sticks");
                byte[] flag = (byte[])Registry.CurrentUser.OpenSubKey(root + @"\Explorer\StartupApproved\Run").GetValue("Demo");
                Check(flag.Length == 12 && flag[0] == 3 && BitConverter.ToInt64(flag, 4) > 0, "the flag has the format Task Manager writes");
                manager.SetEnabled(e, true);
                Check(manager.List().Single().Enabled, "switching back on works");
                Check(Registry.CurrentUser.OpenSubKey(root + @"\Run").GetValue("Demo") != null, "the startup entry itself is never removed");
            }
            finally { Registry.CurrentUser.DeleteSubKeyTree(root, false); }
        }

        static void StartupCommands(string box)
        {
            Console.WriteLine("Startup command lines");
            string exe = Make(Path.Combine(box, @"My App\app.exe"), 10, 0);
            Check(StartupManager.ParseExe("\"" + exe + "\" --hidden") == exe, "quoted path with arguments");
            Check(StartupManager.ParseExe(exe + " --hidden") == exe, "unquoted path with spaces");
            Check(StartupManager.ParseExe(@"%WINDIR%\System32\notepad.exe") != null, "environment variables");
            Check(StartupManager.ParseExe("rundll32.exe shell32.dll,Something") != null, "bare program name");
            Check(StartupManager.ParseExe("\"C:\\gone\\app.exe\"") == null, "missing program is reported as missing");
        }

        static void Processes()
        {
            Console.WriteLine("Process list");
            var monitor = new ProcessMonitor();
            monitor.Read();
            Thread.Sleep(500);
            List<RunningApp> apps = monitor.Read();
            int mine = Process.GetCurrentProcess().Id;
            Check(apps.Count > 20, "finds running programs (" + apps.Count + ")");
            Check(apps.Single(a => a.Pids.Contains(mine)).CanClose == false, "never offers to close itself");
            foreach (string name in new[] { "explorer", "svchost", "csrss", "lsass", "dwm", "winlogon", "services", "System" })
            {
                RunningApp app = apps.FirstOrDefault(a => a.ProcessName.Equals(name, StringComparison.OrdinalIgnoreCase));
                Check(app == null || !app.CanClose, "never offers to close " + name);
            }
            double cpu = apps.Sum(a => a.Cpu);
            Check(cpu >= 0 && cpu <= 1.05, "processor shares add up to 100% or less (" + cpu.ToString("P0") + ")");
            long total = Vitals.Read().MemoryTotal, used = apps.Sum(a => a.Memory);
            Check(used > 0 && used < total, "memory adds up to less than installed (" + Format.Size(used) + " of " + Format.Size(total) + ")");
        }

        static void ClosingApps()
        {
            Console.WriteLine("Closing an app");
            // A second copy of a console program that this test owns, renamed so the group holds nothing else.
            string copy = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "pctuneup-dummy.exe");
            File.Copy(Path.Combine(Environment.SystemDirectory, "ping.exe"), copy, true);
            using (Process p = Process.Start(new ProcessStartInfo(copy, "-n 60 127.0.0.1") { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true }))
            {
                Thread.Sleep(300);
                RunningApp app = new ProcessMonitor().Read().Single(a => a.ProcessName == "pctuneup-dummy");
                Check(app.CanClose, "an ordinary program can be closed");
                Check(ProcessMonitor.Close(app, false, 500) == 1 && !p.HasExited, "a polite close never kills a program that ignores it");
                var wrongName = new RunningApp { ProcessName = "something-else" };
                wrongName.Pids.Add(p.Id);
                Check(ProcessMonitor.Close(wrongName, true, 200) == 0 && !p.HasExited, "a reused process id is not killed by mistake");
                Check(ProcessMonitor.Close(app, true, 3000) == 0 && p.HasExited, "force close ends it");
            }
            // Windows can hold a program file for a moment after it ends.
            for (int i = 0; File.Exists(copy) && i < 50; i++)
            {
                try { File.Delete(copy); }
                catch (UnauthorizedAccessException) { Thread.Sleep(100); }
            }
        }

        static void LargeFiles(string box)
        {
            Console.WriteLine("Large files");
            string dir = Path.Combine(box, "large");
            Make(Path.Combine(dir, "small.bin"), 1000, 1);
            Make(Path.Combine(dir, "big.bin"), 300000, 1);
            Make(Path.Combine(dir, @"sub\bigger.bin"), 500000, 1);
            List<LargeFile> found = LargeFileFinder.Find(new[] { dir }, 200000, 10, null, CancellationToken.None);
            Check(found.Count == 2 && found[0].FullPath.EndsWith("bigger.bin"), "finds big files, largest first");
        }

        static void Settings()
        {
            Console.WriteLine("Speed settings");
            foreach (Tweak t in Tweaks.List())
            {
                bool before = t.Read();
                t.Write(before);
                Check(t.Read() == before, t.Name + " can be read and written");
            }
            PowerPlan active = Power.List().Single(p => p.Active);
            Power.Activate(active.Id);
            Check(Power.List().Single(p => p.Active).Id == active.Id, "power plan can be read and set (" + active.Name + ")");
        }

        /// <summary>Flips a switch in the real window, wired to the throwaway registry key.</summary>
        static void StartupSwitch(string box)
        {
            Console.WriteLine("The switch on the Startup page");
            const string root = @"Software\PCTuneUpTest";
            try
            {
                using (RegistryKey run = Registry.CurrentUser.CreateSubKey(root + @"\Run")) run.SetValue("Demo", "notepad.exe");
                var manager = new StartupManager(root, true);
                var view = NewView(manager, new WindowsProxy(TestConnection), new ProxyStore(Path.Combine(box, "none.txt")));
                ShowHidden(view);
                view.Go("Startup");
                Pump();
                CheckBox toggle = Descendants((DependencyObject)view.Window.FindName("StartupList")).OfType<CheckBox>().Single();
                Check(toggle.IsChecked == true, "starts on");
                toggle.RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent)); // a click alone must not change anything twice
                ((IToggleProvider)new CheckBoxAutomationPeer(toggle).GetPattern(PatternInterface.Toggle)).Toggle();
                Pump();
                Check(!manager.List().Single().Enabled && toggle.IsChecked == false, "switching it off changes Windows, also from a screen reader");
                toggle.IsChecked = true;
                Pump();
                Check(manager.List().Single().Enabled, "switching it back on changes Windows");
                view.Window.Close();
            }
            finally { Registry.CurrentUser.DeleteSubKeyTree(root, false); }
        }

        static MainView NewView(StartupManager startup, WindowsProxy proxy, ProxyStore proxies)
        {
            Services s = Services.Real();
            s.Startup = startup;
            s.Proxy = proxy;
            s.Proxies = proxies;
            s.CleanTargets = () => new List<CleanTarget>(); // the real ones are never within reach of a test click
            return new MainView(false, s);
        }

        /// <summary>The whole cleanup, from tick box to deleted file, on dummy files.</summary>
        static void CleanupInTheWindow(string box)
        {
            Console.WriteLine("The Cleanup page");
            string junk = Make(Path.Combine(box, @"ui\junk\a.tmp"), 3000, 30), keep = Make(Path.Combine(box, @"ui\keep\b.tmp"), 5000, 30);
            var ticked = new CleanTarget { Id = "a", Name = "Ticked", OnByDefault = true };
            ticked.Paths.Add(new CleanPath(Path.GetDirectoryName(junk), TimeSpan.Zero));
            var unticked = new CleanTarget { Id = "b", Name = "Unticked" };
            unticked.Paths.Add(new CleanPath(Path.GetDirectoryName(keep), TimeSpan.Zero));
            Services s = Services.Real();
            s.Startup = new StartupManager(@"Software\PCTuneUpTest", true);
            s.CleanTargets = () => new List<CleanTarget> { ticked, unticked };
            var view = new MainView(false, s);
            string asked = null;
            bool answer = false;
            view.Ask = delegate(string question) { asked = question; return answer; };
            ShowHidden(view);
            var button = view.Get<Button>("CleanButton");
            Wait(() => button.IsEnabled);
            Check(view.Text("CleanTotal").Text == "3 KB selected", "only ticked items count (" + view.Text("CleanTotal").Text + ")");
            Check(((Row)view.Items("CleanList").Items[0]).Name == "Unticked", "the largest item is listed first");
            Click(view, "CleanButton");
            Check(asked != null && asked.Contains("Ticked (3 KB)") && !asked.Contains("Unticked") && File.Exists(junk), "answering No deletes nothing");
            answer = true;
            Click(view, "CleanButton");
            Wait(() => view.Text("CleanStatus").Text.Length > 0);
            Check(!File.Exists(junk) && File.Exists(keep), "answering Yes deletes only what was ticked");
            Check(view.Text("CleanStatus").Text == "Freed 3 KB.", "and says what was freed");
            view.Window.Close();
        }

        internal static void ShowHidden(MainView view)
        {
            view.Window.WindowStartupLocation = WindowStartupLocation.Manual;
            view.Window.Left = -20000;
            view.Window.ShowInTaskbar = false;
            view.Window.ShowActivated = false;
            view.Window.Show();
        }

        // Windows keeps proxy settings per connection name. Nothing uses this one, so the real proxy never changes.
        const string TestConnection = "PCTuneUpTest";

        static void ForgetTestConnection()
        {
            using (RegistryKey key = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Internet Settings\Connections", true))
                if (key != null) key.DeleteValue(TestConnection, false);
        }

        static string Describe(ProxyState s)
        {
            return string.Join("|", s.On, s.Server, s.Skip, s.ScriptOn, s.ScriptUrl, s.AutoDetect);
        }

        static void NetworkParts(string box)
        {
            Console.WriteLine("Network");
            string error;
            Check(ProxyStore.ParseAddress(" http://10.0.0.5:8080/ ", out error) == "10.0.0.5:8080", "accepts a pasted proxy link");
            Check(ProxyStore.ParseAddress("proxy.example.com:3128", out error) == "proxy.example.com:3128", "accepts a host name");
            foreach (string bad in new[] { "", "10.0.0.5", "10.0.0.5:0", "10.0.0.5:99999", "10.0.0.5:abc", "bad host:80", "socks5://1.2.3.4:1080", "user:pass@1.2.3.4:80", "1.2.3.4:80:user:pass" })
                Check(ProxyStore.ParseAddress(bad, out error) == null && error != null, "explains what is wrong with '" + bad + "'");

            string file = Path.Combine(box, @"store\proxies.txt");
            var store = new ProxyStore(file);
            store.Items.Add(new SavedProxy { Address = "10.0.0.5:8080", Name = "Home\tserver" });
            store.Save();
            Check(new ProxyStore(file).Items.Single().Name == "Home server", "the proxy list survives a restart");

            Connection c = Connection.Read();
            Check(c != null && c.Index > 0 && c.Address != null, "finds the active connection");
            if (c != null)
            {
                var servers = c.DnsIsAutomatic ? "automatic" : string.Join(", ", c.ManualDns);
                Check(DnsChoice.Presets().Count(p => p.Matches(c.ManualDns)) <= 1, "recognises the current DNS setting (" + servers + ")");
            }
            Check(Dns.Measure("1.1.1.1") > 0, "times a working DNS server");
            Check(Dns.Measure("127.0.0.77") < 0, "reports a DNS server that does not answer");

            DnsChoice cf = DnsChoice.Presets()[1];
            List<string> set = Dns.Commands(12, 0, cf.V4, cf.V6);
            Check(set.Count == 2 && set[0] == "interface ipv4 set dnsservers name=12 source=static address=1.1.1.1 validate=no"
                  && set[1] == "interface ipv4 add dnsservers name=12 address=1.0.0.1 index=2 validate=no", "DNS change leaves IPv6 alone when it is not in use");
            Check(Dns.Commands(12, 12, new string[0], new string[0]).All(s => s.EndsWith("source=dhcp")), "automatic undoes both kinds of address");
            Check(Dns.RunFromArguments(new[] { "--set-dns", "12", "0", "1.1.1.1&calc", "auto" }) == 2, "the administrator step refuses anything that is not an address");
            Check(Dns.RunFromArguments(new[] { "--set-dns", "x", "0", "auto", "auto" }) == 2, "and anything that is not an adapter number");
        }

        /// <summary>A small stand-in proxy on this PC. Mode: "ok" forwards, "407" wants a sign-in, "junk" is not a proxy.</summary>
        static TcpListener StartProxy(string mode)
        {
            var listener = new TcpListener(IPAddress.Loopback, 0);
            listener.Start();
            var thread = new Thread(delegate()
            {
                try
                {
                    while (true)
                    {
                        TcpClient client = listener.AcceptTcpClient();
                        ThreadPool.QueueUserWorkItem(delegate { try { Serve(client, mode); } catch (Exception) { } finally { client.Close(); } });
                    }
                }
                catch (SocketException) { } // stopped
            });
            thread.IsBackground = true;
            thread.Start();
            return listener;
        }

        static void Serve(TcpClient client, string mode)
        {
            NetworkStream stream = client.GetStream();
            var head = new System.Text.StringBuilder();
            while (!head.ToString().EndsWith("\r\n\r\n")) head.Append((char)stream.ReadByte());
            string reply = mode == "407" ? "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                : mode == "junk" ? "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n" : "HTTP/1.1 200 OK\r\n\r\n";
            byte[] bytes = System.Text.Encoding.ASCII.GetBytes(reply);
            if (mode != "ok") { stream.Write(bytes, 0, bytes.Length); return; }
            string[] target = head.ToString().Split(' ')[1].Split(':');
            using (var server = new TcpClient(target[0], int.Parse(target[1])))
            {
                stream.Write(bytes, 0, bytes.Length);
                NetworkStream far = server.GetStream();
                var up = System.Threading.Tasks.Task.Run(() => stream.CopyTo(far));
                far.CopyTo(stream);
            }
        }

        static string AddressOf(TcpListener l) { return "127.0.0.1:" + ((IPEndPoint)l.LocalEndpoint).Port; }

        static void ProxyChecks()
        {
            Console.WriteLine("Testing proxies");
            TcpListener good = StartProxy("ok"), locked = StartProxy("407"), junk = StartProxy("junk"), gone = StartProxy("ok");
            string goneAddress = AddressOf(gone);
            gone.Stop();
            ProxyResult r = ProxyTester.Test(AddressOf(good), 8000);
            Check(r.Works && r.Message.StartsWith("Works"), "a working proxy: " + r.Message);
            r = ProxyTester.Test(AddressOf(locked), 8000);
            Check(r.Works && r.Message.Contains("sign-in"), "a proxy with a password: " + r.Message);
            r = ProxyTester.Test(AddressOf(junk), 8000);
            Check(!r.Works, "a server that is not a proxy: " + r.Message);
            r = ProxyTester.Test(goneAddress, 8000);
            Check(!r.Works && r.Message == "No answer", "a proxy that is down: " + r.Message);
            good.Stop(); locked.Stop(); junk.Stop();
        }

        /// <summary>Uses the real page, but on the made-up connection.</summary>
        static void ProxyInTheWindow(string box)
        {
            Console.WriteLine("The proxy section on the Network page");
            ProxyState realState = new WindowsProxy(null).Read();
            string real = Describe(realState);
            TcpListener good = StartProxy("ok");
            try
            {
                var proxy = new WindowsProxy(TestConnection);
                var original = new ProxyState { Skip = "*.corp.example", ScriptUrl = "http://corp/x.pac", AutoDetect = true };
                proxy.Write(original);
                Check(Describe(proxy.Read()) == Describe(original), "settings are written and read back unchanged");

                string file = Path.Combine(box, "window-proxies.txt");
                var view = NewView(new StartupManager(@"Software\PCTuneUpTest", true), proxy, new ProxyStore(file));
                string asked = null;
                view.Ask = delegate(string question) { asked = question; return false; };
                ShowHidden(view);
                view.Go("Network");
                Wait(() => view.Text("ProxyState").Text.Length > 0);

                Type(view, "ProxyAddress", "socks5://1.2.3.4:1080");
                Click(view, "ProxyAddButton");
                Check(view.Text("ProxyError").IsVisible && new ProxyStore(file).Items.Count == 0, "a bad address is explained, not saved");
                Type(view, "ProxyAddress", AddressOf(good));
                Type(view, "ProxyName", "Good");
                Click(view, "ProxyAddButton");
                Type(view, "ProxyAddress", "127.0.0.1:9");
                Type(view, "ProxyName", "Dead");
                Click(view, "ProxyAddButton");
                Check(!view.Text("ProxyError").IsVisible && new ProxyStore(file).Items.Count == 2, "good addresses are saved");

                Switch(view, "Dead").IsChecked = true;
                Wait(() => asked != null);
                Pump();
                Check(asked != null && !proxy.Read().On && Switch(view, "Dead").IsChecked == false, "a dead proxy brings a warning, and No leaves the proxy off");

                asked = null;
                Switch(view, "Good").IsChecked = true;
                Wait(() => proxy.Read().On);
                ProxyState now = proxy.Read();
                Check(asked == null && now.On && now.Server == AddressOf(good), "a working proxy turns on without questions");
                Check(now.Skip == "*.corp.example;<local>" && now.ScriptUrl == original.ScriptUrl && now.AutoDetect, "other proxy settings are kept");
                Check(view.Text("ProxyState").Text.Contains("Good"), "the page says which proxy is in use");

                Type(view, "ProxySkip", "192.168.*, *.lan");
                Click(view, "ProxySkipButton");
                Check(proxy.Read().Skip == "192.168.*;*.lan;<local>", "the skip list is saved");

                Switch(view, "Good").IsChecked = false;
                Wait(() => !proxy.Read().On);
                Check(!proxy.Read().On, "turning it off goes back to a direct connection");
                view.Window.Close();
            }
            finally { good.Stop(); ForgetTestConnection(); }
            bool untouched = Describe(new WindowsProxy(null).Read()) == real;
            if (!untouched) new WindowsProxy(null).Write(realState);
            Check(untouched, "the real proxy setting never changed");
        }

        static CheckBox Switch(MainView view, string name)
        {
            Pump();
            return Descendants(view.Items("ProxyList")).OfType<CheckBox>().Single(b => ((Row)b.DataContext).Name == name);
        }

        static void Type(MainView view, string box, string text) { view.Get<TextBox>(box).Text = text; }

        static void Click(MainView view, string button)
        {
            view.Get<Button>(button).RaiseEvent(new RoutedEventArgs(ButtonBase.ClickEvent));
            Pump();
        }

        static void Wait(Func<bool> done)
        {
            var clock = Stopwatch.StartNew();
            while (!done() && clock.ElapsedMilliseconds < 20000) { Pump(); Thread.Sleep(20); }
            Pump();
        }

        internal static void Pump()
        {
            Dispatcher.CurrentDispatcher.Invoke(DispatcherPriority.ApplicationIdle, new Action(delegate { }));
        }

        static IEnumerable<DependencyObject> Descendants(DependencyObject parent)
        {
            for (int i = 0; i < VisualTreeHelper.GetChildrenCount(parent); i++)
            {
                DependencyObject child = VisualTreeHelper.GetChild(parent, i);
                yield return child;
                foreach (DependencyObject below in Descendants(child)) yield return below;
            }
        }

        static void Advice()
        {
            Console.WriteLine("Advice");
            const long GB = 1L << 30;
            var healthy = new Vitals { MemoryTotal = 32 * GB, MemoryAvailable = 16 * GB, DiskTotal = 1000 * GB, DiskFree = 500 * GB, DiskName = "C:", Uptime = TimeSpan.FromDays(1) };
            var none = new List<RunningApp>();
            Check(Advisor.Review(healthy, none, 5).Count == 0, "a healthy PC gets no advice");
            Check(Advisor.Summarize(Advisor.Review(healthy, none, 5), 0, 0).Title.Contains("good shape"), "and is told so");
            var struggling = new Vitals { MemoryTotal = 32 * GB, MemoryAvailable = 1 * GB, DiskTotal = 1000 * GB, DiskFree = 100 * GB, DiskName = "C:", Uptime = TimeSpan.FromDays(12) };
            List<Finding> all = Advisor.Review(struggling, none, 18);
            Check(all.Count == 4 && all[0].Level == Level.Bad && all[0].Page == "Running", "a struggling PC gets all four, worst first");
            var big = new List<RunningApp> { new RunningApp { Name = "Game", CanClose = true, Memory = 25 * GB } };
            var small = new List<RunningApp> { new RunningApp { Name = "Notes", CanClose = true, Memory = 2 * GB } };
            Check(Advisor.Review(struggling, big, 0)[0].Detail.Contains("Game"), "names the app when an app is using the memory");
            Check(!Advisor.Review(struggling, small, 0)[0].Detail.Contains("Notes"), "does not blame a small app for memory it isn't using");
            Headline h = Advisor.Summarize(all, 4 * GB, 96 * GB);
            Check(h.OffersCleanup && h.Title.EndsWith("100.0 GB") && h.Detail.Contains("96.0 GB"), "leads with the space that can be freed");
            Check(!Advisor.Summarize(all, GB / 2, 0).OffersCleanup, "does not make a fuss about a little junk");
        }
    }
}
