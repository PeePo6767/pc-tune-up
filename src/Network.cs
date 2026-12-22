using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.NetworkInformation;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32;

namespace PCTuneUp
{
    /// <summary>The adapter this PC uses to reach the internet.</summary>
    public class Connection
    {
        public string Name;
        public string Kind;
        public string Address;
        public string Router;
        public long LinkSpeed;
        public int Index;
        /// <summary>0 when the adapter has no IPv6 route, so there is nothing to set there.</summary>
        public int Index6;
        public bool DnsIsAutomatic;
        public string[] ManualDns = new string[0];
        public string[] RouterDns = new string[0];
        NetworkInterface adapter;

        /// <summary>Returns null when offline.</summary>
        public static Connection Read()
        {
            uint best;
            if (Native.GetBestInterface(0x01010101, out best) != 0) return null;
            foreach (NetworkInterface nic in NetworkInterface.GetAllNetworkInterfaces())
            {
                if (nic.OperationalStatus != OperationalStatus.Up || !nic.Supports(NetworkInterfaceComponent.IPv4)) continue;
                IPInterfaceProperties ip = nic.GetIPProperties();
                IPv4InterfaceProperties v4 = ip.GetIPv4Properties();
                if (v4 == null || v4.Index != (int)best) continue;

                var c = new Connection { adapter = nic, Name = nic.Name, LinkSpeed = nic.Speed, Index = v4.Index, Kind = KindOf(nic) };
                c.Address = ip.UnicastAddresses.Select(a => a.Address).Where(a => a.AddressFamily == AddressFamily.InterNetwork).Select(a => a.ToString()).FirstOrDefault();
                IPAddress[] routers = ip.GatewayAddresses.Select(g => g.Address).ToArray();
                c.Router = routers.Where(a => a.AddressFamily == AddressFamily.InterNetwork && !a.Equals(IPAddress.Any)).Select(a => a.ToString()).FirstOrDefault();
                if (routers.Any(a => a.AddressFamily == AddressFamily.InterNetworkV6) && nic.Supports(NetworkInterfaceComponent.IPv6))
                    c.Index6 = ip.GetIPv6Properties().Index;
                c.ReadDns(nic.Id);
                return c;
            }
            return null;
        }

        static string KindOf(NetworkInterface nic)
        {
            if (nic.NetworkInterfaceType == NetworkInterfaceType.Wireless80211) return "Wi-Fi";
            if (nic.NetworkInterfaceType == NetworkInterfaceType.Ethernet) return "Ethernet";
            return "Connection";
        }

        void ReadDns(string adapterId)
        {
            using (RegistryKey key = Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\" + adapterId))
            {
                ManualDns = Split(key == null ? null : key.GetValue("NameServer") as string);
                RouterDns = Split(key == null ? null : key.GetValue("DhcpNameServer") as string);
                DnsIsAutomatic = ManualDns.Length == 0;
            }
        }

        static string[] Split(string list)
        {
            return (list ?? "").Split(new[] { ',', ' ' }, StringSplitOptions.RemoveEmptyEntries);
        }

        public void ReadTraffic(out long received, out long sent)
        {
            IPInterfaceStatistics s = adapter.GetIPStatistics();
            received = s.BytesReceived;
            sent = s.BytesSent;
        }

        /// <summary>Round trip in milliseconds, or -1 without an answer.</summary>
        public static long PingOnce(string address)
        {
            try
            {
                using (var ping = new Ping())
                {
                    PingReply reply = ping.Send(address, 1000);
                    return reply != null && reply.Status == IPStatus.Success ? reply.RoundtripTime : -1;
                }
            }
            catch (Exception) { return -1; }
        }
    }

    // ---- DNS -------------------------------------------------------------------------------

    public class DnsChoice
    {
        public string Name;
        public string Detail;
        /// <summary>Empty means automatic: whatever the router hands out.</summary>
        public string[] V4 = new string[0];
        public string[] V6 = new string[0];

        public bool IsAutomatic { get { return V4.Length == 0; } }

        public bool Matches(string[] manual)
        {
            return V4.Length == manual.Length && V4.All(manual.Contains);
        }

