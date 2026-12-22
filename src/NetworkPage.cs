using System;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.Diagnostics;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;

namespace PCTuneUp
{
    /// <summary>The Network page: connection figures, DNS servers, proxies and quick fixes.</summary>
    public class NetworkPage
    {
        const string LocalAddresses = "<local>";
        const string PingTarget = "1.1.1.1";
        const int ProxyTimeoutMs = 8000;

        readonly MainView view;
        readonly WindowsProxy proxy;
        readonly ProxyStore store;
        readonly ObservableCollection<Row> dnsRows = new ObservableCollection<Row>();
        readonly ObservableCollection<Row> proxyRows = new ObservableCollection<Row>();
        readonly ObservableCollection<Row> optionRows = new ObservableCollection<Row>();
        readonly Stopwatch clock = new Stopwatch();
        readonly HistoryChart downChart, upChart, pingChart;
        string downHover, upHover, pingHover, pingDetail = "To the internet";

        Connection link;
        DnsChoice custom;
        long lastReceived, lastSent;
        bool sampling, busy;

        public NetworkPage(MainView view, WindowsProxy proxy, ProxyStore store)
        {
            this.view = view;
            this.proxy = proxy;
            this.store = store;
            Func<double, string> speed = v => Speed((long)v);
            downChart = view.AddChart("DownChart", 0, 1e6, speed, s => { downHover = s; ShowHover(); });
            upChart = view.AddChart("UpChart", 0, 1e6, speed, s => { upHover = s; ShowHover(); });
            pingChart = view.AddChart("PingChart", 0, 50, v => v.ToString("0") + " ms", s => { pingHover = s; ShowHover(); });
            view.Items("DnsList").ItemsSource = dnsRows;
            view.Items("ProxyList").ItemsSource = proxyRows;
            view.Items("ProxyOptionList").ItemsSource = optionRows;

            view.OnRowButton("ProxyList", async delegate(Row row, string action)
            {
                if (action == "Remove") Remove(row);
                else await Test(row);
            });
            view.Get<Button>("DnsTestButton").Click += async delegate { await TestDns(); };
            view.Get<Button>("ProxyAddButton").Click += delegate { Add(); };
            view.Get<TextBox>("ProxyAddress").KeyDown += AddOnEnter;
            view.Get<TextBox>("ProxyName").KeyDown += AddOnEnter;
            view.Get<Button>("ProxySkipButton").Click += delegate { SaveSkip(); };
            view.Get<Button>("FlushButton").Click += delegate
            {
                view.Say("FixStatus", Dns.Flush() ? "DNS cache cleared. Reload the page that wasn't working." : "Windows would not clear the DNS cache.");
            };
            view.Get<Button>("SharingButton").Click += delegate { view.Open("ms-settings:delivery-optimization", null); };
            view.Get<Button>("NetResetButton").Click += delegate { view.Open("ms-settings:network-status", null); };
        }

        public async Task Open()
        {
            link = await Task.Run(() => Connection.Read());
            clock.Reset();
            ShowHover();
            ShowConnection();
            ShowDns();
            ShowProxies();
            await Sample();
        }

        // ---- Connection --------------------------------------------------------------------

        void ShowHover()
        {
            view.Text("NetDownSub").Text = downHover ?? "All apps together";
            view.Text("NetUpSub").Text = upHover ?? "All apps together";
            view.Text("NetPingSub").Text = pingHover ?? pingDetail;
        }

        void ShowConnection()
        {
            view.Text("NetTitle").Text = link == null ? "You're offline" : "Connected by " + (link.Kind == "Connection" ? link.Name : link.Kind);
            view.Text("NetSub").Text = link == null
                ? "Check your cable or Wi-Fi, then open this page again."
                : "Link speed " + Speed(link.LinkSpeed) + ". This PC is " + link.Address + (link.Router == null ? "." : " and the router is " + link.Router + ".");
        }

