using System;
using System.Drawing;
using System.IO;
using System.Media;
using System.Windows.Forms;

static class CaptureFixture
{
    static byte[] Tone(double hz)
    {
        const int rate = 44100, duration = 2;
        const int count = rate * duration;
        using (var bytes = new MemoryStream())
        using (var writer = new BinaryWriter(bytes)) {
            writer.Write(new[] { (byte)'R', (byte)'I', (byte)'F', (byte)'F' });
            writer.Write(36 + count * 2);
            writer.Write(new byte[] { 87, 65, 86, 69, 102, 109, 116, 32 });
            writer.Write(16); writer.Write((short)1); writer.Write((short)1);
            writer.Write(rate); writer.Write(rate * 2); writer.Write((short)2); writer.Write((short)16);
            writer.Write(new byte[] { 100, 97, 116, 97 }); writer.Write(count * 2);
            for (int i = 0; i < count; i++) writer.Write((short)(5200 * Math.Sin(2 * Math.PI * i * hz / rate)));
            return bytes.ToArray();
        }
    }

    [STAThread]
    static void Main(string[] args)
    {
        bool chosen = args[0] == "selected";
        using (var form = new Form { Text = chosen ? "Stream Smash e2e - selected blue" : "Stream Smash e2e - excluded red",
            Left = chosen ? 50 : 320, Top = chosen ? 50 : 200, ClientSize = new Size(640, 360),
            StartPosition = FormStartPosition.Manual, BackColor = chosen ? Color.RoyalBlue : Color.Red })
        using (var stream = new MemoryStream(Tone(chosen ? 523 : 907)))
        using (var player = new SoundPlayer(stream))
        using (var repaint = new Timer { Interval = 65 })
        {
            int step = 0;
            repaint.Tick += (sender, evt) => { step = (step + 8) % 550; form.Invalidate(); };
            form.Paint += (sender, evt) => evt.Graphics.FillRectangle(Brushes.White, step, 42, 25, 12);
            form.Shown += (sender, evt) => {
                player.PlayLooping();
                int pid = System.Diagnostics.Process.GetCurrentProcess().Id;
                File.WriteAllText(args[1], unchecked((ulong)form.Handle.ToInt64()) + ":" + pid);
                repaint.Start();
            };
            Application.Run(form);
            player.Stop();
        }
    }
}
