using System;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.Net;
using System.Security.Cryptography;
using System.Threading;
using System.Windows.Forms;

sealed class LiveLink
{
    public const int Port = 18717;
    readonly string origin;
    public readonly string Token;
    public readonly bool GameAudio;
    public readonly bool External;
    public bool ShowQrOnReady;
    public readonly bool Light;
    public string VideoSize { get { return Light ? "960x540" : "1280x720"; } }
    public string VideoKbps { get { return Light ? "950" : "1800"; } }
    volatile bool ready;
    volatile bool localReady;
    volatile bool pending;
    DateTime nextCheck;
    public bool Ready { get { return ready; } }
    public bool AwaitingExternal { get { return External && localReady && !ready; } }
    public string Url { get { return origin + "/watch/" + Token + "/"; } }

    public LiveLink(string origin, bool gameAudio, bool light = false)
    {
        External = !string.IsNullOrEmpty(origin);
        this.origin = External ? origin : "http://127.0.0.1:" + Port.ToString(CultureInfo.InvariantCulture);
        GameAudio = gameAudio;
        Light = light;
        var bytes = new byte[32];
        using (var random = RandomNumberGenerator.Create()) random.GetBytes(bytes);
        Token = BitConverter.ToString(bytes).Replace("-", "").ToLowerInvariant();
    }

    static bool PlaylistReady(string url, bool external)
    {
        try {
            // An explicitly configured HTTPS entry must present a trusted certificate.
            // TCP errors are retried by the next probe; redirects are never followed.
            if (external && ServicePointManager.SecurityProtocol != 0)
                ServicePointManager.SecurityProtocol |= (SecurityProtocolType)3072;
            var request = (HttpWebRequest)WebRequest.Create(url);
            request.Method = "GET";
            request.Timeout = external ? 2600 : 850;
            request.ReadWriteTimeout = request.Timeout;
            if (!external) request.Proxy = null;
            request.AllowAutoRedirect = false;
            request.KeepAlive = false;
            using (var reply = (HttpWebResponse)request.GetResponse()) {
                if (reply.StatusCode != HttpStatusCode.OK || reply.ContentType != "application/vnd.apple.mpegurl"
                    || reply.ContentLength < 1 || reply.ContentLength > 4096) return false;
                using (var body = new StreamReader(reply.GetResponseStream())) {
                    string line;
                    int segments = 0;
                    while ((line = body.ReadLine()) != null && segments < 3)
                        if (line.StartsWith("#EXTINF:", StringComparison.Ordinal)) segments++;
                    return segments >= 3;
                }
            }
        } catch (WebException) { return false; }
        catch (IOException) { return false; }
    }

    public void Probe()
    {
        if (ready || pending || DateTime.UtcNow < nextCheck) return;
        pending = true;
        nextCheck = DateTime.UtcNow.AddSeconds(1);
        ThreadPool.QueueUserWorkItem(_ => {
            try {
                localReady = PlaylistReady("http://127.0.0.1:" + Port.ToString(CultureInfo.InvariantCulture)
                    + "/watch/" + Token + "/live.m3u8", false);
                ready = localReady && (!External || PlaylistReady(Url + "live.m3u8", true));
            } finally { pending = false; }
        });
    }

    public static bool ValidOrigin(string text, out string origin)
    {
        origin = "";
        if (string.IsNullOrWhiteSpace(text)) return true;
        Uri uri;
        if (!Uri.TryCreate(text.Trim(), UriKind.Absolute, out uri) || uri.Scheme != "https"
            || uri.HostNameType != UriHostNameType.Dns || uri.IsLoopback || !uri.Host.Contains(".")
            || uri.UserInfo.Length != 0 || uri.Query.Length != 0 || uri.Fragment.Length != 0 || uri.AbsolutePath != "/")
            return false;
        origin = uri.GetLeftPart(UriPartial.Authority);
        return true;
    }

    static Label Section(string text)
    {
        return new Label { Text = text, Tag = "section", AutoSize = true,
            Margin = new Padding(3, 10, 3, 2), Font = new Font("Segoe UI", 10, FontStyle.Bold) };
    }