        /// <summary>Called every two seconds, but only while the page is open.</summary>
        public async Task Sample()
        {
            if (sampling || link == null) return;
            sampling = true;
            try
            {
                Connection now = link;
                long received = 0, sent = 0, internet = -1, router = -1;
                await Task.Run(delegate
                {
                    now.ReadTraffic(out received, out sent);
                    internet = Connection.PingOnce(PingTarget);
                    if (now.Router != null) router = Connection.PingOnce(now.Router);
                });
                double seconds = clock.Elapsed.TotalSeconds;
                bool first = !clock.IsRunning;
                clock.Restart();
                if (!first)
                {
                    double down = Math.Max(0, received - lastReceived) * 8 / seconds, up = Math.Max(0, sent - lastSent) * 8 / seconds;
                    downChart.Add(down);
                    upChart.Add(up);
                    view.Text("NetDown").Text = Speed((long)down);
                    view.Text("NetUp").Text = Speed((long)up);
                }
                pingChart.Add(internet < 0 ? double.NaN : internet);
                lastReceived = received;
                lastSent = sent;
                view.Text("NetPing").Text = internet < 0 ? "No answer" : internet + " ms";
                pingDetail = router < 0 ? "To the internet" : "Router: " + (router < 1 ? "under 1" : router.ToString()) + " ms";
                ShowHover();
            }
            catch (System.Net.NetworkInformation.NetworkInformationException) { link = null; ShowConnection(); }
            finally { sampling = false; }
        }

        public static string Speed(long bitsPerSecond)
        {
            double mbps = bitsPerSecond / 1e6;
            if (mbps >= 1000) return (mbps / 1000).ToString("0.#") + " Gbps";
            return (mbps >= 10 || mbps < 0.05 ? mbps.ToString("0") : mbps.ToString("0.0")) + " Mbps";
        }

        // ---- DNS ---------------------------------------------------------------------------

        void ShowDns()
        {
            List<DnsChoice> choices = DnsChoice.Presets();
            if (link != null && !choices.Any(c => c.Matches(link.ManualDns)))
                custom = new DnsChoice { Name = "Your own servers", Detail = string.Join(" and ", link.ManualDns), V4 = link.ManualDns };
            if (custom != null) choices.Add(custom); // stays listed, so it can be chosen again after a change

            if (dnsRows.Count != choices.Count)
            {
                dnsRows.Clear();
                foreach (DnsChoice c in choices)
                {
                    var row = new Row { Source = c, Name = c.Name, Detail = c.Detail };
                    row.Toggled = view.Later(async r => await ChooseDns(r));
                    dnsRows.Add(row);
                }
            }
            foreach (Row row in dnsRows)
            {
                row.Allowed = link != null;
                row.ShowOn(link != null && ((DnsChoice)row.Source).Matches(link.ManualDns));
            }
            view.Get<Button>("DnsTestButton").IsEnabled = link != null;
        }

        string ServerFor(DnsChoice choice)
        {
            return choice.IsAutomatic ? link.RouterDns.FirstOrDefault() ?? link.Router : choice.V4[0];
        }

        async Task TestDns()
        {
            if (busy || link == null) return;
            busy = true;
            view.Get<Button>("DnsTestButton").IsEnabled = false;
            view.Say("DnsStatus", "Testing. This takes a few seconds...");
            try
            {
                Row fastest = null;
                var times = new Dictionary<Row, double>();
                foreach (Row row in dnsRows) row.Share = 0;
                double best = double.MaxValue;
                foreach (Row row in dnsRows)
                {
                    row.Value = "Testing...";
                    string server = ServerFor((DnsChoice)row.Source);
                    double ms = server == null ? -1 : await Task.Run(() => Dns.Measure(server));
                    row.Value = ms < 0 ? "No answer" : ms < 10 ? ms.ToString("0.0") + " ms" : ms.ToString("0") + " ms";
                    if (ms >= 0) times[row] = ms;
                    if (ms >= 0 && ms < best) { best = ms; fastest = row; }
                }
                foreach (var pair in times) pair.Key.Share = pair.Value / times.Values.Max();
                view.Say("DnsStatus", fastest == null ? "No server answered. Your network may block outside DNS servers."
                    : fastest.Name + " answered fastest just now." + (fastest.On ? " You already use it." : " Differences of a few milliseconds are not noticeable."));
            }
            finally
            {
                busy = false;
                view.Get<Button>("DnsTestButton").IsEnabled = true;
            }
        }

