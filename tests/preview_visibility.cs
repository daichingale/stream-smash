using System;
using System.Diagnostics;
using System.Drawing;
using System.Net.Sockets;
using System.Reflection;
using System.Threading;
using System.Windows.Forms;

static class PreviewVisibilityTest
{
    static T Field<T>(PreviewPane pane, string name)
    {
        return (T)typeof(PreviewPane).GetField(name, BindingFlags.Instance | BindingFlags.NonPublic).GetValue(pane);
    }

    static void Until(Func<bool> expected, string reason)
    {
        var elapsed = Stopwatch.StartNew();
        while (elapsed.ElapsedMilliseconds < 3000) {
            Application.DoEvents();
            if (expected()) return;
            Thread.Sleep(10);
        }
        throw new Exception(reason);
    }

    static void Pump(int milliseconds)
    {
        var elapsed = Stopwatch.StartNew();
        while (elapsed.ElapsedMilliseconds < milliseconds) {
            Application.DoEvents();
            Thread.Sleep(10);
        }
    }

    static void WriteFrame(TcpClient client, byte value)
    {
        var bytes = new byte[640 * 360 * 3];
        for (int i = 0; i < bytes.Length; i++) bytes[i] = value;
        client.GetStream().Write(bytes, 0, bytes.Length);
    }

    [STAThread]
    static void Main()
    {
        using (var host = new Form())
        using (var pane = new PreviewPane())
        using (var client = new TcpClient()) {
            host.Controls.Add(pane);
            host.Show();
            Application.DoEvents();
            pane.Begin();
            client.Connect("127.0.0.1", Field<PreviewFeed>(pane, "feed").Port);
            var frame = Field<Bitmap>(pane, "frame");
            Func<int> pixel = () => frame.GetPixel(13, 17).R;

            WriteFrame(client, 40);
            Until(() => pixel() == 40, "Visible preview did not receive the first frame.");

            host.WindowState = FormWindowState.Minimized;
            Pump(120);
            // Drive several new frames while hidden; the bitmap must remain untouched.
            for (int value = 50; value < 60; value++) WriteFrame(client, (byte)value);
            Pump(400);
            if (pixel() != 40) throw new Exception("Hidden preview copied a frame without any consumer.");

            if (!Field<bool>(pane, "polling")) throw new Exception("Hidden preview still driven by frame callbacks.");
            var queue = (Action)Delegate.CreateDelegate(typeof(Action), pane, "QueueFrame");
            for (int i = 0; i < 60; i++) queue();
            if (Field<int>(pane, "scheduled") != 0) throw new Exception("Hidden frames posted UI work.");

            pane.ShowShareWindow();
            Until(() => pixel() == 59 && !Field<bool>(pane, "polling"),
                "Sharing did not pick up the buffered frame before the next packet.");
            WriteFrame(client, 85);
            Until(() => pixel() == 85, "Independent share window did not receive frames while the main window was minimized.");
            var sharePicture = Field<PictureBox>(pane, "sharePicture");
            if (sharePicture.Image != frame) throw new Exception("Sharing window did not display the incoming bitmap.");
            Field<Form>(pane, "sharing").Close();

            Pump(900);
            pane.MobileImage();
            WriteFrame(client, 105);
            Until(() => pixel() == 105 && Field<byte[]>(pane, "mobileImage") != null,
                "Mobile thumbnail did not update while the main window was minimized.");
            WriteFrame(client, 125);
            Pump(350);
            if (pixel() != 105) throw new Exception("Mobile preview was updated without another request.");

            host.WindowState = FormWindowState.Normal;
            Until(() => pixel() == 125 && !Field<bool>(pane, "polling"),
                "Restoring did not display the buffered frame.");
            WriteFrame(client, 150);
            Until(() => pixel() == 150, "Preview did not resume after restoring the main window.");
            host.WindowState = FormWindowState.Minimized;
            Pump(120);
            WriteFrame(client, 180);
            Until(() => Field<bool>(pane, "polling"), "Hidden polling did not restart.");
            pane.End();
            if (Field<System.Windows.Forms.Timer>(pane, "hiddenPoll").Enabled)
                throw new Exception("Polling continued after stopping the preview.");
            Console.WriteLine("Skipped 60 hidden UI callbacks. Sharing, mobile thumbnails, restore and stop passed.");
        }
    }
}
