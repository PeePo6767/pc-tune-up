using System.Collections.Generic;
using System.Linq;

namespace PCTuneUp
{
    public enum Level { Good, Warn, Bad }

    /// <summary>One line under "Also worth a look".</summary>
    public class Finding
    {
        public Level Level;
        /// <summary>The number that makes the point, shown large.</summary>
        public string Figure;
        public string Title;
        public string Detail;
        public string Action;
        public string Page;
    }

    /// <summary>The first thing the user reads.</summary>
    public class Headline
    {
        public string Title;
        public string Detail;
        public bool OffersCleanup;
    }

    /// <summary>Decides what is worth telling the user. Pure logic, so it can be tested without a real PC state.</summary>
    public static class Advisor
    {
        const long GB = 1L << 30;

        public static Headline Summarize(List<Finding> review, long junkBytes, long shaderBytes)
        {
            if (junkBytes + shaderBytes >= GB)
            {
                var parts = new List<string>();
                if (shaderBytes >= GB / 10) parts.Add(Format.Size(shaderBytes) + " is graphics shader cache, which games rebuild.");
                if (junkBytes >= GB / 10) parts.Add(Format.Size(junkBytes) + " is temporary files and caches.");
                return new Headline
                {
                    Title = "You can free up " + Format.Size(junkBytes + shaderBytes),
                    Detail = string.Join(" ", parts.ToArray()),
                    OffersCleanup = true
                };
            }
            if (review.Count > 0)
                return new Headline
                {
                    Title = review.Count == 1 ? "One thing is worth a look" : review.Count + " things are worth a look",
                    Detail = "There is little to clean up right now."
                };
            return new Headline { Title = "This PC is in good shape", Detail = "There is enough free memory and disk space, and few apps start with Windows." };
        }

        public static List<Finding> Review(Vitals v, IList<RunningApp> apps, int startupOn)
        {
            var list = new List<Finding>();

            double free = v.MemoryTotal == 0 ? 1 : (double)v.MemoryAvailable / v.MemoryTotal;
            if (free < 0.15)
            {
                var top = apps.Where(a => a.CanClose).Take(3).Select(a => a.Name + " (" + Format.Size(a.Memory) + ")").ToArray();
                long used = v.MemoryTotal - v.MemoryAvailable, visible = apps.Sum(a => a.Memory);
                // Drivers, virtual machines and leaks do not show up under any app. Don't blame the wrong thing.
                bool hidden = apps.Count > 0 && used - visible > v.MemoryTotal * 0.4;
                list.Add(new Finding
                {
                    Level = free < 0.08 ? Level.Bad : Level.Warn,
                    Figure = v.MemoryUsedShare.ToString("P0"),
                    Title = "Memory is almost full",
                    Detail = "Only " + Format.Size(v.MemoryAvailable) + " is free."
                             + (hidden ? " Running apps explain just " + Format.Size(visible) + " of the " + Format.Size(used) + " in use. Windows, drivers or a virtual machine hold the rest, and a restart usually frees it."
                                : top.Length > 0 ? " Biggest apps: " + string.Join(", ", top) + "." : ""),
                    Action = "See running apps",
                    Page = "Running"
                });
            }

            double diskFree = v.DiskTotal == 0 ? 1 : (double)v.DiskFree / v.DiskTotal;
            if (diskFree < 0.15)
            {
                list.Add(new Finding
                {
                    Level = diskFree < 0.07 ? Level.Bad : Level.Warn,
                    Figure = v.DiskUsedShare.ToString("P0"),
                    Title = "Drive " + v.DiskName + " is filling up",
                    Detail = "Windows slows down on a nearly full drive. A few large files usually make the difference.",
                    Action = "Find large files",
                    Page = "Large"
                });
            }

            if (startupOn > 8)
            {
                list.Add(new Finding
                {
                    Level = Level.Warn,
                    Figure = startupOn + " apps",
                    Title = "Many apps start with Windows",
                    Detail = "Each one slows sign-in, and most keep using memory afterwards.",
                    Action = "Review startup apps",
                    Page = "Startup"
                });
            }

            if (v.Uptime.TotalDays >= 7)
            {
                list.Add(new Finding
                {
                    Level = Level.Warn,
                    Figure = Format.Count((int)v.Uptime.TotalDays, "day"),
                    Title = "Restart this PC when it suits you",
                    Detail = "That clears memory apps failed to give back and finishes pending updates. Choose Restart, not Shut down."
                });
            }

            return list.OrderByDescending(f => (int)f.Level).ToList();
        }
    }
}