        async Task ChooseDns(Row row)
        {
            if (!row.On) return; // the choice being switched away from
            if (busy || link == null) { ShowDns(); return; }
            busy = true;
            var choice = (DnsChoice)row.Source;
            string before = dnsRows.Where(r => ((DnsChoice)r.Source).Matches(link.ManualDns)).Select(r => r.Name).FirstOrDefault();
            string server = ServerFor(choice);
            Connection now = link;
            try
            {
                view.Say("DnsStatus", "Checking that " + choice.Name + " answers...");
                double ms = server == null ? -1 : await Task.Run(() => Dns.Measure(server));
                if (ms < 0 && !view.Ask(choice.Name + " did not answer from this network. If you switch to it, websites may stop loading.\n\nSwitch anyway?"))
                {
                    view.Say("DnsStatus", "DNS was not changed.");
                    return;
                }
                bool done = await Task.Run(() => Dns.Apply(now, choice));
                link = await Task.Run(() => Connection.Read());
                view.Say("DnsStatus", !done ? "DNS was not changed."
                    : link != null && choice.Matches(link.ManualDns) ? "Now using " + choice.Name + "." + (before == null ? "" : " Before: " + before + ".")
                    : "Windows did not keep the change.");
            }
            catch (Exception e) { view.Say("DnsStatus", "DNS was not changed. " + e.Message); }
            finally
            {
                busy = false;
                ShowDns();
            }
        }

        // ---- Proxy -------------------------------------------------------------------------

        void ShowProxies()
        {
            ProxyState state = proxy.Read();
            var wanted = store.Items.ToList();
            // A proxy set by another program shows up too. An unexpected one here is worth knowing about.
            if (state.Server.Length > 0 && !store.Contains(state.Server))
                wanted.Add(new SavedProxy { Name = "Set outside this app", Address = state.Server });

            foreach (Row gone in proxyRows.Where(r => !wanted.Any(p => p.Address == ((SavedProxy)r.Source).Address)).ToList()) proxyRows.Remove(gone);
            foreach (SavedProxy p in wanted.Where(p => !proxyRows.Any(r => ((SavedProxy)r.Source).Address == p.Address)))
            {
                var row = new Row { Source = p, Name = string.IsNullOrWhiteSpace(p.Name) ? p.Address : p.Name, Detail = p.Address };
                row.Toggled = view.Later(async r => await Use(r));
                proxyRows.Add(row);
            }
            foreach (Row row in proxyRows)
                row.ShowOn(state.On && ((SavedProxy)row.Source).Address.Equals(state.Server, StringComparison.OrdinalIgnoreCase));

            Row active = proxyRows.FirstOrDefault(r => r.On);
            view.Text("ProxyState").Text = active != null ? "Web traffic goes through " + active.Name + "."
                : state.ScriptOn ? "A setup script decides which proxy to use."
                : "No proxy in use. This PC connects directly.";

            optionRows.Clear();
            AddOption("Detect proxy settings automatically", "Windows default. Used by some work and school networks.", state.AutoDetect, (s, on) => s.AutoDetect = on);
            if (state.ScriptUrl.Length > 0)
                AddOption("Use the setup script", state.ScriptUrl, state.ScriptOn, (s, on) => s.ScriptOn = on);

            string skip = string.Join("; ", SplitSkip(state.Skip).Where(s => s != LocalAddresses).ToArray());
            var box = view.Get<TextBox>("ProxySkip");
            if (!box.IsKeyboardFocused) box.Text = skip;
        }

        void AddOption(string name, string detail, bool on, Action<ProxyState, bool> change)
        {
            var row = new Row { Name = name, Detail = detail, On = on };
            row.Toggled = view.Later(r => Change(s => change(s, r.On)));
            optionRows.Add(row);
        }

