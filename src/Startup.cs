using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using Microsoft.Win32;

namespace PCTuneUp
{
    public class StartupEntry
    {
        public string Name;
        public string ValueName;
        public string Command;
        public string ExePath;
        public string IconPath;
        public string Publisher;
        public bool ForAllUsers;
        public bool Enabled;
        /// <summary>Run, Run32 or StartupFolder: the key under StartupApproved that holds the on/off flag.</summary>
        public string ApprovedKey;
        /// <summary>The process this entry ends up starting, without ".exe".</summary>
        public string ProcessName;
    }

    /// <summary>
    /// Turns startup apps on and off with the same per-entry flag Task Manager uses.
    /// The entry itself is never deleted, so every change can be reversed here or in Task Manager.
    /// </summary>
    public class StartupManager
    {
        const string DefaultBase = @"Software\Microsoft\Windows\CurrentVersion";
        const string Wow64Run = @"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";

        readonly string basePath;
        readonly bool userOnly;

        public StartupManager() : this(DefaultBase, false) { }

        /// <summary>Tests pass their own registry path so they never touch real startup entries.</summary>
        public StartupManager(string basePath, bool userOnly)
        {
            this.basePath = basePath;
            this.userOnly = userOnly;
        }

        public List<StartupEntry> List()
        {
            var list = new List<StartupEntry>();
            ReadRunKey(list, Registry.CurrentUser, basePath + @"\Run", "Run", false);
            if (!userOnly)
            {
                ReadRunKey(list, Registry.LocalMachine, basePath + @"\Run", "Run", true);
                ReadRunKey(list, Registry.LocalMachine, Wow64Run, "Run32", true);
                ReadFolder(list, Environment.GetFolderPath(Environment.SpecialFolder.Startup), false);
                ReadFolder(list, Environment.GetFolderPath(Environment.SpecialFolder.CommonStartup), true);
            }
            return list.OrderBy(e => e.Name, StringComparer.CurrentCultureIgnoreCase).ToList();
        }

        void ReadRunKey(List<StartupEntry> list, RegistryKey hive, string path, string approved, bool allUsers)
        {
            using (RegistryKey key = hive.OpenSubKey(path))
            {
                if (key == null) return;
                foreach (string valueName in key.GetValueNames())
                {
                    string command = key.GetValue(valueName) as string;
                    if (string.IsNullOrWhiteSpace(valueName) || string.IsNullOrWhiteSpace(command)) continue;
                    var entry = new StartupEntry
                    {
                        ValueName = valueName,
                        Command = command,
                        ApprovedKey = approved,
                        ForAllUsers = allUsers
                    };
                    entry.ExePath = ParseExe(command);
                    Describe(entry, valueName);
                    entry.Enabled = ReadEnabled(entry);
                    list.Add(entry);
                }
            }
        }

        void ReadFolder(List<StartupEntry> list, string folder, bool allUsers)
        {
            if (string.IsNullOrEmpty(folder) || !Directory.Exists(folder)) return;
            foreach (string file in Directory.GetFiles(folder))
            {
                string leaf = Path.GetFileName(file);
                if (leaf.Equals("desktop.ini", StringComparison.OrdinalIgnoreCase)) continue;
                var entry = new StartupEntry
                {
                    ValueName = leaf,
                    Command = file,
                    ApprovedKey = "StartupFolder",
                    ForAllUsers = allUsers
                };
                entry.ExePath = leaf.EndsWith(".lnk", StringComparison.OrdinalIgnoreCase) ? ResolveShortcut(file) : file;
                Describe(entry, Path.GetFileNameWithoutExtension(leaf));
                entry.Enabled = ReadEnabled(entry);
                list.Add(entry);
            }
        }

        static string ResolveShortcut(string file)
        {
            try
            {
                Type type = Type.GetTypeFromProgID("WScript.Shell");
                dynamic shell = Activator.CreateInstance(type);
                dynamic link = shell.CreateShortcut(file);
                string target = link.TargetPath as string;
                return string.IsNullOrEmpty(target) ? null : target;
            }
            catch (Exception) { return null; }
        }

        static void Describe(StartupEntry entry, string fallbackName)
        {
            entry.Name = fallbackName;
            if (entry.ExePath == null) return;
            entry.ProcessName = LaunchedProcess(entry.Command, entry.ExePath);
            entry.IconPath = FindLaunched(entry) ?? entry.ExePath;

            // Launchers such as Update.exe or cmd.exe describe themselves, not the app they start.
            bool isLauncher = !entry.ProcessName.Equals(Path.GetFileNameWithoutExtension(entry.ExePath), StringComparison.OrdinalIgnoreCase)
                              || IsInWindows(entry.ExePath);
            try
            {
                FileVersionInfo info = FileVersionInfo.GetVersionInfo(entry.ExePath);
                string company = (info.CompanyName ?? "").Trim();
                // Some apps ship with the template text "TODO: <Company name>" still in place.
                if (company.Length > 0 && !company.StartsWith("TODO", StringComparison.Ordinal) && !IsInWindows(entry.ExePath)) entry.Publisher = company;
                if (!isLauncher && !string.IsNullOrWhiteSpace(info.FileDescription)) entry.Name = info.FileDescription.Trim();
            }
            catch (Exception) { }
        }

