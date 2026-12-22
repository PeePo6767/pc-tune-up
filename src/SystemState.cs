using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Text;
using System.Threading;

namespace PCTuneUp
{
    public static class Format
    {
        public static string Size(long bytes)
        {
            if (bytes < 1024) return bytes + " B";
            if (bytes < 1024L * 1024) return (bytes / 1024.0).ToString("0") + " KB";
            if (bytes < 1000L * 1024 * 1024) return (bytes / 1048576.0).ToString("0") + " MB";
            return (bytes / 1073741824.0).ToString("0.0") + " GB";
        }

        public static string Uptime(TimeSpan t)
        {
            if (t.TotalDays >= 1) return Count((int)t.TotalDays, "day") + (t.Hours > 0 ? " " + Count(t.Hours, "hour") : "");
            if (t.TotalHours >= 1) return Count((int)t.TotalHours, "hour");
            return Count(Math.Max(1, (int)t.TotalMinutes), "minute");
        }

        public static string Count(int n, string noun)
        {
            return n.ToString("N0") + " " + noun + (n == 1 ? "" : "s");
        }
    }

    public class Vitals
    {
        public long MemoryTotal;
        public long MemoryAvailable;
        public long DiskTotal;
        public long DiskFree;
        public string DiskName;
        public TimeSpan Uptime;

        public double MemoryUsedShare { get { return MemoryTotal == 0 ? 0 : 1 - (double)MemoryAvailable / MemoryTotal; } }
        public double DiskUsedShare { get { return DiskTotal == 0 ? 0 : 1 - (double)DiskFree / DiskTotal; } }

        public static Vitals Read()
        {
            var v = new Vitals();
            var mem = new Native.MEMORYSTATUSEX();
            mem.dwLength = (uint)Marshal.SizeOf(typeof(Native.MEMORYSTATUSEX));
            if (Native.GlobalMemoryStatusEx(ref mem))
            {
                v.MemoryTotal = (long)mem.ullTotalPhys;
                v.MemoryAvailable = (long)mem.ullAvailPhys;
            }
            var drive = new DriveInfo(Path.GetPathRoot(Environment.SystemDirectory));
            v.DiskName = drive.Name.TrimEnd('\\');
            v.DiskTotal = drive.TotalSize;
            v.DiskFree = drive.AvailableFreeSpace;
            v.Uptime = TimeSpan.FromMilliseconds(Native.GetTickCount64());
            return v;
        }
    }

    public class CpuMeter
    {
        long lastIdle, lastTotal;

        /// <summary>Share of CPU used since the previous call, 0 to 1. The first call returns 0.</summary>
        public double Next()
        {
            long idle, kernel, user;
            if (!Native.GetSystemTimes(out idle, out kernel, out user)) return 0;
            long total = kernel + user; // kernel time already includes idle time
            long dTotal = total - lastTotal, dIdle = idle - lastIdle;
            bool first = lastTotal == 0;
            lastTotal = total;
            lastIdle = idle;
            if (first || dTotal <= 0) return 0;
            return Math.Max(0, Math.Min(1, 1 - (double)dIdle / dTotal));
        }
    }

    public class RunningApp
    {
        public string ProcessName;
        public string Name;
        /// <summary>null when Windows keeps the location private.</summary>
        public string Path;
        public long Memory;
        public double Cpu;
        public bool CanClose;
        public List<int> Pids = new List<int>();
    }

    public class ProcessMonitor
    {
        // Windows hides the details of these from normal programs, so their own names never load.
        static readonly Dictionary<string, string> KnownNames = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase)
        {
            { "MsMpEng", "Microsoft Defender Antivirus" }, { "svchost", "Windows services" }, { "dwm", "Windows desktop display" },
            { "System", "Windows core and drivers" }, { "Registry", "Windows registry" }, { "Memory Compression", "Windows memory compression" },
            { "csrss", "Windows session manager" }, { "lsass", "Windows sign-in and security" }, { "WmiPrvSE", "Windows management service" },
            { "SearchIndexer", "Windows Search" }
        };

        struct Sample { public long Created, Cpu; }
        class Identity { public long Created; public string Path; public string Description; }

        Dictionary<int, Sample> last = new Dictionary<int, Sample>();
        readonly Dictionary<int, Identity> identities = new Dictionary<int, Identity>();
        long lastTime;
        readonly int ownPid = Process.GetCurrentProcess().Id;
        readonly int ownSession = Process.GetCurrentProcess().SessionId;
        readonly string windowsDir = Environment.GetFolderPath(Environment.SpecialFolder.Windows) + "\\";

        /// <summary>
        /// Every running program, with its processes added together, largest memory use first.
        /// Memory is the private working set: what Task Manager shows, and what closing the app gives back.
        /// </summary>
        public List<RunningApp> Read()
        {
            var groups = new Dictionary<string, RunningApp>(StringComparer.OrdinalIgnoreCase);
            var samples = new Dictionary<int, Sample>();
            long now = Stopwatch.GetTimestamp();
            double elapsed = lastTime == 0 ? 0 : (now - lastTime) * 1e7 / Stopwatch.Frequency;

            IntPtr buffer = Query();
            try
            {
                IntPtr at = buffer;
                while (true)
                {
                    int next = Marshal.ReadInt32(at, 0);
                    ReadOne(at, groups, samples, elapsed);
                    if (next == 0) break;
                    at = IntPtr.Add(at, next);
                }
            }
            finally { Marshal.FreeHGlobal(buffer); }

            last = samples;
            lastTime = now;
            foreach (int gone in identities.Keys.Where(k => !samples.ContainsKey(k)).ToList()) identities.Remove(gone);
            return groups.Values.OrderByDescending(g => g.Memory).ToList();
        }