        static string[] SplitSkip(string text)
        {
            return (text ?? "").Split(new[] { ';', ',', ' ', '\t' }, StringSplitOptions.RemoveEmptyEntries).Distinct().ToArray();
        }

        /// <summary>Reads the current settings, changes one thing and writes them back, so nothing else is lost.</summary>
        bool Change(Action<ProxyState> edit)
        {
            bool ok = true;
            try
            {
                ProxyState state = proxy.Read();
                edit(state);
                proxy.Write(state);
            }
            catch (Exception e) { ok = false; view.Tell("Windows would not change the proxy. " + e.Message); }
            ShowProxies();
            return ok;
        }

        async Task Use(Row row)
        {
            var p = (SavedProxy)row.Source;
            if (!row.On)
            {
                Change(s => s.On = false);
                return;
            }
            ProxyResult result = await Test(row);
            if (result != null && !result.Works
                && !view.Ask(row.Name + ": " + result.Message.ToLowerInvariant() + ".\n\nIf you turn it on, websites may stop loading. Turn it on anyway?"))
            {
                ShowProxies();
                return;
            }
            Change(delegate(ProxyState s)
            {
                s.On = true;
                s.Server = p.Address;
                if (!SplitSkip(s.Skip).Contains(LocalAddresses)) s.Skip = JoinSkip(SplitSkip(s.Skip));
            });
        }

        static string JoinSkip(IEnumerable<string> addresses)
        {
            return string.Join(";", addresses.Concat(new[] { LocalAddresses }).Distinct().ToArray());
        }

        async Task<ProxyResult> Test(Row row)
        {
            string address = ((SavedProxy)row.Source).Address, error;
            // Windows also allows one proxy per protocol ("http=a:80;https=b:80"), which this test can't cover.
            if (ProxyStore.ParseAddress(address, out error) == null) { row.Detail = address + "  \u2022  Can't be tested here"; return null; }
            row.Allowed = false;
            row.Detail = address + "  \u2022  Testing...";
            ProxyResult result = await Task.Run(() => ProxyTester.Test(address, ProxyTimeoutMs));
            row.Detail = address + "  \u2022  " + result.Message;
            row.Allowed = true;
            return result;
        }

        void AddOnEnter(object sender, KeyEventArgs e)
        {
            if (e.Key == Key.Enter) Add();
        }

        void Add()
        {
            var address = view.Get<TextBox>("ProxyAddress");
            var name = view.Get<TextBox>("ProxyName");
            string error, parsed = ProxyStore.ParseAddress(address.Text, out error);
            if (parsed != null && store.Contains(parsed)) error = "That proxy is already in the list.";
            if (error != null) { view.Say("ProxyError", error); address.Focus(); return; }

            store.Items.Add(new SavedProxy { Address = parsed, Name = name.Text.Trim() });
            if (!TrySave()) return;
            view.Say("ProxyError", "");
            address.Text = name.Text = "";
            foreach (Row same in proxyRows.Where(r => ((SavedProxy)r.Source).Address == parsed).ToList()) proxyRows.Remove(same);
            ShowProxies();
        }

        void Remove(Row row)
        {
            var p = (SavedProxy)row.Source;
            store.Items.RemoveAll(i => i.Address == p.Address);
            if (!TrySave()) return;
            // Windows remembers the last address even when the proxy is off. Forget it too, or the row comes back.
            if (proxy.Read().Server == p.Address) Change(s => s.Server = "");
            else ShowProxies();
        }

        bool TrySave()
        {
            try { store.Save(); return true; }
            catch (Exception e) { view.Tell("The proxy list could not be saved. " + e.Message); return false; }
        }

        void SaveSkip()
        {
            string[] addresses = SplitSkip(view.Get<TextBox>("ProxySkip").Text);
            if (Change(s => s.Skip = JoinSkip(addresses)))
                view.Say("ProxySkipStatus", addresses.Length == 0 ? "Saved. Only local addresses skip the proxy." : "Saved.");
        }
    }
}