        static bool IsInWindows(string path)
        {
            return path.StartsWith(Environment.GetFolderPath(Environment.SpecialFolder.Windows) + "\\", StringComparison.OrdinalIgnoreCase);
        }

        /// <summary>Update.exe has a plain icon. The app itself sits next to it, in the newest folder named app-1.2.3.</summary>
        static string FindLaunched(StartupEntry entry)
        {
            if (entry.ProcessName.Equals(Path.GetFileNameWithoutExtension(entry.ExePath), StringComparison.OrdinalIgnoreCase)) return null;
            try
            {
                return new DirectoryInfo(Path.GetDirectoryName(entry.ExePath)).GetDirectories("app-*")
                    .OrderByDescending(d => d.LastWriteTimeUtc)
                    .Select(d => Path.Combine(d.FullName, entry.ProcessName + ".exe")).FirstOrDefault(File.Exists);
            }
            catch (IOException) { return null; }
            catch (UnauthorizedAccessException) { return null; }
        }

        /// <summary>Squirrel apps (Discord and others) start as: Update.exe --processStart App.exe</summary>
        static string LaunchedProcess(string command, string exe)
        {
            const string flag = "--processStart ";
            int at = command.IndexOf(flag, StringComparison.OrdinalIgnoreCase);
            if (at >= 0)
            {
                string rest = command.Substring(at + flag.Length).Trim();
                string name = rest.StartsWith("\"") ? rest.Substring(1).Split('"')[0] : rest.Split(' ')[0];
                if (name.Length > 0) return Path.GetFileNameWithoutExtension(name);
            }
            return Path.GetFileNameWithoutExtension(exe);
        }

        /// <summary>Finds the program in a command line. Returns null if it no longer exists.</summary>
        public static string ParseExe(string command)
        {
            string text = Environment.ExpandEnvironmentVariables(command).Trim();
            if (text.StartsWith("\""))
            {
                int end = text.IndexOf('"', 1);
                string quoted = end > 0 ? text.Substring(1, end - 1) : text.Substring(1);
                return FindFile(quoted);
            }
            // Unquoted paths can contain spaces, so grow the candidate one word at a time.
            string[] words = text.Split(' ');
            string candidate = "";
            foreach (string word in words)
            {
                candidate = candidate.Length == 0 ? word : candidate + " " + word;
                string found = FindFile(candidate);
                if (found != null) return found;
            }
            return null;
        }

        static string FindFile(string path)
        {
            try
            {
                if (path.Length == 0) return null;
                if (!Path.IsPathRooted(path))
                    path = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.System), path);
                if (File.Exists(path)) return path;
                if (File.Exists(path + ".exe")) return path + ".exe";
            }
            catch (ArgumentException) { }
            return null;
        }

        string ApprovedPath(StartupEntry entry)
        {
            return basePath + @"\Explorer\StartupApproved\" + entry.ApprovedKey;
        }

        static RegistryKey Hive(StartupEntry entry)
        {
            return entry.ForAllUsers ? Registry.LocalMachine : Registry.CurrentUser;
        }

        bool ReadEnabled(StartupEntry entry)
        {
            using (RegistryKey key = Hive(entry).OpenSubKey(ApprovedPath(entry)))
            {
                byte[] flag = key == null ? null : key.GetValue(entry.ValueName) as byte[];
                // No flag means never switched off. The lowest bit of the first byte marks "disabled".
                return flag == null || flag.Length == 0 || (flag[0] & 1) == 0;
            }
        }

        /// <summary>Throws if Windows refuses, for example for all-user entries without admin rights.</summary>
        public void SetEnabled(StartupEntry entry, bool enabled)
        {
            using (RegistryKey key = Hive(entry).CreateSubKey(ApprovedPath(entry)))
            {
                byte[] old = key.GetValue(entry.ValueName) as byte[];
                byte first = old != null && old.Length > 0 ? old[0] : (byte)2;
                var flag = new byte[12];
                flag[0] = enabled ? (byte)(first & ~1) : (byte)(first | 1);
                if (!enabled) BitConverter.GetBytes(DateTime.UtcNow.ToFileTimeUtc()).CopyTo(flag, 4);
                key.SetValue(entry.ValueName, flag, RegistryValueKind.Binary);
            }
            entry.Enabled = ReadEnabled(entry);
        }
    }
}
