using System;
using System.Drawing;
using System.Reflection;
using System.Windows.Forms;

class StudioTest
{
    static readonly BindingFlags Private = BindingFlags.Instance | BindingFlags.NonPublic;
    static object Get(object app, string key) { return app.GetType().GetField(key, Private).GetValue(app); }
    static void Require(bool ok, string message) { if (!ok) throw new Exception(message); }
    [STAThread] static void Main()
    {
        try { Run(); }
        catch (Exception ex) { Console.WriteLine(ex.GetType().Name + " " + ex.Message + " " + ex.StackTrace); Environment.ExitCode = 1; }
    }
    static void Run()
    {
        Application.EnableVisualStyles();
        using (var app = new StreamSmashWindow(false)) {
            app.Show();
            Application.DoEvents();
            var nav = (Button[])Get(app, "navigation");
            var pages = (Panel[])Get(app, "pages");
            var focus = (Button)Get(app, "focus");
            Require(!((Timer)Get(app, "timer")).Enabled, "Idle polling");
            foreach (int width in new[] {1260, 854}) {
                app.ClientSize = new Size(width, width == 1260 ? 740 : 535);
                for (int i = 0; i < nav.Length; i++) {
                    nav[i].PerformClick();
                    Application.DoEvents();
                    Require(pages[i].Visible, "Inactive page");
                    foreach (string name in new[] {"linkStart","linkQr","linkCopy","start","stop","previewButton","focus"}) {
                        var c = (Control)Get(app,name);
                        Rectangle r = app.RectangleToClient(c.RectangleToScreen(c.ClientRectangle));
                        Require(c.Visible && app.ClientRectangle.Contains(r), name+" outside "+r);
                    }
                    if (Environment.GetEnvironmentVariable("SS_TEST_RENDER") == "1") {
                        using (var bitmap = new Bitmap(app.Width,app.Height)) {
                            app.DrawToBitmap(bitmap,new Rectangle(Point.Empty,bitmap.Size));
                            bitmap.Save("target/desk-"+width+"-"+i+".png",System.Drawing.Imaging.ImageFormat.Png);
                        }
                    }
                }
                focus.PerformClick();
                Require(!pages[3].Visible, "Focus failed");
                focus.PerformClick();
                Require(pages[3].Visible, "Restore failed");
            }
            Require(((ComboBox)Get(app, "mode")).SelectedIndex == 0, "Synthetic only");
            nav[0].PerformClick();
            var effects = (Button)app.Controls.Find("effectsToggle", true)[0];
            var overlay = (TextBox)Get(app, "overlay");
            Require(!overlay.Visible, "Unexpected expanded effects");
            effects.PerformClick();
            Require(overlay.Visible, "Effects did not expand");
            effects.PerformClick();
            Require(!overlay.Visible, "Effects did not collapse");
            var mode = (ComboBox)Get(app, "mode");
            mode.SelectedIndex = 2;
            Require(((Button)Get(app, "browse")).Visible, "Video selector missing");
            mode.SelectedIndex = 0;
            var limit = (NumericUpDown)Get(app, "stopMinutes");
            Require(limit.Value == 0, "Default timer");
            nav[1].PerformClick();
            var capacity = (Label)Get(app, "capacity");
            var diskWait = System.Diagnostics.Stopwatch.StartNew();
            while (capacity.Text.Contains("確認中") && diskWait.ElapsedMilliseconds < 3000) {
                Application.DoEvents();
                System.Threading.Thread.Sleep(20);
            }
            Require(!capacity.Text.Contains("確認中"), "Capacity probe timed out");
            Console.WriteLine(capacity.Text.Contains("GiB") ? "Local capacity estimate available" : "Unsupported drive fallback");
            limit.Value = 10;
            ((Button)Get(app, "cancelLimit")).PerformClick();
            Require(limit.Value == 0, "Timer cancel");
            limit.Value = 1;
            nav[0].PerformClick();
            var picture = (PictureBox)Get(Get(app, "preview"), "picture");
            typeof(Control).GetMethod("OnMouseClick", Private).Invoke(picture,
                new object[] { new MouseEventArgs(MouseButtons.Left, 1, 30, 30, 0) });
            var poll = (Timer)Get(app, "timer");
            Require(poll.Enabled, "Engine polling disabled");
            var stop = (Button)Get(app, "stop");
            var clock = System.Diagnostics.Stopwatch.StartNew();
            while (clock.ElapsedMilliseconds < 1800) { Application.DoEvents(); System.Threading.Thread.Sleep(20); }
            Require(stop.Enabled && limit.Value == 1, "Preview should preserve timer");
            var pane = (PreviewPane)Get(app, "preview");
            using (var snapshot = pane.ClonePreviewFrame()) {
                Require(snapshot != null, "Missing frame");
                using (var stream = new System.IO.MemoryStream()) {
                    snapshot.Save(stream, System.Drawing.Imaging.ImageFormat.Png);
                    stream.Position = 0;
                    using (var png = new Bitmap(stream)) Require(png.Size == snapshot.Size, "Snapshot mismatch");
                }
            }
            var link = (Button)Get(app, "linkStart");
            Require(link.Enabled, "Link disabled during preview");
            var answer = new Timer { Interval = 120 };
            bool accept = false;
            string folder = null;
            answer.Tick += (s, e) => {
                answer.Stop();
                var dialog = Application.OpenForms[Application.OpenForms.Count - 1];
                if (!accept) {
                    if (Environment.GetEnvironmentVariable("SS_TEST_RENDER") == "1") {
                        using (var bitmap = new Bitmap(dialog.Width, dialog.Height)) {
                            dialog.DrawToBitmap(bitmap, new Rectangle(Point.Empty, bitmap.Size));
                            bitmap.Save("target/link-dialog.png", System.Drawing.Imaging.ImageFormat.Png);
                        }
                    }
                    dialog.ClientSize = new Size(480, 340);
                    dialog.PerformLayout();
                    var confirm = (Button)dialog.AcceptButton;
                    Require(dialog.ClientRectangle.Contains(dialog.RectangleToClient(confirm.RectangleToScreen(confirm.ClientRectangle))), "Start out of view");
                    dialog.CancelButton.PerformClick();
                }
                else {
                    foreach (Control c in dialog.Controls[0].Controls)
                        if (c is ComboBox && c.AccessibleName == "リンク配信の画質") ((ComboBox)c).SelectedIndex = 1;
                    dialog.AcceptButton.PerformClick();
                }
            };
            answer.Start();
            link.PerformClick();
            Require(stop.Enabled && (bool)Get(app,"previewing"), "Cancel interrupted preview");
            // The integration build must use a separate loopback port outside Funnel.
            if (Environment.GetEnvironmentVariable("SS_TEST_TRANSITION") == "1") {
                Require(!LiveLink.Port.Equals(18717), "Do not use public relay");
                folder = System.IO.Path.Combine(System.IO.Path.GetTempPath(), "ss-test-" + Guid.NewGuid().ToString("N"));
                ((TextBox)Get(app, "folder")).Text = folder;
                accept = true;
                answer.Start();
                link.PerformClick();
                clock.Restart();
                var copy = (Button)Get(app,"linkCopy");
                while (!copy.Enabled && clock.ElapsedMilliseconds < 18000) { Application.DoEvents(); System.Threading.Thread.Sleep(20); }
                var active = (LiveLink)Get(app,"liveLink");
                Require(copy.Enabled && active != null && active.Light && !active.External, "Preview to link failed");
                Console.WriteLine("Synthetic preview to loopback-only 540p link passed");
            }
            answer.Dispose();
            clock.Restart();
            if (folder == null) stop.PerformClick();
            else {
                Require((TimeSpan)Get(app, "duration") == TimeSpan.FromMinutes(1), "Timer was not armed");
                app.GetType().GetField("duration", Private).SetValue(app, TimeSpan.FromMilliseconds(1));
            }
            while (poll.Enabled && clock.ElapsedMilliseconds < 12000) { Application.DoEvents(); System.Threading.Thread.Sleep(20); }
            Require(!poll.Enabled && !stop.Enabled, "Preview cleanup");
            if (folder != null) Require(limit.Value == 0, "Timer not reset");
            else limit.Value = 0;
            Require(pane.ClonePreviewFrame() == null, "Stale snapshot");
            Require(((Label)Get(app,"session")).Text == "待機中", "Idle state not restored");
            Console.WriteLine("PNG roundtrip and timer checks passed");
            if (folder != null && System.IO.Directory.Exists(folder)) {
                foreach (string path in System.IO.Directory.GetFiles(folder, "StreamSmash-*.mkv"))
                    System.IO.File.Delete(path);
                System.IO.Directory.Delete(folder);
            }
            Console.WriteLine("Studio navigation, transport visibility, idle timer and focus passed");
        }
    }
}
