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
            ((Button)Get(app, "previewButton")).PerformClick();
            var poll = (Timer)Get(app, "timer");
            Require(poll.Enabled, "Engine polling disabled");
            var stop = (Button)Get(app, "stop");
            var clock = System.Diagnostics.Stopwatch.StartNew();
            while (clock.ElapsedMilliseconds < 1800) { Application.DoEvents(); System.Threading.Thread.Sleep(20); }
            Require(stop.Enabled, "Preview stopped unexpectedly");
            stop.PerformClick();
            while (poll.Enabled && clock.ElapsedMilliseconds < 12000) { Application.DoEvents(); System.Threading.Thread.Sleep(20); }
            Require(!poll.Enabled && !stop.Enabled, "Preview cleanup");
            Console.WriteLine("Studio navigation, transport visibility, idle timer and focus passed");
        }
    }
}
