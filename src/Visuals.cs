using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.ComponentModel;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace PCTuneUp
{
    /// <summary>One line in any of the lists. Bindings only refresh what actually changed.</summary>
    public class Row : INotifyPropertyChanged
    {
        string name, detail, value, value2, tip, glyph, action, figure;
        bool on, allowed = true, urgent;
        double share;
        ImageSource icon;

        public object Source;
        /// <summary>The file the icon belongs to. Rows are reused, so a slow icon must not land on the wrong app.</summary>
        public string IconPath;
        /// <summary>Runs when the user flips this row, by mouse, keyboard or screen reader.</summary>
        public Action<Row> Toggled;

        public string Name { get { return name; } set { if (name != value) { name = value; Changed("Name"); Changed("ActionName"); } } }
        public string Detail { get { return detail; } set { if (detail != value) { detail = value; Changed("Detail"); } } }
        public string Value { get { return this.value; } set { if (this.value != value) { this.value = value; Changed("Value"); } } }
        public string Value2 { get { return value2; } set { if (value2 != value) { value2 = value; Changed("Value2"); } } }
        public string Tip { get { return tip; } set { if (tip != value) { tip = value; Changed("Tip"); } } }
        public string Glyph { get { return glyph; } set { if (glyph != value) { glyph = value; Changed("Glyph"); } } }
        public string Figure { get { return figure; } set { if (figure != value) { figure = value; Changed("Figure"); } } }
        public string Action { get { return action; } set { if (action != value) { action = value; Changed("Action"); Changed("HasAction"); Changed("ActionName"); } } }
        public bool HasAction { get { return !string.IsNullOrEmpty(action); } }
        public string ActionName { get { return action + " " + name; } }
        public bool Allowed { get { return allowed; } set { if (allowed != value) { allowed = value; Changed("Allowed"); } } }
        public bool Urgent { get { return urgent; } set { if (urgent != value) { urgent = value; Changed("Urgent"); } } }
        public double Share { get { return share; } set { if (share != value) { share = value; Changed("Share"); } } }
        public ImageSource Icon { get { return icon; } set { if (icon != value) { icon = value; Changed("Icon"); } } }

        public bool On { get { return on; } set { if (on != value) { ShowOn(value); if (Toggled != null) Toggled(this); } } }

        /// <summary>Shows a state without treating it as a change made by the user.</summary>
        public void ShowOn(bool value) { on = value; Changed("On"); }

        public event PropertyChangedEventHandler PropertyChanged;
        void Changed(string property)
        {
            if (PropertyChanged != null) PropertyChanged(this, new PropertyChangedEventArgs(property));
        }
    }

    /// <summary>The real icons Windows shows for programs and files.</summary>
    static class Icons
    {
        static readonly ConcurrentDictionary<string, ImageSource> cache = new ConcurrentDictionary<string, ImageSource>(StringComparer.OrdinalIgnoreCase);

        /// <summary>Shows the glyph at once and swaps in the real icon when it is ready.</summary>
        public static async void Load(Row row, string path, string glyph)
        {
            row.Glyph = glyph;
            if (row.IconPath == path) return;
            row.IconPath = path;
            ImageSource icon = null;
            if (path != null && !cache.TryGetValue(path, out icon))
            {
                row.Icon = null;
                icon = await Task.Run(() => cache.GetOrAdd(path, Read));
                if (row.IconPath != path) return; // the row shows something else by now
            }
            row.Icon = icon;
        }

        static readonly object shell = new object();

        static IntPtr Find(string path)
        {
            // Programs carry their own icon, which can be read directly.
            IntPtr large;
            if (path.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)
                && Native.ExtractIconEx(path, 0, out large, IntPtr.Zero, 1) != uint.MaxValue && large != IntPtr.Zero) return large;

            // Anything else needs the Windows shell, which gives wrong or missing icons when asked from several threads at once.
            lock (shell)
            {
                const uint GetIcon = 0x100;
                var info = new Native.SHFILEINFO();
                Native.SHGetFileInfo(path, 0, ref info, Marshal.SizeOf(typeof(Native.SHFILEINFO)), GetIcon);
                return info.Icon;
            }
        }

        static ImageSource Read(string path)
        {
            IntPtr icon = Find(path);
            if (icon == IntPtr.Zero) return null;
            try
            {
                BitmapSource image = Imaging.CreateBitmapSourceFromHIcon(icon, Int32Rect.Empty, BitmapSizeOptions.FromEmptyOptions());
                image.Freeze();
                return image;
            }
            catch (COMException) { return null; }
            finally { Native.DestroyIcon(icon); }
        }
    }

    /// <summary>The last two minutes of one measurement. Point at it to read an earlier value.</summary>
    public class HistoryChart : FrameworkElement
    {
        const int Capacity = 60, SecondsPerSample = 2;
        readonly List<double> samples = new List<double>();
        readonly double fixedMax, smallestMax;
        readonly Func<double, string> format;
        readonly Action<string> hovered;
        int hover = -1; // counted back from the newest sample

        /// <param name="fixedMax">Top of the scale, or 0 to fit the data.</param>
        /// <param name="smallestMax">With a fitted scale, stops tiny values from filling the chart.</param>
        /// <param name="hovered">Gets the text for the value under the pointer, or null when the pointer leaves.</param>
        public HistoryChart(double fixedMax, double smallestMax, Func<double, string> format, Action<string> hovered)
        {
            this.fixedMax = fixedMax;
            this.smallestMax = smallestMax;
            this.format = format;
            this.hovered = hovered;
            Height = 48;
        }

        /// <param name="value">NaN leaves a gap.</param>
        public void Add(double value)
        {
            samples.Add(value);
            if (samples.Count > Capacity) samples.RemoveAt(0);
            if (hover >= 0) Report();
            InvalidateVisual();
        }

        public void Clear() { samples.Clear(); InvalidateVisual(); }

        /// <summary>The line fills the width soon after the app opens, then squeezes up until two minutes fit.</summary>
        double Step { get { return (ActualWidth - 4) / Math.Max(5, samples.Count - 1); } }

        double X(int index) { return ActualWidth - 4 - (samples.Count - 1 - index) * Step; }

        protected override void OnRender(DrawingContext dc)
        {
            double w = ActualWidth, h = ActualHeight;
            if (w < 8 || h < 8) return;
            dc.DrawRectangle(Brushes.Transparent, null, new Rect(0, 0, w, h)); // lets the pointer hit empty areas
            var line = (Brush)FindResource("Data");
            var soft = (Brush)FindResource("DataSoft");
            dc.DrawRectangle(soft, null, new Rect(0, h - 1, w, 1));

            double max = fixedMax > 0 ? fixedMax : Math.Max(smallestMax, samples.Where(s => !double.IsNaN(s)).DefaultIfEmpty(0).Max() * 1.15);
            Func<int, Point> at = i => new Point(X(i), h - 1 - Math.Min(1, samples[i] / max) * (h - 6));

            for (int start = 0; start < samples.Count; start++)
            {
                if (double.IsNaN(samples[start])) continue;
                int end = start;
                while (end + 1 < samples.Count && !double.IsNaN(samples[end + 1])) end++;
                if (end > start) DrawRun(dc, start, end, h, at, line, soft);
                start = end;
            }

            int marked = hover >= 0 ? samples.Count - 1 - hover : samples.Count - 1;
            if (marked < 0 || marked >= samples.Count || double.IsNaN(samples[marked])) return;
            Point p = at(marked);
            if (hover >= 0) dc.DrawRectangle((Brush)FindResource("Edge"), null, new Rect(Math.Round(p.X), 0, 1, h - 1));
            dc.DrawEllipse(line, new Pen((Brush)FindResource("Surface"), 2), p, 5, 5);
        }

        static void DrawRun(DrawingContext dc, int start, int end, double h, Func<int, Point> at, Brush line, Brush soft)
        {
            Point[] points = Enumerable.Range(start + 1, end - start).Select(at).ToArray();
            var area = new StreamGeometry();
            using (StreamGeometryContext g = area.Open())
            {
                g.BeginFigure(new Point(at(start).X, h - 1), true, true);
                g.LineTo(at(start), false, false);
                g.PolyLineTo(points, false, false);
                g.LineTo(new Point(at(end).X, h - 1), false, false);
            }
            dc.DrawGeometry(soft, null, area);
            var stroke = new StreamGeometry();
            using (StreamGeometryContext g = stroke.Open())
            {
                g.BeginFigure(at(start), false, false);
                g.PolyLineTo(points, true, true);
            }
            dc.DrawGeometry(null, new Pen(line, 2) { LineJoin = PenLineJoin.Round }, stroke);
        }

        protected override void OnMouseMove(MouseEventArgs e)
        {
            if (samples.Count == 0) return;
            hover = Math.Max(0, Math.Min(samples.Count - 1, (int)Math.Round((ActualWidth - 4 - e.GetPosition(this).X) / Step)));
            Report();
            InvalidateVisual();
        }

        protected override void OnMouseLeave(MouseEventArgs e)
        {
            hover = -1;
            hovered(null);
            InvalidateVisual();
        }

        void Report()
        {
            double value = samples[Math.Max(0, samples.Count - 1 - hover)];
            string when = hover == 0 ? "now" : hover * SecondsPerSample + " seconds ago";
            hovered((double.IsNaN(value) ? "No answer" : format(value)) + ", " + when);
        }
    }
}
