using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;
using Microsoft.Win32;

namespace PCTuneUp
{
    /// <summary>One folder a cleanup category may empty. The folder itself is never removed.</summary>
    public class CleanPath
    {
        public string Root;
        public TimeSpan MinAge;

        public CleanPath(string root, TimeSpan minAge)
        {
            Root = root;
            MinAge = minAge;
        }
    }

    public class CleanTarget
    {
        public string Id;
        public string Name;
        public string Detail;
        public bool OnByDefault;
        public bool IsRecycleBin;
        /// <summary>A program whose icon stands for this category, if any.</summary>
        public string IconPath;
        /// <summary>If this process is running the category is skipped, so a live cache is never half deleted.</summary>
        public string BlockedByProcess;
        public string BlockedByName;
        public List<CleanPath> Paths = new List<CleanPath>();
    }

    public class CleanResult
    {
        public long Bytes;
        public int Files;
        public int LeftAlone;
        public string Blocked;
    }

    public static class Cleaner
    {
        // Same rule Windows Disk Cleanup uses: a temp file untouched for a week is not part of a running install.
        static readonly TimeSpan TempAge = TimeSpan.FromDays(7);

        public static List<CleanTarget> BuildTargets()
        {
            string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            string windows = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
            string programData = Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData);
            var list = new List<CleanTarget>();

            var temp = new CleanTarget
            {
                Id = "temp",
                Name = "Temporary files",
                Detail = "Leftovers from apps and installers, untouched for 7 days or more.",
                OnByDefault = true
            };
            temp.Paths.Add(new CleanPath(Path.GetTempPath(), TempAge));
            temp.Paths.Add(new CleanPath(Path.Combine(windows, "Temp"), TempAge));
            list.Add(temp);

            var reports = new CleanTarget
            {
                Id = "reports",
                Name = "Crash dumps and error reports",
                Detail = "Diagnostic files saved when an app crashed.",
                OnByDefault = true
            };
            reports.Paths.Add(new CleanPath(Path.Combine(local, "CrashDumps"), TimeSpan.Zero));
            reports.Paths.Add(new CleanPath(Path.Combine(local, @"Microsoft\Windows\WER\ReportArchive"), TimeSpan.Zero));
            reports.Paths.Add(new CleanPath(Path.Combine(local, @"Microsoft\Windows\WER\ReportQueue"), TimeSpan.Zero));
            reports.Paths.Add(new CleanPath(Path.Combine(programData, @"Microsoft\Windows\WER\ReportArchive"), TimeSpan.Zero));
            reports.Paths.Add(new CleanPath(Path.Combine(programData, @"Microsoft\Windows\WER\ReportQueue"), TimeSpan.Zero));
            list.Add(reports);

            AddChromium(list, "chrome", "Chrome", Path.Combine(local, @"Google\Chrome\User Data"));
            AddChromium(list, "msedge", "Edge", Path.Combine(local, @"Microsoft\Edge\User Data"));
            AddChromium(list, "brave", "Brave", Path.Combine(local, @"BraveSoftware\Brave-Browser\User Data"));
            AddFirefox(list, Path.Combine(local, @"Mozilla\Firefox\Profiles"));

            var dev = new CleanTarget
            {
                Id = "dev",
                Name = "npm and pip download caches",
                Detail = "Packages are downloaded again the next time a project needs them.",
                OnByDefault = false
            };
            AddIfExists(dev, Path.Combine(local, @"npm-cache\_cacache"));
            AddIfExists(dev, Path.Combine(local, @"pip\Cache"));
            if (dev.Paths.Count > 0) list.Add(dev);

            var shaders = new CleanTarget
            {
                Id = "shaders",
                Name = "Graphics shader cache",
                Detail = "Can grow very large. Games rebuild it, so they may stutter the first time you play again.",
                OnByDefault = false
            };
            foreach (string cache in new[] { "D3DSCache", @"NVIDIA\DXCache", @"NVIDIA\GLCache", @"AMD\DxCache", @"AMD\DxcCache", @"AMD\GLCache", @"AMD\VkCache" })
                AddIfExists(shaders, Path.Combine(local, cache));
            if (shaders.Paths.Count > 0) list.Add(shaders);

            list.Add(new CleanTarget
            {
                Id = "bin",
                Name = "Recycle Bin",
                Detail = "Files you deleted earlier. Check the bin first if you might want something back.",
                OnByDefault = false,
                IsRecycleBin = true
            });
            return list;
        }

