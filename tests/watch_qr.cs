using System;
using System.Reflection;
using System.Drawing;
using System.Windows.Forms;
using System.IO;

class WatchQrTest
{
    const BindingFlags Flags = BindingFlags.Instance | BindingFlags.NonPublic;
    static object Field(object obj, string key) { return obj.GetType().GetField(key, Flags).GetValue(obj); }
    static void Set(object obj, string key, object value) { obj.GetType().GetField(key, Flags).SetValue(obj, value); }
    static void Require(bool ok) { if (!ok) throw new Exception("Watch QR check failed"); }
    [STAThread]
    static void Main()
    {
        string dir = Path.Combine("target", "watch-qr-test");
        Directory.CreateDirectory(dir);
        foreach (int n in new int[] { 51, 53, 54, 126, 192, 193, 350, 367 }) {
            string url = "https://example.org/".PadRight(n, 'a');
            using (var bmp = PairingQr.Draw(url)) bmp.Save(Path.Combine(dir, n + ".png"), System.Drawing.Imaging.ImageFormat.Png);
        }
        try { PairingQr.Draw(new string('a', 368)); throw new Exception("overflow"); }
        catch (ArgumentException) {}
        using (var app = new StreamSmashWindow(false)) {
            Action update = () => app.GetType().GetMethod("UpdateLinkActions", Flags).Invoke(app, null);
            var button = (Button)Field(app, "linkQr");
            var local = new LiveLink("", false);
            Require(local.VideoSize == "1280x720" && local.VideoKbps == "1800");
            Set(local, "ready", true);
            Set(app, "liveLink", local);
            update();
            Require(!button.Enabled && ((Button)Field(app, "linkCopy")).Enabled);
            var timer = new Timer { Interval = 150 };
            timer.Tick += (sender, args) => {
                timer.Stop();
                var dialog = Application.OpenForms[Application.OpenForms.Count - 1];
                foreach (Control c in dialog.Controls[0].Controls) {
                    if (c is ComboBox && c.AccessibleName == "リンク配信の画質") ((ComboBox)c).SelectedIndex = 1;
                    if (c is CheckBox && c.Text.Contains("QR")) ((CheckBox)c).Checked = true;
                }
                dialog.AcceptButton.PerformClick();
            };
            timer.Start();
            var link = LiveLink.Configure(app, new TextBox { Text = "https://stream.example.org:10000" },
                new TextBox(), "", true, false, false);
            timer.Dispose();
            Require(link.External && link.ShowQrOnReady && link.VideoSize == "960x540" && link.VideoKbps == "950");
            Set(app, "liveLink", link);
            update();
            Require(!button.Enabled && Field(app, "qrWindow") == null);
            Set(link, "ready", true);
            update();
            var window = (Form)Field(app, "qrWindow");
            Require(window.Visible && button.Enabled);
            bool copied = false;
            app.CopyQrImage = image => {
                image.Save(Path.Combine(dir, "copy.png"), System.Drawing.Imaging.ImageFormat.Png);
                copied = true;
            };
            ((Button)window.Controls.Find("copyQrImage", true)[0]).PerformClick();
            Require(copied);
            foreach (Control c in window.Controls)
                if (c is PictureBox) ((PictureBox)c).Image.Save(Path.Combine(dir, "watch.png"), System.Drawing.Imaging.ImageFormat.Png);
            File.WriteAllText(Path.Combine(dir, "watch.txt"), link.Url);
            window.Close();
            update();
            Require(Field(app, "qrWindow") == null);
            app.GetType().GetMethod("ShowWatchQr", Flags).Invoke(app, null);
            Require(((Form)Field(app, "qrWindow")).Visible);
            Set(app, "stopping", true);
            update();
            Require(!button.Enabled && Field(app, "qrWindow") == null);
            Set(app, "liveLink", null);
            update();
            Console.WriteLine("Local, pending, ready, manual reopen and stop passed.");
        }
    }
}