    public static LiveLink Configure(IWin32Window owner, TextBox savedOrigin, TextBox approvedAudio, string inputAudio, bool testTone, bool windowMode, bool gameAudio, bool hasOverlay = false, bool hasCamera = false)
    {
        var area = owner == null ? SystemInformation.WorkingArea : Screen.FromHandle(owner.Handle).WorkingArea;
        using (var dialog = new Form { Text = "リンク配信", StartPosition = FormStartPosition.CenterParent,
            FormBorderStyle = FormBorderStyle.FixedDialog, ShowInTaskbar = false, MaximizeBox = false, MinimizeBox = false,
            ClientSize = new Size(Math.Min(550, Math.Max(340, area.Width - 40)), Math.Min(hasCamera || hasOverlay ? 576 : 524, Math.Max(290, area.Height - 80))), Font = new Font("Segoe UI", 10) })
        {
            int fieldWidth = dialog.ClientSize.Width - 46 - SystemInformation.VerticalScrollBarWidth;
            var flow = new FlowLayoutPanel { Dock = DockStyle.Fill, BackColor = StudioColors.Panel, Padding = new Padding(17, 8, 17, 12), FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoScroll = true };
            var address = new TextBox { Width = fieldWidth, Text = savedOrigin.Text, AccessibleName = "外部視聴用 HTTPS アドレス" };
            bool dedicated = !string.IsNullOrWhiteSpace(inputAudio)
                && !System.Text.RegularExpressions.Regex.IsMatch(inputAudio,
                    "microphone|マイク|stereo mix|ステレオ.?ミ(キ|ッ)|loopback|desktop audio|what u hear",
                    System.Text.RegularExpressions.RegexOptions.IgnoreCase | System.Text.RegularExpressions.RegexOptions.CultureInvariant);
            var game = new CheckBox { Text = testTone ? "合成テスト音を配信する" : windowMode ? "選んだゲームの音だけ配信する" : "選んだ機器のゲーム音だけ配信する",
                AutoSize = true, Enabled = dedicated || testTone || windowMode, Checked = dedicated || testTone || (windowMode && gameAudio) };
            var details = new Label { AutoSize = true, MaximumSize = new Size(fieldWidth, 0),
                Text = testTone ? "テスト音はこのチェックを外すと配信されません。"
                    : windowMode ? "選んだゲームだけを取り込みます。PC全体・マイク・別のLINEアプリの音は取り込みません。"
                    : dedicated ? "選択中: " + inputAudio + "\r\nHDMIキャプチャーなどのゲーム専用音声だけを選んでください。PC全体・マイク・ステレオミキサーは使わないでください。"
                    : "ゲーム専用の音声機器が未選択です。このままでは映像のみになります。" };
            var actions = new FlowLayoutPanel { Dock = DockStyle.Bottom, AutoSize = true,
                FlowDirection = FlowDirection.RightToLeft, Padding = new Padding(10, 8, 17, 8),
                BackColor = StudioColors.Background };
            var setup = new Button { Text = "外部視聴を設定", AutoSize = true };
            var setupState = new Label { Text = string.IsNullOrWhiteSpace(savedOrigin.Text)
                ? "初回は「外部視聴を設定」を押してください。空欄ならこのPCだけで試せます。"
                : "保存済みのアドレスを使います。配信開始時に接続を確認します。",
                AutoSize = true, MaximumSize = new Size(fieldWidth, 0) };
            var profile = new ComboBox { Width = fieldWidth, DropDownStyle = ComboBoxStyle.DropDownList, AccessibleName = "リンク配信の画質" };
            profile.Items.AddRange(new object[] { "標準     720p  /  30 fps     映像 1.8 Mbps", "軽量     540p  /  30 fps     映像 0.95 Mbps" });
            profile.SelectedIndex = 0;
            var profileHint = new Label { AutoSize = true, MaximumSize = new Size(fieldWidth, 0) };
            EventHandler explain = (sender, args) => profileHint.Text = profile.SelectedIndex == 0
                ? "画質を優先します。読み込みが遅いときは「軽量」をお試しください。"
                : "通信量を抑えます。配信と同時に保存する録画も540pになります。";
            profile.SelectedIndexChanged += explain;
            explain(null, EventArgs.Empty);
            var showQr = new CheckBox { Text = "視聴リンクの準備ができたらQRコードを表示", AutoSize = true };
            EventHandler updateQr = (sender, args) => {
                string origin;
                showQr.Enabled = ValidOrigin(address.Text, out origin) && origin.Length > 0;
                if (!showQr.Enabled) showQr.Checked = false;
            };
            address.TextChanged += updateQr;
            updateQr(null, EventArgs.Empty);
            var confirm = new Button { Text = "リンク配信を開始", AutoSize = true };
            var cancel = new Button { Text = "キャンセル", DialogResult = DialogResult.Cancel, AutoSize = true };
            LiveLink selection = null;
            bool settingUp = false;
            dialog.FormClosing += (sender, args) => { if (settingUp) args.Cancel = true; };
            setup.Click += async (sender, args) => {
                settingUp = true;
                setup.Enabled = address.Enabled = confirm.Enabled = cancel.Enabled = false;
                try {
                    string configured = await FunnelSetup.Configure(dialog, note => {
                        if (!dialog.IsDisposed) setupState.Text = note;
                    });
                    if (!dialog.IsDisposed && !string.IsNullOrEmpty(configured)) address.Text = configured;
                } catch (System.ComponentModel.Win32Exception) {
                    if (!dialog.IsDisposed) setupState.Text = "Windowsの許可がなかったため設定しませんでした。";
                } catch (InvalidOperationException) {
                    if (!dialog.IsDisposed) setupState.Text = "設定を確認できません。Tailscaleを更新してからお試しください。";
                } catch (ArgumentException) {
                    if (!dialog.IsDisposed) setupState.Text = "Tailscaleの設定形式を読み取れませんでした。";
                } finally {
                    settingUp = false;
                    if (!dialog.IsDisposed) setup.Enabled = address.Enabled = confirm.Enabled = cancel.Enabled = true;
                }
            };
            confirm.Click += (sender, args) => {
                string origin;
                if (!ValidOrigin(address.Text, out origin)) {
                    MessageBox.Show(dialog, "公開 HTTPS アドレスだけを入力してください（例: https://配信PCのホスト名:10000）。パスや鍵は不要です。", "アドレスを確認");
                    address.Focus();
                    return;
                }
                if (game.Checked && !testTone && !windowMode && !string.Equals(approvedAudio.Text, inputAudio, StringComparison.Ordinal) && MessageBox.Show(dialog,
                    "選択した機器の音が、そのまま配信に入ります。LINEやマイクの音を含まない、ゲーム専用の入力ですか？",
                    "ゲーム音の確認", MessageBoxButtons.YesNo, MessageBoxIcon.Warning, MessageBoxDefaultButton.Button2) != DialogResult.Yes) return;
                if (game.Checked && !testTone && !windowMode) approvedAudio.Text = inputAudio;
                selection = new LiveLink(origin, game.Checked, profile.SelectedIndex == 1) { ShowQrOnReady = showQr.Checked };
                savedOrigin.Text = origin;
                dialog.DialogResult = DialogResult.OK;
            };
            actions.Controls.AddRange(new Control[] { confirm, cancel });
            flow.Controls.Add(new Label { Text = "視聴リンクを作成", AutoSize = true, Font = new Font("Segoe UI Semibold", 15) });
            if (hasCamera || hasOverlay) {
                string layers = hasCamera && hasOverlay ? "サブカメラとPNG" : hasCamera ? "サブカメラ" : "PNG";
                flow.Controls.Add(new Label { AutoSize = true, BackColor = Color.FromArgb(255, 239, 203),
                    MaximumSize = new Size(fieldWidth, 0), Padding = new Padding(8),
                    Text = layers + "も配信されます。変更するには「入力」の「画面の合成」を開いてください。" });
            }
            flow.Controls.Add(Section("画質"));
            flow.Controls.Add(profile);
            flow.Controls.Add(profileHint);
            flow.Controls.Add(Section("配信する音声"));
            flow.Controls.Add(game);
            flow.Controls.Add(details);
            flow.Controls.Add(Section("外部視聴用 HTTPS アドレス"));
            flow.Controls.Add(address);
            flow.Controls.Add(setup);
            flow.Controls.Add(setupState);
            flow.Controls.Add(showQr);
            flow.Controls.Add(new Label { Text = "リンクを知っている人は誰でも視聴できます。配信を止めるとリンクは無効になります。",
                AutoSize = true, MaximumSize = new Size(fieldWidth, 0), Margin = new Padding(3, 8, 3, 3) });
            // Keep the actions visible while the settings scroll independently.
            dialog.Controls.Add(flow);
            dialog.Controls.Add(actions);
            dialog.AcceptButton = confirm;
            dialog.CancelButton = cancel;
            StudioColors.Apply(dialog);
            StudioColors.Primary(confirm);
            return dialog.ShowDialog(owner) == DialogResult.OK ? selection : null;
        }
    }
}