        static void AddIfExists(CleanTarget t, string path)
        {
            if (Directory.Exists(path)) t.Paths.Add(new CleanPath(path, TimeSpan.Zero));
        }

        static void AddChromium(List<CleanTarget> list, string process, string name, string userData)
        {
            if (!Directory.Exists(userData)) return;
            var t = NewBrowser(process, name);
            foreach (string profile in SafeDirectories(userData))
            {
                string leaf = Path.GetFileName(profile);
                if (leaf != "Default" && !leaf.StartsWith("Profile ", StringComparison.OrdinalIgnoreCase)) continue;
                AddIfExists(t, Path.Combine(profile, "Cache"));
                AddIfExists(t, Path.Combine(profile, "Code Cache"));
                AddIfExists(t, Path.Combine(profile, "GPUCache"));
            }
            if (t.Paths.Count > 0) list.Add(t);
        }

        static void AddFirefox(List<CleanTarget> list, string profiles)
        {
            if (!Directory.Exists(profiles)) return;
            var t = NewBrowser("firefox", "Firefox");
            foreach (string profile in SafeDirectories(profiles))
                AddIfExists(t, Path.Combine(profile, "cache2"));
            if (t.Paths.Count > 0) list.Add(t);
        }

        static CleanTarget NewBrowser(string process, string name)
        {
            return new CleanTarget
            {
                Id = process,
                Name = name + " cache",
                Detail = "Saved copies of web pages. Passwords, history and sign-ins are not touched.",
                OnByDefault = true,
                BlockedByProcess = process,
                BlockedByName = name,
                IconPath = FindProgram(process + ".exe")
            };
        }