        public static List<DnsChoice> Presets()
        {
            return new List<DnsChoice>
            {
                new DnsChoice { Name = "Automatic", Detail = "Uses the servers your router or provider hands out." },
                new DnsChoice { Name = "Cloudflare", Detail = "1.1.1.1 and 1.0.0.1", V4 = new[] { "1.1.1.1", "1.0.0.1" }, V6 = new[] { "2606:4700:4700::1111", "2606:4700:4700::1001" } },
                new DnsChoice { Name = "Google", Detail = "8.8.8.8 and 8.8.4.4", V4 = new[] { "8.8.8.8", "8.8.4.4" }, V6 = new[] { "2001:4860:4860::8888", "2001:4860:4860::8844" } },
                new DnsChoice { Name = "Quad9", Detail = "9.9.9.9 and 149.112.112.112. Blocks sites known to be malicious.", V4 = new[] { "9.9.9.9", "149.112.112.112" }, V6 = new[] { "2620:fe::fe", "2620:fe::9" } }
            };
        }
    }

    public static class Dns
    {
        public const string Argument = "--set-dns";

        /// <summary>Typical answer time in milliseconds, or -1 if the server did not answer.</summary>
        public static double Measure(string server)
        {
            var times = new List<double>();
            int missed = 0;
            for (int i = 0; i < 5 && missed < 2; i++)
            {
                double ms = AskOnce(server, "www.microsoft.com", 1000);
                if (ms < 0) missed++;
                else times.Add(ms);
            }
            if (times.Count == 0) return -1;
            times.Sort();
            return times[times.Count / 2];
        }

        static double AskOnce(string server, string host, int timeoutMs)
        {
            try
            {
                IPAddress address = IPAddress.Parse(server);
                byte[] query = BuildQuery((ushort)(Guid.NewGuid().GetHashCode() & 0xFFFF), host);
                using (var socket = new Socket(address.AddressFamily, SocketType.Dgram, ProtocolType.Udp))
                {
                    socket.ReceiveTimeout = timeoutMs;
                    socket.Connect(address, 53);
                    var clock = Stopwatch.StartNew();
                    socket.Send(query);
                    var answer = new byte[1500];
                    int length = socket.Receive(answer);
                    double ms = clock.Elapsed.TotalMilliseconds;
                    bool ours = length > 12 && answer[0] == query[0] && answer[1] == query[1];
                    bool ok = ours && (answer[2] & 0x80) != 0 && (answer[3] & 0x0F) == 0;
                    return ok ? ms : -1;
                }
            }
            catch (SocketException) { return -1; }
            catch (FormatException) { return -1; }
        }

        static byte[] BuildQuery(ushort id, string host)
        {
            var bytes = new List<byte> { (byte)(id >> 8), (byte)id, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0 };
            foreach (string label in host.Split('.'))
            {
                bytes.Add((byte)label.Length);
                bytes.AddRange(Encoding.ASCII.GetBytes(label));
            }
            bytes.AddRange(new byte[] { 0, 0, 1, 0, 1 }); // an ordinary address lookup
            return bytes.ToArray();
        }

        /// <summary>The netsh commands that make the change. Only numbers and parsed addresses go in.</summary>
        public static List<string> Commands(int index, int index6, string[] v4, string[] v6)
        {
            var list = new List<string>();
            AddCommands(list, "ipv4", index, v4);
            // Going back to automatic must also undo IPv6. Otherwise only set it where IPv6 is in use.
            if (index6 > 0) AddCommands(list, "ipv6", index6, v4.Length == 0 ? new string[0] : v6);
            return list;
        }

        static void AddCommands(List<string> list, string family, int index, string[] servers)
        {
            string adapter = "interface " + family + " {0} dnsservers name=" + index;
            if (servers.Length == 0)
            {
                list.Add(string.Format(adapter, "set") + " source=dhcp");
                return;
            }
            for (int i = 0; i < servers.Length; i++)
            {
                string address = IPAddress.Parse(servers[i]).ToString();
                list.Add(i == 0
                    ? string.Format(adapter, "set") + " source=static address=" + address + " validate=no"
                    : string.Format(adapter, "add") + " address=" + address + " index=" + (i + 1) + " validate=no");
            }
        }

