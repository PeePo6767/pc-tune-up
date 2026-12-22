using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.ComponentModel;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.Win32;

namespace PCTuneUp
{
    public class LargeFile
    {
        public string FullPath;
        public long Size;
        public DateTime Modified;
    }

    /// <summary>Finds big files. It only lists them; nothing here can delete.</summary>
    public class LargeFileFinder
    {
        const uint Folder = 0x10, Link = 0x400, Offline = 0x1000, RecallOnOpen = 0x40000, RecallOnDataAccess = 0x400000;
        const uint CloudOnly = Offline | RecallOnOpen | RecallOnDataAccess;

        readonly ConcurrentStack<string> pending;
        readonly ConcurrentBag<LargeFile> found = new ConcurrentBag<LargeFile>();
        readonly string windows = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
        readonly long minBytes;
        readonly Action<int, string> progress;
        readonly CancellationToken token;
        int foldersLeft, foldersDone, filesSeen;

        LargeFileFinder(string[] roots, long minBytes, Action<int, string> progress, CancellationToken token)
        {
            pending = new ConcurrentStack<string>(roots);
            foldersLeft = roots.Length;
            this.minBytes = minBytes;
            this.progress = progress;
            this.token = token;
        }

        public static List<LargeFile> Find(string[] roots, long minBytes, int max, Action<int, string> progress, CancellationToken token)
        {
            var finder = new LargeFileFinder(roots, minBytes, progress, token);
            // Four at a time keeps a fast drive busy without making the PC feel slow.
            var workers = new Task[Math.Min(4, Environment.ProcessorCount)];
            for (int i = 0; i < workers.Length; i++) workers[i] = Task.Factory.StartNew(finder.Work, TaskCreationOptions.LongRunning);
            Task.WaitAll(workers);
            token.ThrowIfCancellationRequested();
            return finder.found.OrderByDescending(f => f.Size).Take(max).ToList();
        }

        void Work()
        {
            while (Volatile.Read(ref foldersLeft) > 0 && !token.IsCancellationRequested)
            {
                string folder;
                if (!pending.TryPop(out folder)) { Thread.Sleep(1); continue; }
                try { Read(folder); }
                finally { Interlocked.Decrement(ref foldersLeft); }
                if (Interlocked.Increment(ref foldersDone) % 1000 == 0 && progress != null) progress(Volatile.Read(ref filesSeen), folder);
            }
        }