        static string FindProgram(string exe)
        {
            foreach (RegistryKey hive in new[] { Registry.CurrentUser, Registry.LocalMachine })
                using (RegistryKey key = hive.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\App Paths\" + exe))
                {
                    string path = key == null ? null : key.GetValue(null) as string;
                    if (path != null && File.Exists(path.Trim('"'))) return path.Trim('"');
                }
            return null;
        }

        static IEnumerable<string> SafeDirectories(string path)
        {
            try { return Directory.GetDirectories(path); }
            catch (Exception) { return new string[0]; }
        }

        public static CleanResult Scan(CleanTarget target, CancellationToken token)
        {
            return Run(target, false, token);
        }

        public static CleanResult Clean(CleanTarget target, CancellationToken token)
        {
            return Run(target, true, token);
        }

        static CleanResult Run(CleanTarget target, bool delete, CancellationToken token)
        {
            var result = new CleanResult();
            if (target.IsRecycleBin)
            {
                RunRecycleBin(result, delete);
                return result;
            }
            if (target.BlockedByProcess != null && IsRunning(target.BlockedByProcess))
            {
                result.Blocked = target.BlockedByName + " is open. Close it to clean this.";
                if (delete) return result;
            }
            foreach (CleanPath path in target.Paths)
            {
                if (!IsSafeRoot(path.Root)) continue;
                Walk(new DirectoryInfo(path.Root), DateTime.UtcNow - path.MinAge, path.MinAge > TimeSpan.Zero, delete, result, token);
            }
            return result;
        }

        static bool IsRunning(string name)
        {
            Process[] found = Process.GetProcessesByName(name);
            foreach (Process p in found) p.Dispose();
            return found.Length > 0;
        }

        /// <summary>
        /// Refuses any folder that is, or contains, something that must never be emptied. This matters
        /// because %TEMP% is a user setting and can point anywhere.
        /// </summary>
        public static bool IsSafeRoot(string root)
        {
            if (string.IsNullOrWhiteSpace(root)) return false;
            string full;
            try { full = Normalize(root); }
            catch (Exception) { return false; }

            if (!Directory.Exists(full)) return false;
            if (full.StartsWith(@"\\", StringComparison.Ordinal)) return false;
            if ((File.GetAttributes(full) & FileAttributes.ReparsePoint) != 0) return false;

            foreach (string keep in ProtectedFolders())
            {
                // Same folder, or an ancestor of it.
                if ((keep + "\\").StartsWith(full + "\\", StringComparison.OrdinalIgnoreCase)) return false;
            }
            foreach (string personal in PersonalFolders())
            {
                // Anywhere inside Documents, Desktop and so on.
                if ((full + "\\").StartsWith(personal + "\\", StringComparison.OrdinalIgnoreCase)) return false;
            }
            return true;
        }

        static string Normalize(string path)
        {
            return Path.GetFullPath(path).TrimEnd('\\');
        }

        static IEnumerable<string> ProtectedFolders()
        {
            var ids = new[]
            {
                Environment.SpecialFolder.Windows, Environment.SpecialFolder.System, Environment.SpecialFolder.SystemX86,
                Environment.SpecialFolder.ProgramFiles, Environment.SpecialFolder.ProgramFilesX86,
                Environment.SpecialFolder.CommonApplicationData, Environment.SpecialFolder.UserProfile,
                Environment.SpecialFolder.LocalApplicationData, Environment.SpecialFolder.ApplicationData
            };
            return ids.Select(i => Environment.GetFolderPath(i)).Where(p => p.Length > 0).Select(p => Normalize(p))
                      .Concat(PersonalFolders());
        }

        static IEnumerable<string> PersonalFolders()
        {
            var ids = new[]
            {
                Environment.SpecialFolder.MyDocuments, Environment.SpecialFolder.DesktopDirectory,
                Environment.SpecialFolder.MyPictures, Environment.SpecialFolder.MyMusic, Environment.SpecialFolder.MyVideos
            };
            string profile = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
            return ids.Select(i => Environment.GetFolderPath(i)).Where(p => p.Length > 0)
                      .Concat(new[] { Path.Combine(profile, "Downloads"), Path.Combine(profile, "OneDrive") })
                      .Select(p => Normalize(p));
        }

        /// <summary>Returns true when the directory ended up empty.</summary>
        static bool Walk(DirectoryInfo dir, DateTime cutoffUtc, bool useAge, bool delete, CleanResult result, CancellationToken token)
        {
            token.ThrowIfCancellationRequested();
            FileSystemInfo[] entries;
            try { entries = dir.GetFileSystemInfos(); }
            catch (Exception) { result.LeftAlone++; return false; }

            bool empty = true;
            foreach (FileSystemInfo entry in entries)
            {
                token.ThrowIfCancellationRequested();

                // Junctions and symlinks can lead to real files elsewhere. Never follow or remove them.
                if ((entry.Attributes & FileAttributes.ReparsePoint) != 0) { empty = false; continue; }

                var sub = entry as DirectoryInfo;
                if (sub != null)
                {
                    bool old = !useAge || IsOld(sub, cutoffUtc);
                    bool subEmpty = Walk(sub, cutoffUtc, useAge, delete, result, token);
                    if (!(delete && subEmpty && old && TryDeleteDirectory(sub))) empty = false;
                    continue;
                }

                var file = (FileInfo)entry;
                if (useAge && !IsOld(file, cutoffUtc)) { empty = false; continue; }

                long size = file.Length;
                if (delete && !TryDeleteFile(file))
                {
                    result.LeftAlone++;
                    empty = false;
                    continue;
                }
                result.Bytes += size;
                result.Files++;
            }
            return empty;
        }

        /// <summary>
        /// Uses the newest of created and modified: a file unpacked today from an old archive
        /// keeps its old modified date but is still in use.
        /// </summary>
        static bool IsOld(FileSystemInfo item, DateTime cutoffUtc)
        {
            return item.LastWriteTimeUtc < cutoffUtc && item.CreationTimeUtc < cutoffUtc;
        }

        static bool TryDeleteFile(FileInfo file)
        {
            try
            {
                if (file.IsReadOnly) file.IsReadOnly = false;
                file.Delete();
                return true;
            }
            catch (Exception) { return false; }
        }

        static bool TryDeleteDirectory(DirectoryInfo dir)
        {
            try { dir.Delete(false); return true; }
            catch (Exception) { return false; }
        }

        static void RunRecycleBin(CleanResult result, bool delete)
        {
            var info = new Native.SHQUERYRBINFO();
            info.cbSize = Marshal.SizeOf(typeof(Native.SHQUERYRBINFO));
            if (Native.SHQueryRecycleBin(null, ref info) != 0) return;
            if (delete && info.i64NumItems > 0)
            {
                const uint NoConfirm = 1, NoProgress = 2, NoSound = 4;
                if (Native.SHEmptyRecycleBin(IntPtr.Zero, null, NoConfirm | NoProgress | NoSound) != 0)
                {
                    result.LeftAlone = (int)Math.Min(int.MaxValue, info.i64NumItems);
                    return;
                }
            }
            result.Bytes = info.i64Size;
            result.Files = (int)Math.Min(int.MaxValue, info.i64NumItems);
        }
    }
}