        /// <summary>Changes the servers. Windows asks for permission unless the app already runs as administrator.</summary>
        /// <returns>false when the user said no to that prompt.</returns>
        public static bool Apply(Connection c, DnsChoice choice)
        {
            string arguments = string.Join(" ", Argument, c.Index, c.Index6, Pack(choice.V4), Pack(choice.V6));
            if (Admin.IsElevated())
            {
                if (RunFromArguments(arguments.Split(' ')) != 0) throw new InvalidOperationException("The change was refused.");
            }
            else
            {
                var start = new ProcessStartInfo(System.Reflection.Assembly.GetExecutingAssembly().Location, arguments) { UseShellExecute = true, Verb = "runas" };
                try
                {
                    using (Process p = Process.Start(start))
                    {
                        p.WaitForExit();
                        if (p.ExitCode != 0) throw new InvalidOperationException("The change was refused.");
                    }
                }
                catch (Win32Exception e)
                {
                    const int Cancelled = 1223;
                    if (e.NativeErrorCode == Cancelled) return false;
                    throw;
                }
            }
            Flush();
            return true;
        }

        static string Pack(string[] servers) { return servers.Length == 0 ? "auto" : string.Join(",", servers); }
        static string[] Unpack(string text) { return text == "auto" ? new string[0] : text.Split(','); }

        /// <summary>Runs in the elevated copy of the app: --set-dns index index6 servers servers6</summary>
        public static int RunFromArguments(string[] args)
        {
            int index, index6;
            if (args.Length != 5 || !int.TryParse(args[1], out index) || !int.TryParse(args[2], out index6)) return 2;
            List<string> commands;
            try { commands = Commands(index, index6, Unpack(args[3]), Unpack(args[4])); }
            catch (FormatException) { return 2; }
            foreach (string command in commands)
            {
                var start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "netsh.exe"), command) { UseShellExecute = false, CreateNoWindow = true };
                using (Process p = Process.Start(start))
                {
                    p.WaitForExit();
                    if (p.ExitCode != 0) return 1;
                }
            }
            return 0;
        }

