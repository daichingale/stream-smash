using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.Threading;
using System.Windows.Forms;

sealed class PreviewPane : Panel
{
    readonly PictureBox picture = new PictureBox {
        BackColor = Color.FromArgb(16, 19, 25), Dock = DockStyle.Fill, SizeMode = PictureBoxSizeMode.Zoom
    };
    readonly Panel dock = new Panel { Dock = DockStyle.Fill };
    readonly Button saveFrame = new Button { Text = "PNG保存", AccessibleName = "プレビューの静止画をPNGで保存", AutoSize = true, Enabled = false };
    readonly Button detach = new Button { Text = "別ウィンドウ", AutoSize = true };
    readonly CheckBox topmost = new CheckBox { Text = "最前面", AutoSize = true, Enabled = false, Padding = new Padding(4) };
    readonly ComboBox resolution = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 100 };
    readonly NumericUpDown fps = new NumericUpDown { Minimum = 1, Maximum = 60, Value = 30, Width = 57 };
    readonly ComboBox quality = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 92 };
    readonly Label state = new Label { Text = "プレビューで映像を確認してから「リンク配信」に進めます。", Dock = DockStyle.Bottom, Height = 30 };
    Form floating;
    Form sharing;
    PictureBox sharePicture;
    PreviewFeed feed;
    Bitmap frame;
    readonly Stopwatch displayClock = new Stopwatch();
    int displayed, scheduled;
    readonly System.Windows.Forms.Timer hiddenPoll = new System.Windows.Forms.Timer();
    volatile bool polling;
    int mobileRequested;
    volatile byte[] mobileImage;
    readonly Stopwatch mobileClock = Stopwatch.StartNew();

    public PreviewPane()
    {
        Dock = DockStyle.Fill;
        Padding = new Padding(10);
        BackColor = StudioColors.Panel;
        var actions = new FlowLayoutPanel { Dock = DockStyle.Top, AutoSize = true };
        actions.Controls.AddRange(new Control[] { detach, topmost });
        resolution.Items.AddRange(new object[] { "426x240", "640x360", "960x540", "1280x720", "1920x1080" });
        resolution.SelectedIndex = 1;
        quality.Items.AddRange(new object[] { "軽量", "精細" });
        quality.SelectedIndex = 0;
        var settings = new FlowLayoutPanel { Dock = DockStyle.Bottom, AutoSize = true };
        settings.Controls.AddRange(new Control[] {
            Caption("解像度", resolution), resolution, Caption("fps", fps), fps,
            Caption("拡縮品質", quality), quality
        });
        var settingsToggle = new Button { Text = "表示設定", AutoSize = true };
        actions.Controls.Add(settingsToggle);
        actions.Controls.Add(saveFrame);
        saveFrame.Click += (sender, args) => SaveFrame();
        settings.Visible = false;
        settingsToggle.Click += (sender, args) => {
            settings.Visible = !settings.Visible;
            settingsToggle.Text = settings.Visible ? "設定を隠す" : "表示設定";
        };
        Controls.Add(dock);
        Controls.Add(state);
        Controls.Add(settings);
        Controls.Add(actions);
        dock.Controls.Add(picture);
        picture.Paint += PaintIdle;
        picture.MouseClick += (sender, args) => {
            if (args.Button == MouseButtons.Left && canStart && frame == null && StartRequested != null) StartRequested();
        };
        hiddenPoll.Tick += (sender, args) => ReadFrame();
        detach.Click += (sender, args) => {
            if (floating != null) floating.Close();
            else Detach();
        };
        topmost.CheckedChanged += (sender, args) => {
            if (floating != null) floating.TopMost = topmost.Checked;
        };
    }

    public event Action StartRequested;
    string inputLabel = "";
    bool canStart;
    public string InputLabel { set { inputLabel = value; picture.Invalidate(); } }
    public bool CanStart {
        set {
            canStart = value;
            picture.Cursor = value ? Cursors.Hand : Cursors.Default;
            picture.Invalidate();
        }
    }

    void PaintIdle(object sender, PaintEventArgs args)
    {
        if (picture.Image != null || frame != null || picture.Height < 60 || picture.Width < 100) return;
        var g = args.Graphics;
        int w = picture.Width, h = picture.Height, x = w / 2, y = h / 2;
        using (var bg = new System.Drawing.Drawing2D.LinearGradientBrush(picture.ClientRectangle,
            Color.FromArgb(15, 37, 54), Color.FromArgb(9, 16, 31), 35f))
        using (var grid = new Pen(Color.FromArgb(13, 139, 218, 226)))
        using (var ring = new Pen(Color.FromArgb(69, 127, 135), 2))
        using (var fill = new SolidBrush(StudioColors.Mint)) {
            g.FillRectangle(bg, picture.ClientRectangle);
            for (int i = x % 44; i < w; i += 44) g.DrawLine(grid, i, 0, i, h);
            for (int i = y % 44; i < h; i += 44) g.DrawLine(grid, 0, i, w, i);
            if (h >= 170) {
                for (int i = 0; i < 4; i++) {
                    int cx = (i % 2 == 0 ? 20 : w - 20), cy = i < 2 ? 20 : h - 20;
                    g.DrawLine(ring, cx, cy, cx + (cx < x ? 18 : -18), cy);
                    g.DrawLine(ring, cx, cy, cx, cy + (cy < y ? 18 : -18));
                }
            }
            if (canStart && h >= 120) {
                g.SmoothingMode = System.Drawing.Drawing2D.SmoothingMode.AntiAlias;
                int top = y - 48;
                g.DrawEllipse(ring, x - 30, top, 60, 60);
                g.FillEllipse(fill, x - 24, top + 6, 48, 48);
                g.FillPolygon(Brushes.MidnightBlue, new[] { new Point(x - 6, top + 20), new Point(x + 10, top + 30), new Point(x - 6, top + 40) });
                y += 27;
            }
        }
        var flags = TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter | TextFormatFlags.EndEllipsis;
        TextRenderer.DrawText(g, canStart ? "クリックしてプレビュー" : "プレビュー停止中", Font,
            new Rectangle(0, y - 12, w, 24), Color.White, flags);
        if (h >= 170) TextRenderer.DrawText(g, inputLabel, Font,
            new Rectangle(0, y + 12, w, 24), StudioColors.Mint, flags);
    }

    static Label Caption(string title, Control field)
    {
        field.AccessibleName = title;
        return new Label { Text = title, AutoSize = true, Margin = new Padding(3, 6, 3, 3) };
    }

    public bool SettingsEnabled
    {
        set { resolution.Enabled = fps.Enabled = quality.Enabled = value; }
    }

    public string[] Arguments()
    {
        return new[] {
            "--preview-port", feed.Port.ToString(), "--preview-bgr24", "--preview-size", resolution.Text,
            "--preview-fps", fps.Value.ToString(), "--preview-quality", quality.SelectedIndex == 0 ? "84" : "95"
        };
    }

    public void StoreSettings(Dictionary<string, string> values)
    {
        values["monitorResolution"] = resolution.Text;
        values["monitorFps"] = fps.Value.ToString();
        values["monitorQuality"] = quality.Text;
    }

    public void RestoreSettings(Dictionary<string, string> values)
    {
        string value;
        int rate;
        if (values.TryGetValue("monitorResolution", out value) && resolution.Items.Contains(value)) resolution.SelectedItem = value;
        if (values.TryGetValue("monitorQuality", out value) && quality.Items.Contains(value)) quality.SelectedItem = value;
        if (values.TryGetValue("monitorFps", out value) && int.TryParse(value, out rate) && rate >= 1 && rate <= 60) fps.Value = rate;
    }

    internal Bitmap ClonePreviewFrame()
    {
        return picture.Image == null ? null : (Bitmap)picture.Image.Clone();
    }

    void SaveFrame()
    {
        // Freeze only on click. The feed keeps updating while the dialog is open.
        using (var snapshot = ClonePreviewFrame()) {
            if (snapshot == null) return;
            using (var dialog = new SaveFileDialog {
                Title = "プレビューの静止画を保存", Filter = "PNG 画像 (*.png)|*.png",
                DefaultExt = "png", OverwritePrompt = true, RestoreDirectory = true,
                FileName = "StreamSmash-" + DateTime.Now.ToString("yyyyMMdd-HHmmss-fff") + ".png"
            }) {
                if (dialog.ShowDialog(FindForm()) != DialogResult.OK) return;
                try {
                    snapshot.Save(dialog.FileName, ImageFormat.Png);
                } catch (Exception error) {
                    if (!(error is System.IO.IOException || error is UnauthorizedAccessException
                        || error is System.Runtime.InteropServices.ExternalException || error is ArgumentException)) throw;
                    MessageBox.Show(FindForm(), "画像を保存できませんでした。別の保存先を選んでください。",
                        "PNG保存", MessageBoxButtons.OK, MessageBoxIcon.Warning);
                }
            }
        }
    }

    void Detach()
    {
        floating = new Form {
            Text = "Stream Smash — 配信プレビュー",
            ClientSize = new Size(640, 360), MinimumSize = new Size(240, 160),
            StartPosition = FormStartPosition.CenterParent, TopMost = topmost.Checked
        };
        floating.Controls.Add(picture);
        floating.FormClosed += (sender, args) => {
            dock.Controls.Add(picture);
            floating = null;
            detach.Text = "別ウィンドウ";
            topmost.Enabled = false;
        };
        detach.Text = "メイン画面に戻す";
        topmost.Enabled = true;
        floating.Show(FindForm());
    }

    public void ShowShareWindow()
    {
        if (sharing != null) {
            if (sharing.WindowState == FormWindowState.Minimized) sharing.WindowState = FormWindowState.Normal;
            sharing.Activate();
            return;
        }
        sharing = new Form {
            Text = "Stream Smash - 画面共有",
            ClientSize = new Size(960, 540), MinimumSize = new Size(320, 200),
            StartPosition = FormStartPosition.CenterScreen, ShowInTaskbar = true
        };
        sharePicture = new PictureBox {
            Dock = DockStyle.Fill, BackColor = Color.Black, SizeMode = PictureBoxSizeMode.Zoom,
            Image = picture.Image
        };
        sharing.Controls.Add(sharePicture);
        sharing.FormClosed += (sender, args) => {
            sharePicture.Image = null;
            sharePicture = null;
            sharing = null;
        };
        // Expose an independent window to the screen-sharing picker.
        sharing.Show();
    }

    public void Begin()
    {
        End();
        var dimensions = resolution.Text.Split('x');
        int width = int.Parse(dimensions[0]), height = int.Parse(dimensions[1]);
        hiddenPoll.Interval = Math.Max(100, 1000 / (int)fps.Value);
        feed = new PreviewFeed(width, height, QueueFrame);
        frame = new Bitmap(width, height, PixelFormat.Format24bppRgb);
        displayed = 0;
        displayClock.Reset();
        state.Text = "映像を待っています…";
    }

    void QueueFrame()
    {
        // Keep draining the socket, but skip cross-thread UI work for hidden frames.
        if (polling || Interlocked.Exchange(ref scheduled, 1) != 0) return;
        try {
            BeginInvoke((MethodInvoker)delegate {
                Interlocked.Exchange(ref scheduled, 0);
                if (!IsDisposed) ReadFrame();
            });
        } catch (InvalidOperationException) {
            Interlocked.Exchange(ref scheduled, 0);
        }
    }

    static bool IsShowing(Control screen)
    {
        if (screen == null || !screen.Visible) return false;
        var window = screen.FindForm();
        return window != null && window.WindowState != FormWindowState.Minimized
            && (window.Owner == null || window.Owner.WindowState != FormWindowState.Minimized);
    }

    bool NeedsMobileFrame()
    {
        return mobileClock.ElapsedMilliseconds >= 850
            && Interlocked.CompareExchange(ref mobileRequested, 0, 0) != 0;
    }

    void ReadFrame()
    {
        if (feed == null) return;
        bool mainVisible = IsShowing(picture);
        bool sharingVisible = IsShowing(sharePicture);
        // Poll only while hidden so a restore or mobile request can use the
        // latest buffered frame even if no further network data arrives.
        bool hidden = !mainVisible && !sharingVisible && !feed.Disconnected;
        if (polling != hidden) {
            polling = hidden;
            hiddenPoll.Enabled = hidden;
        }
        bool mobileDue = NeedsMobileFrame();
        if ((mainVisible || sharingVisible || mobileDue) && feed.ReadLatest(frame)) {
            if (mainVisible) {
                if (picture.Image == null) {
                    picture.Image = frame;
                    saveFrame.Enabled = true;
                }
                picture.Invalidate();
            }
            if (sharingVisible) {
                if (sharePicture.Image == null) sharePicture.Image = frame;
                sharePicture.Invalidate();
            }
            if (mainVisible || sharingVisible) {
                if (!displayClock.IsRunning) {
                    state.Text = "出力プレビュー";
                    displayClock.Start();
                }
                displayed++;
            }
            if (mobileDue && Interlocked.Exchange(ref mobileRequested, 0) != 0) {
                using (var thumbnail = new Bitmap(320, 180))
                using (var graphics = Graphics.FromImage(thumbnail))
                using (var jpeg = new System.IO.MemoryStream()) {
                    graphics.Clear(Color.Black);
                    var scale = Math.Min(320.0 / frame.Width, 180.0 / frame.Height);
                    int width = Math.Max(1, (int)(frame.Width * scale)), height = Math.Max(1, (int)(frame.Height * scale));
                    graphics.DrawImage(frame, (320 - width) / 2, (180 - height) / 2, width, height);
                    thumbnail.Save(jpeg, ImageFormat.Jpeg);
                    mobileImage = jpeg.ToArray();
                }
                mobileClock.Restart();
            }
        }
        if (feed.Disconnected) {
            state.Text = "プレビュー接続が終了しました。";
        } else if (!mainVisible && !sharingVisible) {
            displayClock.Reset();
            displayed = 0;
        } else if (displayClock.ElapsedMilliseconds >= 1000) {
            state.Text = string.Format("出力プレビュー  •  表示更新 {0:F1} fps", displayed / displayClock.Elapsed.TotalSeconds);
            displayed = 0;
            displayClock.Restart();
        }
    }

    public void End()
    {
        hiddenPoll.Stop();
        polling = false;
        if (feed != null) feed.Dispose();
        feed = null;
        saveFrame.Enabled = false;
        picture.Image = null;
        if (sharePicture != null) sharePicture.Image = null;
        if (frame != null) frame.Dispose();
        frame = null;
        ClearMobile();
        state.Text = "プレビューで映像を確認してから「リンク配信」に進めます。";
    }

    public byte[] MobileImage()
    {
        Interlocked.Exchange(ref mobileRequested, 1);
        return mobileImage;
    }

    public void ClearMobile()
    {
        Interlocked.Exchange(ref mobileRequested, 0);
        mobileImage = null;
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing) {
            End();
            hiddenPoll.Dispose();
            if (floating != null) floating.Close();
            if (sharing != null) sharing.Close();
        }
        base.Dispose(disposing);
    }
}