        void Read(string folder)
        {
            const int BasicInfo = 1, LargeFetch = 2;
            string prefix = folder.EndsWith("\\") ? folder : folder + "\\";
            Native.WIN32_FIND_DATA item;
            // The \\?\ form reaches paths longer than 260 characters.
            IntPtr handle = Native.FindFirstFileEx(@"\\?\" + prefix + "*", BasicInfo, out item, 0, IntPtr.Zero, LargeFetch);
            if (handle == new IntPtr(-1)) return; // no access, or the folder vanished mid-scan
            try
            {
                do
                {
                    if (item.Name == "." || item.Name == "..") continue;
                    string path = prefix + item.Name;
                    if ((item.Attributes & Folder) != 0)
                    {
                        // Links lead to files counted elsewhere. Cloud folders are also marked as links but are real.
                        bool isLink = (item.Attributes & Link) != 0 && (item.Attributes & CloudOnly) == 0 && !IsCloudTag(item.Reserved0);
                        if (isLink || path.Equals(windows, StringComparison.OrdinalIgnoreCase)) continue;
                        Interlocked.Increment(ref foldersLeft);
                        pending.Push(path);
                        continue;
                    }
                    Interlocked.Increment(ref filesSeen);
                    if ((((long)item.SizeHigh << 32) | item.SizeLow) >= minBytes) Add(path, item);
                }
                while (Native.FindNextFile(handle, out item));
            }
            finally { Native.FindClose(handle); }
        }

        /// <summary>OneDrive and other sync folders use link tags of the form 0x9000x01A.</summary>
        static bool IsCloudTag(uint tag)
        {
            return (tag & 0xFFFF0FFF) == 0x9000001A;
        }

        void Add(string path, Native.WIN32_FIND_DATA item)
        {
            // Cloud-only files show a size but take no space on this drive.
            if ((item.Attributes & CloudOnly) != 0) return;
            string name = item.Name.ToLowerInvariant();
            if (name == "pagefile.sys" || name == "hiberfil.sys" || name == "swapfile.sys") return;

            // Virtual disks and compressed files can use far less space than their length says.
            uint high;
            uint low = Native.GetCompressedFileSize(@"\\?\" + path, out high);
            bool failed = low == 0xFFFFFFFF && Marshal.GetLastWin32Error() != 0;
            long size = failed ? ((long)item.SizeHigh << 32) | item.SizeLow : ((long)high << 32) | low;
            if (size < minBytes) return;
            found.Add(new LargeFile
            {
                FullPath = path,
                Size = size,
                Modified = DateTime.FromFileTime(((long)item.WrittenHigh << 32) | item.WrittenLow)
            });
        }
    }

    public class PowerPlan
    {
        public Guid Id;
        public string Name;
        public string Detail;
        public bool Active;
    }

    public static class Power
    {
        static readonly Dictionary<Guid, string> Details = new Dictionary<Guid, string>
        {
            { new Guid("381b4222-f694-41f0-9685-ff5bb260df2e"), "Full speed when you need it, less heat and power when you don't. Right for most PCs." },
            { new Guid("8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c"), "Keeps the processor ready at higher speed. Uses more power." },
            { new Guid("e9a42b02-d5df-448d-aa00-03f14749eb61"), "Never lets hardware slow down. Runs hotter, and rarely feels faster than High performance." },
            { new Guid("a1841308-3541-4fab-bc81-f71556f20b4a"), "Slows the PC to save energy. Avoid this if the PC feels sluggish." }
        };

        public static List<PowerPlan> List()
        {
            Guid active = ReadActive();
            var plans = new List<PowerPlan>();
            for (uint i = 0; ; i++)
            {
                const uint AccessScheme = 16;
                var buffer = new byte[16];
                uint size = 16;
                if (Native.PowerEnumerate(IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, AccessScheme, i, buffer, ref size) != 0) break;
                var id = new Guid(buffer);
                string detail;
                string name = ReadName(id);
                if (!Details.TryGetValue(id, out detail))
                    // Ultimate Performance is usually a copy with its own id, so fall back to the name.
                    detail = name.StartsWith("Ultimate", StringComparison.OrdinalIgnoreCase)
                        ? Details[new Guid("e9a42b02-d5df-448d-aa00-03f14749eb61")] : "Custom plan.";
                plans.Add(new PowerPlan { Id = id, Name = name, Detail = detail, Active = id == active });
            }
            return plans;
        }

        static Guid ReadActive()
        {
            IntPtr ptr;
            if (Native.PowerGetActiveScheme(IntPtr.Zero, out ptr) != 0) return Guid.Empty;
            try { return (Guid)Marshal.PtrToStructure(ptr, typeof(Guid)); }
            finally { Native.LocalFree(ptr); }
        }

        static string ReadName(Guid id)
        {
            uint size = 0;
            Native.PowerReadFriendlyName(IntPtr.Zero, ref id, IntPtr.Zero, IntPtr.Zero, null, ref size);
            if (size == 0) return "Unnamed plan";
            var buffer = new byte[size];
            if (Native.PowerReadFriendlyName(IntPtr.Zero, ref id, IntPtr.Zero, IntPtr.Zero, buffer, ref size) != 0) return "Unnamed plan";
            return Encoding.Unicode.GetString(buffer, 0, (int)size).TrimEnd('\0');
        }

        public static void Activate(Guid id)
        {
            uint error = Native.PowerSetActiveScheme(IntPtr.Zero, ref id);
            if (error != 0) throw new Win32Exception((int)error);
        }
    }

    /// <summary>A Windows setting that can be switched off for speed and back on again.</summary>
    public class Tweak
    {
        public string Name;
        public string Detail;
        public Func<bool> Read;
        public Action<bool> Write;
    }

    public static class Tweaks
    {
        const string Personalize = @"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
        const string GameDvr = @"Software\Microsoft\Windows\CurrentVersion\GameDVR";
        const string GameBar = @"Software\Microsoft\GameBar";
        const string GameStore = @"System\GameConfigStore";

        public static List<Tweak> List()
        {
            return new List<Tweak>
            {
                new Tweak
                {
                    Name = "Window animations",
                    Detail = "Turn off to make windows open and minimize instantly.",
                    Read = ReadAnimations,
                    Write = WriteAnimations
                },
                new Tweak
                {
                    Name = "Transparency effects",
                    Detail = "Turn off to take a little work off the graphics card. Helps most on older PCs.",
                    Read = delegate { return ReadDword(Personalize, "EnableTransparency", 1) != 0; },
                    Write = WriteTransparency
                },
                new Tweak
                {
                    Name = "Game Mode",
                    Detail = "Best left on. Holds back Windows updates and background work while you play.",
                    Read = delegate { return ReadDword(GameBar, "AutoGameModeEnabled", 1) != 0; },
                    Write = delegate(bool on) { WriteDword(GameBar, "AutoGameModeEnabled", on ? 1 : 0); }
                },
                new Tweak
                {
                    Name = "Game capture (Xbox Game Bar)",
                    Detail = "Turn off if you never record games. Can improve frame rates.",
                    Read = delegate { return ReadDword(GameDvr, "AppCaptureEnabled", 1) != 0 && ReadDword(GameStore, "GameDVR_Enabled", 1) != 0; },
                    Write = delegate(bool on)
                    {
                        WriteDword(GameDvr, "AppCaptureEnabled", on ? 1 : 0);
                        WriteDword(GameStore, "GameDVR_Enabled", on ? 1 : 0);
                    }
                }
            };
        }

        static bool ReadAnimations()
        {
            const uint GetClientAreaAnimation = 0x1042;
            int on;
            return !Native.SystemParametersInfoGet(GetClientAreaAnimation, 0, out on, 0) || on != 0;
        }

        static void WriteAnimations(bool on)
        {
            const uint SetClientAreaAnimation = 0x1043, SaveAndNotify = 3;
            if (!Native.SystemParametersInfoSet(SetClientAreaAnimation, 0, on ? new IntPtr(1) : IntPtr.Zero, SaveAndNotify))
                throw new Win32Exception(Marshal.GetLastWin32Error());
        }

        static void WriteTransparency(bool on)
        {
            WriteDword(Personalize, "EnableTransparency", on ? 1 : 0);
            // Tells the taskbar and open windows to pick up the change without signing out.
            const uint SettingChange = 0x1A, AbortIfHung = 2;
            IntPtr result;
            Native.SendMessageTimeout(new IntPtr(0xFFFF), SettingChange, IntPtr.Zero, "ImmersiveColorSet", AbortIfHung, 200, out result);
        }

        public static int ReadDword(string path, string name, int fallback)
        {
            using (RegistryKey key = Registry.CurrentUser.OpenSubKey(path))
            {
                object value = key == null ? null : key.GetValue(name);
                return value is int ? (int)value : fallback;
            }
        }

        static void WriteDword(string path, string name, int value)
        {
            using (RegistryKey key = Registry.CurrentUser.CreateSubKey(path)) key.SetValue(name, value, RegistryValueKind.DWord);
        }
    }
}