        public static bool Flush() { return Native.DnsFlushResolverCache(); }
    }

    // ---- Proxy -----------------------------------------------------------------------------

    public class ProxyState
    {
        public bool On;
        public string Server = "";
        public string Skip = "";
        public bool ScriptOn;
        public string ScriptUrl = "";
        public bool AutoDetect;
    }

    /// <summary>The proxy Windows, Chrome, Edge and most apps use, changed through the documented Windows call.</summary>
    public class WindowsProxy
    {
        const int PerConnection = 75, ProxySettingsChanged = 95, Refresh = 37;
        const int Flags = 1, Server = 2, Bypass = 3, ScriptUrl = 4, FlagsForDisplay = 10;
        const int Direct = 1, UseProxy = 2, UseScript = 4, Detect = 8;

        readonly string connection;

        /// <param name="connection">null is the normal connection. Tests use a made-up name, which nothing reads.</param>
        public WindowsProxy(string connection) { this.connection = connection; }

        public ProxyState Read()
        {
            var options = new[] { Option(FlagsForDisplay), Option(Server), Option(Bypass), Option(ScriptUrl) };
            if (!Call(options, false))
            {
                options[0] = Option(Flags);
                if (!Call(options, false)) throw new Win32Exception(Marshal.GetLastWin32Error());
            }
            int flags = (int)options[0].Value.ToInt64();
            return new ProxyState
            {
                On = (flags & UseProxy) != 0,
                ScriptOn = (flags & UseScript) != 0,
                AutoDetect = (flags & Detect) != 0,
                Server = Take(options[1].Value),
                Skip = Take(options[2].Value),
                ScriptUrl = Take(options[3].Value)
            };
        }

        public void Write(ProxyState s)
        {
            int flags = Direct | (s.On ? UseProxy : 0) | (s.ScriptOn ? UseScript : 0) | (s.AutoDetect ? Detect : 0);
            var options = new[] { Option(Flags), Option(Server), Option(Bypass), Option(ScriptUrl) };
            options[0].Value = new IntPtr(flags);
            options[1].Value = Marshal.StringToHGlobalUni(s.Server ?? "");
            options[2].Value = Marshal.StringToHGlobalUni(s.Skip ?? "");
            options[3].Value = Marshal.StringToHGlobalUni(s.ScriptUrl ?? "");
            try
            {
                if (!Call(options, true)) throw new Win32Exception(Marshal.GetLastWin32Error());
            }
            finally { for (int i = 1; i < 4; i++) Marshal.FreeHGlobal(options[i].Value); }

            // Lets running apps pick up the change without a restart.
            Native.InternetSetOption(IntPtr.Zero, ProxySettingsChanged, IntPtr.Zero, 0);
            Native.InternetSetOption(IntPtr.Zero, Refresh, IntPtr.Zero, 0);
        }

        static Native.PER_CONN_OPTION Option(int id) { return new Native.PER_CONN_OPTION { Option = id }; }

        static string Take(IntPtr text)
        {
            if (text == IntPtr.Zero) return "";
            string s = Marshal.PtrToStringUni(text);
            Marshal.FreeHGlobal(text); // Windows allocated it for us
            return s;
        }

        bool Call(Native.PER_CONN_OPTION[] options, bool write)
        {
            int each = Marshal.SizeOf(typeof(Native.PER_CONN_OPTION));
            IntPtr array = Marshal.AllocHGlobal(each * options.Length);
            IntPtr name = connection == null ? IntPtr.Zero : Marshal.StringToHGlobalUni(connection);
            int size = Marshal.SizeOf(typeof(Native.PER_CONN_OPTION_LIST));
            IntPtr list = Marshal.AllocHGlobal(size);
            try
            {
                for (int i = 0; i < options.Length; i++) Marshal.StructureToPtr(options[i], IntPtr.Add(array, i * each), false);
                Marshal.StructureToPtr(new Native.PER_CONN_OPTION_LIST { Size = size, Connection = name, Count = options.Length, Options = array }, list, false);
                bool ok = write
                    ? Native.InternetSetOption(IntPtr.Zero, PerConnection, list, size)
                    : Native.InternetQueryOption(IntPtr.Zero, PerConnection, list, ref size);
                if (ok && !write)
                    for (int i = 0; i < options.Length; i++)
                        options[i] = (Native.PER_CONN_OPTION)Marshal.PtrToStructure(IntPtr.Add(array, i * each), typeof(Native.PER_CONN_OPTION));
                return ok;
            }
            finally
            {
                Marshal.FreeHGlobal(list);
                Marshal.FreeHGlobal(array);
                if (name != IntPtr.Zero) Marshal.FreeHGlobal(name);
            }
        }
    }

    public class SavedProxy
    {
        public string Name;
        public string Address;
    }

    /// <summary>The user's list of proxies, one per line in a text file. Passwords are never stored.</summary>
    public class ProxyStore
    {
        readonly string file;
        public readonly List<SavedProxy> Items = new List<SavedProxy>();

        public ProxyStore(string file)
        {
            this.file = file;
            if (!File.Exists(file)) return;
            foreach (string line in File.ReadAllLines(file))
            {
                string[] parts = line.Split('\t');
                string error, address = ParseAddress(parts[0], out error);
                if (address != null) Items.Add(new SavedProxy { Address = address, Name = parts.Length > 1 ? parts[1] : "" });
            }
        }

        public static string DefaultFile()
        {
            return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "PC Tune-Up", "proxies.txt");
        }

        public void Save()
        {
            Directory.CreateDirectory(Path.GetDirectoryName(file));
            File.WriteAllLines(file, Items.Select(p => p.Address + "\t" + (p.Name ?? "").Replace('\t', ' ')).ToArray());
        }

        public bool Contains(string address)
        {
            return Items.Any(p => p.Address.Equals(address, StringComparison.OrdinalIgnoreCase));
        }

        /// <summary>Returns "host:port", or null with a reason the user can act on.</summary>
        public static string ParseAddress(string text, out string error)
        {
            error = null;
            string s = (text ?? "").Trim().TrimEnd('/');
            if (s.StartsWith("socks", StringComparison.OrdinalIgnoreCase))
            {
                error = "Windows has no full support for SOCKS proxies. Use an HTTP proxy, or set this one inside the app that needs it.";
                return null;
            }
            if (s.StartsWith("http://", StringComparison.OrdinalIgnoreCase)) s = s.Substring(7);
            else if (s.StartsWith("https://", StringComparison.OrdinalIgnoreCase)) s = s.Substring(8);

            if (s.Contains("@") || (s.Split(':').Length == 4 && !s.Contains("[")))
            {
                error = "Leave out the user name and password. Windows can't save them here; your browser asks for them when you connect.";
                return null;
            }
            int colon = s.LastIndexOf(':');
            int port;
            if (colon <= 0 || !int.TryParse(s.Substring(colon + 1), out port) || port < 1 || port > 65535)
            {
                error = "Add the port after a colon, for example 192.168.1.10:8080.";
                return null;
            }
            string host = s.Substring(0, colon);
            if (Uri.CheckHostName(host) == UriHostNameType.Unknown)
            {
                error = "That doesn't look like a server address. Try the form 192.168.1.10:8080.";
                return null;
            }
            return host + ":" + port;
        }
    }

    public class ProxyResult
    {
        public bool Works;
        public string Message;
    }

    public static class ProxyTester
    {
        const string SecurePage = "https://www.microsoft.com/robots.txt";
        // The page Windows itself loads to see whether it is online. Its text is fixed, so a tampered reply shows.
        const string PlainPage = "http://www.msftconnecttest.com/connecttest.txt", PlainText = "Microsoft Connect Test";

        public static ProxyResult Test(string address, int timeoutMs)
        {
            string body;
            WebException error = Load(address, SecurePage, timeoutMs, out body);
            if (error == null)
            {
                // The first request also pays for one-off setup, so time a second one.
                var clock = Stopwatch.StartNew();
                bool again = Load(address, SecurePage, timeoutMs, out body) == null;
                return new ProxyResult { Works = true, Message = again ? "Works, loads a page in " + clock.ElapsedMilliseconds.ToString("N0") + " ms" : "Works, but not reliably" };
            }
            if (NeedsSignIn(error)) return new ProxyResult { Works = true, Message = "Answers, but needs a sign-in. Your browser will ask" };
            if (error.Status == WebExceptionStatus.ConnectFailure || error.Status == WebExceptionStatus.Timeout || error.Status == WebExceptionStatus.ProxyNameResolutionFailure)
                return new ProxyResult { Message = "No answer" };
            if (error.Status == WebExceptionStatus.TrustFailure)
                return new ProxyResult { Message = "Unsafe: it tried to read secure traffic" };

            error = Load(address, PlainPage, timeoutMs, out body);
            if (error == null && body == PlainText) return new ProxyResult { Message = "Can't open secure (https) sites" };
            return new ProxyResult { Message = error == null ? "Unsafe: it changes the pages it loads" : "Answers, but doesn't work as a proxy" };
        }

        static bool NeedsSignIn(WebException e)
        {
            var response = e.Response as HttpWebResponse;
            return (response != null && response.StatusCode == HttpStatusCode.ProxyAuthenticationRequired) || e.Message.Contains("(407)");
        }

        static WebException Load(string address, string url, int timeoutMs, out string body)
        {
            body = null;
            try
            {
                var request = (HttpWebRequest)WebRequest.Create(url);
                request.Proxy = new WebProxy("http://" + address);
                request.Timeout = request.ReadWriteTimeout = timeoutMs;
                request.KeepAlive = false;
                request.ConnectionGroupName = Guid.NewGuid().ToString(); // never reuse a connection from an earlier test
                using (WebResponse response = request.GetResponse())
                using (var reader = new StreamReader(response.GetResponseStream()))
                {
                    var buffer = new char[4096];
                    body = new string(buffer, 0, reader.ReadBlock(buffer, 0, buffer.Length));
                }
                return null;
            }
            catch (WebException e) { return e; }
            catch (IOException e) { return new WebException(e.Message, WebExceptionStatus.ReceiveFailure); }
        }
    }
}