        static IntPtr Query()
        {
            const int SystemProcessInformation = 5, LengthMismatch = unchecked((int)0xC0000004);
            int size = 1 << 20;
            while (true)
            {
                IntPtr buffer = Marshal.AllocHGlobal(size);
                int needed;
                int status = Native.NtQuerySystemInformation(SystemProcessInformation, buffer, size, out needed);
                if (status == 0) return buffer;
                Marshal.FreeHGlobal(buffer);
                if (status != LengthMismatch) throw new Win32Exception("Windows did not return the process list (0x" + status.ToString("X8") + ").");
                size = Math.Max(size * 2, needed + (1 << 16));
            }
        }

        // Offsets are for the 64-bit SYSTEM_PROCESS_INFORMATION layout; the app is built for x64 only.
        void ReadOne(IntPtr at, Dictionary<string, RunningApp> groups, Dictionary<int, Sample> samples, double elapsed)
        {
            int pid = (int)Marshal.ReadInt64(at, 80);
            if (pid == 0) return; // idle

            long memory = Marshal.ReadInt64(at, 8);
            var sample = new Sample { Created = Marshal.ReadInt64(at, 32), Cpu = Marshal.ReadInt64(at, 40) + Marshal.ReadInt64(at, 48) };
            samples[pid] = sample;

            int nameBytes = Marshal.ReadInt16(at, 56);
            IntPtr namePtr = Marshal.ReadIntPtr(at, 64);
            string image = namePtr == IntPtr.Zero ? "System" : Marshal.PtrToStringUni(namePtr, nameBytes / 2);
            string process = image.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) ? image.Substring(0, image.Length - 4) : image;
            int session = Marshal.ReadInt32(at, 100);

            Identity id = Identify(pid, sample.Created);
            bool canClose = pid != ownPid && session == ownSession && id.Path != null
                            && !id.Path.StartsWith(windowsDir, StringComparison.OrdinalIgnoreCase);

            RunningApp app;
            if (!groups.TryGetValue(process, out app))
            {
                string known;
                string name = !canClose && KnownNames.TryGetValue(process, out known) ? known : id.Description ?? process;
                app = new RunningApp { ProcessName = process, Name = name, Path = id.Path, CanClose = canClose };
                groups[process] = app;
            }
            app.Memory += memory;
            app.CanClose = app.CanClose && canClose;
            app.Pids.Add(pid);

            Sample before;
            if (elapsed > 0 && last.TryGetValue(pid, out before) && before.Created == sample.Created)
                app.Cpu += Math.Max(0, (sample.Cpu - before.Cpu) / elapsed / Environment.ProcessorCount);
        }

        Identity Identify(int pid, long created)
        {
            Identity id;
            if (identities.TryGetValue(pid, out id) && id.Created == created) return id;
            id = new Identity { Created = created, Path = PathOf(pid) };
            if (id.Path != null)
            {
                try
                {
                    string text = FileVersionInfo.GetVersionInfo(id.Path).FileDescription;
                    if (!string.IsNullOrWhiteSpace(text)) id.Description = text.Trim();
                }
                catch (Exception) { }
            }
            identities[pid] = id;
            return id;
        }

        static string PathOf(int pid)
        {
            const uint QueryLimited = 0x1000;
            IntPtr handle = Native.OpenProcess(QueryLimited, false, pid);
            if (handle == IntPtr.Zero) return null;
            try
            {
                var text = new StringBuilder(1024);
                int size = text.Capacity;
                return Native.QueryFullProcessImageName(handle, 0, text, ref size) ? text.ToString() : null;
            }
            finally { Native.CloseHandle(handle); }
        }

        /// <summary>
        /// Asks each window to close, as if the user pressed X, and waits. Returns how many processes are still running.
        /// With force, ends whatever is left, which loses unsaved work.
        /// </summary>
        public static int Close(RunningApp app, bool force, int waitMs)
        {
            var open = new List<Process>();
            foreach (int pid in app.Pids)
            {
                try
                {
                    Process p = Process.GetProcessById(pid);
                    // Windows reuses process ids, so make sure this is still the same program.
                    if (p.ProcessName.Equals(app.ProcessName, StringComparison.OrdinalIgnoreCase)) open.Add(p);
                    else p.Dispose();
                }
                catch (Exception) { } // already gone
            }

            foreach (Process p in open)
            {
                try
                {
                    if (force) p.Kill();
                    else p.CloseMainWindow();
                }
                catch (Exception) { }
            }

            var clock = Stopwatch.StartNew();
            int left = open.Count(IsAlive);
            while (left > 0 && clock.ElapsedMilliseconds < waitMs)
            {
                Thread.Sleep(100);
                left = open.Count(IsAlive);
            }
            foreach (Process p in open) p.Dispose();
            return left;
        }

        static bool IsAlive(Process p)
        {
            try { return !p.HasExited; }
            catch (Exception) { return true; }
        }
    }

    public static class Admin
    {
        public static bool IsElevated()
        {
            using (WindowsIdentity id = WindowsIdentity.GetCurrent())
                return new WindowsPrincipal(id).IsInRole(WindowsBuiltInRole.Administrator);
        }
    }
}
