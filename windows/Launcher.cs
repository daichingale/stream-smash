using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Globalization;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Web.Script.Serialization;
using System.Windows.Forms;

sealed class StreamSmashWindow : Form
{
    static readonly string Engine = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "stream-smash.exe");
    readonly ComboBox mode = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList };
    readonly ComboBox source = new ComboBox();
    readonly ComboBox audio = new ComboBox();
    readonly TextBox mediaFile = new TextBox();
    readonly ComboBox gameWindow = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, AccessibleName = "配信するゲームのウィンドウ" };
    readonly CheckBox gameAudio = new CheckBox { Text = "選んだゲームの音だけ", Checked = true, AutoSize = true, Dock = DockStyle.Top };
    readonly Button refreshWindows = new Button { Text = "ウィンドウを更新", AutoSize = true };
    readonly ComboBox resolution = new ComboBox();
    readonly ComboBox captureResolution = new ComboBox();
    readonly ComboBox videoPreset = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList };
    readonly ComboBox encoderChoice = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList };
    readonly ComboBox backendChoice = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList };
    readonly NumericUpDown bitrate = new NumericUpDown { Minimum = 500, Maximum = 100000, Increment = 500, Value = 12000, ThousandsSeparator = true };
    readonly ComboBox buffer = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList };
    readonly NumericUpDown fps = new NumericUpDown { Minimum = 1, Maximum = 120, Value = 60 };
    readonly TextBox folder = new TextBox { Text = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyVideos), "Stream Smash") };
    readonly TextBox rtmp = new TextBox { UseSystemPasswordChar = true };
    readonly Button browse = new Button { Text = "動画を選ぶ", AutoSize = true };
    readonly Button devices = new Button { Text = "機器を検索", AutoSize = true };
    readonly Button chooseFolder = new Button { Text = "保存先を選ぶ", AutoSize = true };
    readonly CheckBox audioPeaks = new CheckBox { Text = "音の盛り上がりを自動保存", AutoSize = true, Margin = new Padding(12, 7, 3, 3) };
    readonly Button start = new Button { Text = "録画開始", AutoSize = true, BackColor = Color.FromArgb(220, 232, 255) };
    readonly Button stop = new Button { Text = "停止", AutoSize = true };
    readonly Button save = new Button { Text = "見せ場を保存（F8）", AutoSize = true };
    readonly Button markers = new Button { Text = "試合マーカー", AutoSize = true };
    readonly Button makeShort = new Button { Text = "ショート動画を作る", AutoSize = true };
    readonly Button convertFile = new Button { Text = "ファイルを変換", AutoSize = true };
    readonly Button interpolate = new Button { Text = "AI補間で書き出す", AutoSize = true };
    readonly CheckBox autoShort = new CheckBox { Text = "録画停止後にショートを自動作成", AutoSize = true };
    readonly ContextMenuStrip markerMenu = new ContextMenuStrip();
    readonly Button openClip = new Button { Text = "最新クリップを開く", AutoSize = true, Enabled = false };
    readonly Button previewButton = new Button { Text = "プレビュー開始", AutoSize = true };
    readonly CheckBox livePreview = new CheckBox { Text = "録画・配信中も表示", Checked = true, AutoSize = true };
    readonly TextBox overlay = new TextBox { ReadOnly = true };
    readonly Button chooseOverlay = new Button { Text = "PNGを選ぶ", AutoSize = true };
    readonly Button clearOverlay = new Button { Text = "解除", AutoSize = true };
    readonly NumericUpDown opacity = new NumericUpDown { Minimum = 0, Maximum = 100, Value = 100 };
    readonly TextBox cameraUrl = new TextBox();
    readonly NumericUpDown volume = new NumericUpDown { Minimum = 0, Maximum = 100, Value = 100 };
    readonly ProgressBar audioLevel = new ProgressBar { Minimum = 0, Maximum = 60, Width = 108 };
    readonly PreviewPane preview = new PreviewPane();
    readonly Button shareWindow = new Button { Text = "画面共有ウィンドウ", AutoSize = true };
    readonly TextBox liveOrigin = new TextBox(), liveApprovedAudio = new TextBox();
    readonly Button linkStart = new Button { Text = "リンク配信", AutoSize = true };
    readonly Button linkQr = new Button { Text = "視聴QR", AutoSize = true, Enabled = false };
    Form qrWindow;
    internal Action<Image> CopyQrImage = Clipboard.SetImage;
    readonly Button linkCopy = new Button { Text = "視聴リンクをコピー", AutoSize = true, Enabled = false };
    LiveLink pendingLink, liveLink;
    readonly Button phone = new Button { Text = "スマホリモコン", AutoSize = true };
    readonly Label resourceUsage = new Label {
        Text = "Stream Smash の CPU・メモリを計測中…", AutoSize = true,
        Padding = new Padding(9, 5, 9, 5), BackColor = StudioColors.Panel
    };
    readonly Label status = new Label { Text = "準備完了", AutoSize = true, Margin = new Padding(3, 5, 3, 5) };
    readonly Label clipStatus = new Label { AutoSize = true, Margin = new Padding(3, 0, 3, 5) };
    readonly Label encoderStatus = new Label { AutoSize = true, Margin = new Padding(3, 0, 3, 5) };
    readonly TextBox activity = new TextBox { Multiline = true, ReadOnly = true, ScrollBars = ScrollBars.Both, WordWrap = false, Dock = DockStyle.Fill };
    readonly System.Windows.Forms.Timer timer = new System.Windows.Forms.Timer { Interval = 50 };
    readonly System.Windows.Forms.Timer resourceTimer = new System.Windows.Forms.Timer { Interval = 1000 };
    readonly ProcessUsage usage = new ProcessUsage(Process.GetCurrentProcess().Id);
    readonly ConcurrentQueue<string> messages = new ConcurrentQueue<string>();
    static readonly Regex Progress = new Regex(@"^(\S+) \| frames (\d+) \| encoder dropped (\d+) \| duplicated (\d+) \| RTMP retries (\d+)(?: \| fps (\S+) \| speed (\S+))?$");
    Process engine;
    int closedPipes;
    bool recording, previewing, recordAfterPreview, stopping, closing, highlightPending, hasScanned;
    string latestClip;
    string currentRecording;
    bool exporting, converting;
    readonly ConcurrentQueue<string> mobileActions = new ConcurrentQueue<string>();
    readonly JavaScriptSerializer json = new JavaScriptSerializer();
    volatile string mobileSnapshot = "{}";
    string mobileResult = "";
    MobileRemote mobile;
    MobilePairing pairing;
    bool recordWithoutStreaming;
    static readonly string[] Backends = { "auto", "ffmpeg", "gstreamer" };

    [STAThread]
    static void Main()
    {
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        using (var window = new StreamSmashWindow()) Application.Run(window);
    }

    StreamSmashWindow() : this(true) {}

    internal StreamSmashWindow(bool useSettings)
    {
        Text = "Stream Smash";
        StartPosition = FormStartPosition.CenterScreen;
        ClientSize = new Size(1260, 740);
        MinimumSize = new Size(870, 570);
        Font = new Font("Segoe UI", 10);
        BackColor = StudioColors.Background;
        KeyPreview = true;
        mode.Items.AddRange(new object[] { "テスト映像・音声", "キャプチャー機器", "動画ファイル", "PCゲームのウィンドウ" });
        mode.SelectedIndex = 0;
        source.MaxDropDownItems = audio.MaxDropDownItems = 14;
        resolution.Items.AddRange(new object[] { "1280x720", "1600x900", "1920x1080", "2560x1440", "3840x2160" });
        resolution.Text = "1920x1080";
        captureResolution.Items.AddRange(new object[] { "出力と同じ", "機器の既定", "1280x720", "1920x1080", "2560x1440", "3840x2160" });
        captureResolution.SelectedIndex = 0;
        videoPreset.Items.AddRange(new object[] { "軽量 720p60", "標準 1080p60", "高画質 1080p60", "高解像度 1440p60", "軽量 1080p60", "配信 900p60", "省負荷 1080p30" });
        videoPreset.SelectedIndex = 1;
        encoderChoice.Items.AddRange(new object[] { "自動（GPU 優先）", "CPU（x264）", "AMD（AMF）", "NVIDIA（NVENC）", "Intel（Quick Sync）" });
        encoderChoice.SelectedIndex = 0;
        backendChoice.Items.AddRange(new object[] { "自動", "FFmpeg", "GStreamer" });
        backendChoice.SelectedIndex = 0;
        buffer.Items.AddRange(new object[] { "オフ", "10 秒", "30 秒", "60 秒" });
        buffer.SelectedIndex = 2;
        var inputs = new Panel { Height = source.PreferredHeight };
        source.Dock = mediaFile.Dock = gameWindow.Dock = DockStyle.Top;
        inputs.Controls.Add(source);
        inputs.Controls.Add(mediaFile);
        inputs.Controls.Add(gameWindow);
        var soundInputs = new Panel { Height = audio.PreferredHeight, Dock = DockStyle.Top };
        audio.Dock = DockStyle.Top;
        soundInputs.Controls.Add(audio);
        soundInputs.Controls.Add(gameAudio);
        BuildDesk(inputs, soundInputs);
        mode.SelectedIndexChanged += (sender, args) => {
            UpdateControls();
            if (mode.SelectedIndex == 1 && !hasScanned && engine == null) ScanDevices();
            if (mode.SelectedIndex == 3 && engine == null) RefreshGameWindows();
        };
        rtmp.TextChanged += (sender, args) => start.Text = string.IsNullOrWhiteSpace(rtmp.Text) ? "録画開始" : "録画と配信を開始";
        videoPreset.SelectedIndexChanged += (sender, args) => {
            string[] sizes = { "1280x720", "1920x1080", "1920x1080", "2560x1440", "1920x1080", "1600x900", "1920x1080" };
            int[] rates = { 6000, 12000, 17000, 34000, 12000, 6500, 6500 };
            resolution.Text = sizes[videoPreset.SelectedIndex];
            fps.Value = videoPreset.SelectedIndex == 6 ? 30 : 60;
            bitrate.Value = rates[videoPreset.SelectedIndex];
            if (videoPreset.SelectedIndex == 5 && captureResolution.SelectedIndex == 0)
                captureResolution.SelectedIndex = 1;
        };
        buffer.SelectedIndexChanged += (sender, args) => UpdateControls();
        devices.Click += (sender, args) => ScanDevices();
        refreshWindows.Click += (sender, args) => RefreshGameWindows();
        gameWindow.DropDown += (sender, args) => RefreshGameWindows();
        browse.Click += (sender, args) => {
            using (var dialog = new OpenFileDialog())
                if (dialog.ShowDialog(this) == DialogResult.OK) mediaFile.Text = dialog.FileName;
        };
        chooseFolder.Click += (sender, args) => {
            using (var dialog = new FolderBrowserDialog { SelectedPath = folder.Text })
                if (dialog.ShowDialog(this) == DialogResult.OK) folder.Text = dialog.SelectedPath;
        };
        chooseOverlay.Click += (sender, args) => {
            using (var dialog = new OpenFileDialog { Filter = "PNG 画像 (*.png)|*.png" })
                if (dialog.ShowDialog(this) == DialogResult.OK) { overlay.Text = dialog.FileName; UpdateControls(); }
        };
        clearOverlay.Click += (sender, args) => { overlay.Clear(); UpdateControls(); };
        start.Click += (sender, args) => StartRecording(false);
        previewButton.Click += (sender, args) => StartCapture(true);
        shareWindow.Click += (sender, args) => OpenShareWindow();
        linkStart.Click += (sender, args) => {
            if (mode.SelectedIndex == 3 && !HaveGameWindow()) return;
            // A modal dialog pumps messages. Never apply its result to a
            // different session if the preview ended or the remote took over.
            var previous = engine;
            var chosenLink = LiveLink.Configure(this, liveOrigin, liveApprovedAudio, mode.SelectedIndex == 1 ? audio.Text.Trim() : "",
                mode.SelectedIndex == 0, mode.SelectedIndex == 3, gameAudio.Checked,
                overlay.TextLength > 0, !string.IsNullOrWhiteSpace(cameraUrl.Text));
            if (chosenLink == null || closing || stopping || engine != previous) return;
            if (useSettings) RememberSettings();
            pendingLink = chosenLink;
            StartRecording(true);
        };
        linkQr.Click += (sender, args) => ShowWatchQr();
        linkCopy.Click += (sender, args) => {
            if (liveLink == null || !liveLink.Ready || stopping) return;
            try {
                Clipboard.SetText(liveLink.Url);
                clipStatus.Text = liveLink.External ? "視聴リンクをコピーしました。LINEグループに貼れます。" : "このPCで試すためのリンクをコピーしました。外部視聴にはHTTPS中継が必要です。";
            } catch (System.Runtime.InteropServices.ExternalException) {
                clipStatus.Text = "コピーできませんでした。もう一度お試しください。";
            }
        };
        phone.Click += (sender, args) => OpenPhone();
        stop.Click += (sender, args) => StopRecording();
        save.Click += (sender, args) => SaveHighlight();
        markerMenu.Items.Add("注目シーン（F9）", null, (sender, args) => SaveMarker("moment"));
        markerMenu.Items.Add("撃墜（F10）", null, (sender, args) => SaveMarker("knockout"));
        markerMenu.Items.Add("試合終了（F11）", null, (sender, args) => SaveMarker("match-end"));
        markers.Click += (sender, args) => markerMenu.Show(markers, new Point(0, markers.Height));
        makeShort.Click += (sender, args) => ExportShort();
        convertFile.Click += (sender, args) => ConvertFile(false);
        interpolate.Click += (sender, args) => ConvertFile(true);
        openClip.Click += (sender, args) => {
            if (!File.Exists(latestClip)) { clipStatus.Text = "クリップが見つかりません。"; return; }
            try { Process.Start(new ProcessStartInfo(latestClip) { UseShellExecute = true }); }
            catch (System.ComponentModel.Win32Exception error) { clipStatus.Text = error.Message; }
        };
        KeyDown += (sender, args) => {
            if (args.KeyCode != Keys.F8 || !save.Enabled) return;
            args.SuppressKeyPress = true;
            SaveHighlight();
        };
        FormClosing += (sender, args) => {
            if (exporting) {
                args.Cancel = true;
                status.Text = converting ? "ファイルを変換しています…" : "ショート動画を書き出しています…";
                return;
            }
            if (engine == null || !(recording || previewing) || engine.HasExited) return;
            args.Cancel = true;
            closing = true;
            recordAfterPreview = false;
            StopRecording();
        };
        FormClosed += (sender, args) => { if (useSettings) RememberSettings(); StopMobile(); timer.Dispose(); resourceTimer.Dispose(); markerMenu.Dispose(); };
        timer.Tick += (sender, args) => { ReadActivity(); ReadMobileActions(); };
        if (useSettings) RestoreSettings();
        RefreshBackend();
        backendChoice.SelectedIndexChanged += (sender, args) => {
            RefreshBackend();
            hasScanned = false;
            if (mode.SelectedIndex == 1 && engine == null) ScanDevices();
        };
        UpdateControls();
        // Poll the engine queue only when there is an engine or mobile remote.
        resourceTimer.Tick += (sender, args) => {
            CheckDuration();
            if (DateTime.UtcNow >= nextCapacity && pages[1].Visible && WindowState != FormWindowState.Minimized) CheckCapacity();
            if (WindowState != FormWindowState.Minimized || mobile != null) UpdateUsage();
            PublishMobile();
            if (liveLink == null || stopping) return;
            liveLink.Probe();
            if (liveLink.Ready && !linkCopy.Enabled)
                clipStatus.Text = liveLink.External ? "HTTPSで視聴リンクに接続できました。" : "このPCで視聴リンクを試せます。";
            else if (liveLink.AwaitingExternal) clipStatus.Text = "映像は準備済み。外部視聴のHTTPSを確認中…";
            UpdateLinkActions();
        };
        UpdateUsage();
        resourceTimer.Start();
    }

    protected override bool ProcessCmdKey(ref Message message, Keys key)
    {
        if (key == (Keys.Control | Keys.Shift | Keys.O)) { OpenRecordingFolder(); return true; }
        if (key == Keys.F6) { ToggleFocus(); return true; }
        int tab = (int)(key & Keys.KeyCode) - (int)Keys.D1;
        if ((key & Keys.Modifiers) == Keys.Control && tab >= 0 && tab < pages.Length) {
            if (desk.Panel1Collapsed) ToggleFocus();
            SelectPage(tab);
            return true;
        }
        if (markers.Enabled) {
            string marker = key == Keys.F9 ? "moment" : key == Keys.F10 ? "knockout" : key == Keys.F11 ? "match-end" : null;
            if (marker != null) { SaveMarker(marker); return true; }
        }
        return base.ProcessCmdKey(ref message, key);
    }

    void ExportShort()
    {
        using (var sources = new OpenFileDialog { Filter = "Stream Smash 録画 (*.mkv)|*.mkv", Multiselect = true }) {
            if (Directory.Exists(folder.Text)) sources.InitialDirectory = folder.Text;
            if (sources.ShowDialog(this) != DialogResult.OK) return;
            using (var destination = new SaveFileDialog { Filter = "縦型ショート (*.mp4)|*.mp4", DefaultExt = "mp4", OverwritePrompt = false, FileName = "StreamSmash-Short-" + DateTime.Now.ToString("yyyyMMdd-HHmmss") + ".mp4" }) {
                destination.InitialDirectory = Path.GetDirectoryName(sources.FileNames[0]);
                if (destination.ShowDialog(this) != DialogResult.OK) return;
                if (File.Exists(destination.FileName)) { status.Text = "書き出し先に新しいファイル名を指定してください。"; return; }
                Launch(new[] { "short", destination.FileName }.Concat(sources.FileNames), false, "", shortExport: true);
            }
        }
    }

    static string SettingsFile()
    {
        return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            "Stream Smash", "settings.json");
    }

    Dictionary<string, Control> SettingsFields()
    {
        return new Dictionary<string, Control> {
            { "mode", mode }, { "video", source }, { "audio", audio }, { "media", mediaFile },
            { "capture", captureResolution }, { "preset", videoPreset }, { "resolution", resolution },
            { "fps", fps }, { "bitrate", bitrate }, { "encoder", encoderChoice }, { "backend", backendChoice }, { "folder", folder },
            { "liveOrigin", liveOrigin }, { "liveApprovedAudio", liveApprovedAudio }, { "clip", buffer }, { "audioPeaks", audioPeaks }, { "livePreview", livePreview },
            { "overlay", overlay }, { "opacity", opacity }, { "volume", volume }, { "autoShort", autoShort }
        };
    }

    void RestoreSettings()
    {
        try {
            string path = SettingsFile();
            if (!File.Exists(path) || new FileInfo(path).Length > 65536) return;
            var values = json.Deserialize<Dictionary<string, string>>(File.ReadAllText(path));
            if (values == null) return;
            var fields = SettingsFields();
            foreach (string key in new[] { "preset", "backend", "mode" }.Concat(fields.Keys.Where(key => key != "preset" && key != "backend" && key != "mode"))) {
                string value;
                if (!values.TryGetValue(key, out value) || value == null) continue;
                Control field = fields[key];
                var number = field as NumericUpDown;
                var check = field as CheckBox;
                var list = field as ComboBox;
                if (number != null) {
                    decimal parsed;
                    if (decimal.TryParse(value, out parsed) && parsed >= number.Minimum && parsed <= number.Maximum) number.Value = parsed;
                } else if (check != null) {
                    check.Checked = value == "true";
                } else if (list != null && list.DropDownStyle == ComboBoxStyle.DropDownList) {
                    if (list.Items.Contains(value)) list.SelectedItem = value;
                } else field.Text = value;
            }
            preview.RestoreSettings(values);
        } catch (IOException) {
        } catch (UnauthorizedAccessException) {
        } catch (ArgumentException) {
        } catch (InvalidOperationException) {
        }
    }

    void RememberSettings()
    {
        try {
            string path = SettingsFile();
            Directory.CreateDirectory(Path.GetDirectoryName(path));
            var values = SettingsFields().ToDictionary(item => item.Key, item => {
                var check = item.Value as CheckBox;
                return check == null ? item.Value.Text : check.Checked ? "true" : "false";
            });
            preview.StoreSettings(values);
            string temporary = path + "." + Guid.NewGuid().ToString("N") + ".tmp";
            try {
                File.WriteAllText(temporary, json.Serialize(values));
                if (File.Exists(path)) File.Replace(temporary, path, null);
                else File.Move(temporary, path);
            } finally { if (File.Exists(temporary)) File.Delete(temporary); }
        } catch (IOException) {
        } catch (UnauthorizedAccessException) {
        }
    }

    void StartRecording(bool withoutStreaming)
    {
        recordWithoutStreaming = withoutStreaming;
        if (previewing) {
            recordAfterPreview = true;
            StopRecording();
            if (!stopping) {
                recordAfterPreview = false;
                pendingLink = null;
            }
        } else StartCapture(false);
    }

    void OpenPhone()
    {
        if (pairing != null) { pairing.Activate(); return; }
        pairing = new MobilePairing((ip, tailnetOnly) => {
            StopMobile();
            var assembly = typeof(StreamSmashWindow).Assembly;
            using (var file = assembly.GetManifestResourceStream("StreamSmash.Mobile"))
            using (var body = new MemoryStream()) {
                file.CopyTo(body);
                mobile = new MobileRemote(ip, body.ToArray(), mobileActions.Enqueue,
                    () => mobileSnapshot, preview.MobileImage, tailnetOnly);
            }
            timer.Start();
            PublishMobile();
            return mobile;
        }, StopMobile);
        pairing.FormClosed += (sender, args) => pairing = null;
        pairing.Show(this);
    }

    void StopMobile()
    {
        if (mobile != null) mobile.Dispose();
        mobile = null;
        timer.Enabled = engine != null;
        mobileResult = "";
        preview.ClearMobile();
        string ignored;
        while (mobileActions.TryDequeue(out ignored)) { }
    }

    List<string> AvailableMobileActions()
    {
        var actions = new List<string>();
        if (closing || stopping) return actions;
        if (previewButton.Enabled) actions.Add("/preview-start");
        if (start.Enabled) {
            actions.Add("/record");
            if (!string.IsNullOrWhiteSpace(rtmp.Text)) actions.Add("/stream");
        }
        if (stop.Enabled) actions.Add("/stop");
        if (save.Enabled) actions.Add("/clip");
        if (markers.Enabled) {
            actions.Add("/mark-moment");
            actions.Add("/mark-knockout");
            actions.Add("/mark-match-end");
        }
        return actions;
    }

    void PublishMobile()
    {
        if (mobile == null) return;
        mobileSnapshot = json.Serialize(new {
            state = status.Text,
            metrics = resourceUsage.Text,
            result = mobileResult,
            actions = AvailableMobileActions()
        });
    }

    void ReadMobileActions()
    {
        if (mobile == null) return;
        string action;
        while (mobileActions.TryDequeue(out action)) {
            if (!AvailableMobileActions().Contains(action)) {
                mobileResult = "現在の状態では実行できません。";
                continue;
            }
            mobileResult = "";
            switch (action) {
                case "/preview-start": StartCapture(true); break;
                case "/record": StartRecording(true); break;
                case "/stream": StartRecording(false); break;
                case "/stop": StopRecording(); break;
                case "/clip": SaveHighlight(); break;
                case "/mark-moment": SaveMarker("moment"); break;
                case "/mark-knockout": SaveMarker("knockout"); break;
                case "/mark-match-end": SaveMarker("match-end"); break;
            }
        }
    }

    void UpdateUsage()
    {
        var sample = usage.Sample();
        if (sample.ProcessCount == 0) {
            resourceUsage.Text = "CPU・メモリを取得できません";
            return;
        }
        string cpu = sample.CpuPercent.HasValue ? sample.CpuPercent.Value.ToString("F1") + "%" : "計測中";
        resourceUsage.Text = string.Format("CPU {0}   メモリ {1:F0} MiB   （{2} プロセス）",
            cpu, sample.WorkingSet / 1048576.0, sample.ProcessCount);
    }

    void OpenShareWindow()
    {
        preview.ShowShareWindow();
        if (engine == null) StartCapture(true);
        else if (recording && !livePreview.Checked)
            status.Text = "現在の録画では映像表示がオフです。次回の開始前にオンにしてください。";
    }

    readonly SplitContainer desk = new SplitContainer { Dock = DockStyle.Fill, SplitterWidth = 6, FixedPanel = FixedPanel.Panel1 };
    readonly NumericUpDown stopMinutes = new NumericUpDown { Minimum = 0, Maximum = 1440, AccessibleName = "録画・配信の自動停止までの分数" };
    readonly Button cancelLimit = new Button { Text = "タイマー解除", AutoSize = true };
    readonly Label capacity = new Label { AutoSize = true, Padding = new Padding(8), BackColor = Color.FromArgb(224, 245, 241), Margin = new Padding(3, 6, 3, 6) };
    readonly Stopwatch elapsed = new Stopwatch();
    TimeSpan duration;
    DateTime nextCapacity;
    bool checkingSpace;
    readonly Label session = new Label { AutoSize = true, Anchor = AnchorStyles.Right, Padding = new Padding(12, 6, 12, 6) };
    readonly Button focus = new Button { Text = "集中表示  F6", AutoSize = true, Anchor = AnchorStyles.Right };
    readonly Button[] navigation = new Button[4];
    readonly Panel[] pages = new Panel[4];
    readonly Label videoLabel = new Label { Dock = DockStyle.Fill, TextAlign = ContentAlignment.MiddleLeft };


    static Label Section(string text)
    {
        return new Label { Text = text, AutoSize = true, Margin = new Padding(3, 15, 0, 9),
            Font = new Font("Segoe UI Semibold", 10), Tag = "section" };
    }

    static TableLayoutPanel Sheet()
    {
        var table = new TableLayoutPanel { Dock = DockStyle.Top, AutoSize = true, ColumnCount = 2, Padding = new Padding(14, 0, 14, 16) };
        table.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, 162));
        table.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        return table;
    }

    void SelectPage(int index)
    {
        desk.Panel1.SuspendLayout();

        for (int i = 0; i < pages.Length; i++) {
            pages[i].Visible = index == i;
            StudioColors.Tab(navigation[i], index == i);
        }
        desk.Panel1.ResumeLayout(true);
        if (index == 1 && IsHandleCreated && DateTime.UtcNow >= nextCapacity) CheckCapacity();
    }

    void ToggleFocus()
    {
        desk.Panel1Collapsed = !desk.Panel1Collapsed;
        focus.Text = desk.Panel1Collapsed ? "設定を表示  F6" : "集中表示  F6";
    }

    void UpdateSession()
    {
        string text = stopping ? "停止処理中" : liveLink != null ?
            (liveLink.Ready ? (liveLink.External ? "●  リンク配信中" : "●  PC内配信") : "リンク準備中") :
            recording ? "●  録画中" : previewing ? "プレビュー中" : exporting ? "書き出し中" : engine != null ? "検索中" : "待機中";
        if (liveLink != null && !stopping) text += liveLink.Light ? "  540p" : "  720p";
        if (recording && !stopping && duration > TimeSpan.Zero) {
            var left = duration - elapsed.Elapsed;
            text += "  残り " + Math.Max(0, (int)left.TotalHours).ToString("00") + ":" +
                Math.Max(0, left.Minutes).ToString("00") + ":" + Math.Max(0, left.Seconds).ToString("00");
        } else if (!recording && stopMinutes.Value > 0 && !stopping) text += "  自動停止 " + stopMinutes.Value + "分";
        if (session.Text == text) return;
        session.Text = text;
        session.BackColor = recording && !stopping ? Color.FromArgb(170, 39, 68) : Color.FromArgb(38, 58, 81);
        session.ForeColor = Color.White;
        session.AccessibleName = text;
    }

    void CheckDuration()
    {
        if (!recording || stopping || duration == TimeSpan.Zero) return;
        if (elapsed.Elapsed >= duration) {
            StopRecording();
            if (stopping) clipStatus.Text = "タイマーで停止しました。";
        } else UpdateSession();
    }

    void CheckCapacity()
    {
        if (checkingSpace) return;
        string path = folder.Text.Trim();
        checkingSpace = true;
        nextCapacity = DateTime.UtcNow.AddSeconds(30);
        ThreadPool.QueueUserWorkItem(delegate {
            long available = -1;
            try {
                // Avoid contacting a network share or waking removable drives.
                if (path.Length >= 3 && path[1] == ':' && (path[2] == '\\' || path[2] == '/')) {
                    var drive = new DriveInfo(path.Substring(0, 3));
                    if (drive.DriveType == DriveType.Fixed) available = drive.AvailableFreeSpace;
                }
            } catch (IOException) {} catch (UnauthorizedAccessException) {} catch (ArgumentException) {}
            try {
                BeginInvoke((MethodInvoker)delegate {
                    checkingSpace = false;
                    if (IsDisposed || folder.Text.Trim() != path) return;
                    double kbps = liveLink == null ? (double)bitrate.Value : (liveLink.Light ? 950 : 1800);
                    // Audio and container overhead are approximate; never stop based on this estimate.
                    long minutes = (long)(available * 8.0 / ((kbps + 160) * 1000 * 60 * 1.05));
                    capacity.Text = available < 0 ? "この保存先の空き容量は取得できません" :
                        string.Format("空き {0:F1} GiB    録画目安  約 {1}時間 {2}分", available / 1073741824.0, minutes / 60, minutes % 60);
                    capacity.BackColor = available >= 0 && minutes < 15 ? Color.FromArgb(255, 230, 184) : Color.FromArgb(224, 245, 241);
                });
            } catch (InvalidOperationException) {}
        });
    }

    void OpenRecordingFolder()
    {
        string path = folder.Text.Trim();
        if (!Directory.Exists(path)) { clipStatus.Text = "録画先フォルダーはまだありません。初回録画時に作成されます。"; return; }
        try { Process.Start(new ProcessStartInfo(Path.GetFullPath(path)) { UseShellExecute = true }); }
        catch (System.ComponentModel.Win32Exception ex) { clipStatus.Text = ex.Message; }
    }

    void BuildDesk(Panel inputs, Panel soundInputs)
    {
        SuspendLayout();
        desk.Size = ClientSize;
        desk.SplitterDistance = 462;
        desk.Panel1MinSize = 400;
        desk.Panel2MinSize = 420;
        desk.SizeChanged += (sender, args) => {
            if (!desk.Panel1Collapsed && desk.Width >= 826 && desk.Width < 960)
                desk.SplitterDistance = 400;
        };
        desk.Panel1.BackColor = StudioColors.Panel;
        var nav = new TableLayoutPanel { Dock = DockStyle.Top, ColumnCount = pages.Length, RowCount = 1, Height = 48, Padding = new Padding(10, 6, 10, 0) };
        string[] names = { "入力", "録画設定", "クリップ", "ログ" };
        for (int i = 0; i < pages.Length; i++) {
            int index = i;
            nav.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 25));
            var button = navigation[i] = new Button { Text = names[i], Dock = DockStyle.Fill, Margin = new Padding(1), AccessibleDescription = "Ctrl+" + (i + 1) };
            button.Click += (sender, args) => SelectPage(index);
            nav.Controls.Add(button, i, 0);
            pages[i] = new Panel { Dock = DockStyle.Fill, AutoScroll = true };
            desk.Panel1.Controls.Add(pages[i]);
        }
        desk.Panel1.Controls.Add(nav);
        var input = Sheet();
        pages[0].Controls.Add(input);
        AddWide(input, 0, Section("01    映像と音声"));
        AddField(input, 1, "入力", mode);
        input.Controls.Add(videoLabel, 0, 2);
        inputs.Dock = DockStyle.Fill;
        input.Controls.Add(inputs, 1, 2);
        AddField(input, 3, "音声", soundInputs);
        AddWide(input, 4, Actions(devices, browse, refreshWindows));
        AddField(input, 5, "キャプチャー解像度", captureResolution);
        AddField(input, 6, "録画・配信音量 (%)", volume);
        var inputHint = new Label { AutoSize = true, Dock = DockStyle.Fill, Padding = new Padding(12, 10, 12, 10),
            BackColor = Color.FromArgb(224, 245, 241), Margin = new Padding(3, 9, 3, 6), Tag = "section" };
        AddWide(input, 7, inputHint);
        AddWide(input, 8, Section("02    プレビュー"));
        AddWide(input, 9, livePreview);
        var effects = new Button { Name = "effectsToggle", Height = 39, Dock = DockStyle.Top,
            TextAlign = ContentAlignment.MiddleLeft, Margin = new Padding(3, 18, 3, 6) };
        AddWide(input, 10, effects);
        AddField(input, 11, "オーバーレイ PNG", overlay);
        AddWide(input, 12, Actions(chooseOverlay, clearOverlay));
        AddField(input, 13, "不透明度 (%)", opacity);
        AddField(input, 14, "サブカメラ URL", cameraUrl);
        var effectFields = input.Controls.Cast<Control>().Where(c => input.GetRow(c) >= 11).ToArray();
        bool expanded = false;
        Action showEffects = () => {
            input.SuspendLayout();
            foreach (Control c in effectFields) c.Visible = expanded;
            bool active = overlay.TextLength > 0 || !string.IsNullOrWhiteSpace(cameraUrl.Text);
            effects.Text = (expanded ? "−    " : "＋    ") + "画面の合成" + (active ? "    •  設定あり" : "    PNG / サブカメラ");
            input.ResumeLayout(true);
        };
        effects.Click += (sender, args) => { expanded = !expanded; showEffects(); };
        overlay.TextChanged += (sender, args) => showEffects();
        cameraUrl.TextChanged += (sender, args) => showEffects();
        showEffects();
        var audioLabel = input.GetControlFromPosition(0, 3);
        var captureLabel = input.GetControlFromPosition(0, 5);
        Action updateInputs = () => {
            bool capture = mode.SelectedIndex == 1, test = mode.SelectedIndex == 0;
            inputHint.Text = test ? "テスト映像と合成音を使います。合成設定も反映されます。" :
                capture ? "映像と音声の機器を選んでください。通話中はゲーム専用の音声入力を推奨します。" :
                mode.SelectedIndex == 2 ? "「動画を選ぶ」から再生するファイルを指定してください。" :
                "ゲーム画面を選んでください。別のアプリでの通話音声は取り込みません。";
            preview.InputLabel = mode.Text;
            videoLabel.Visible = inputs.Visible = !test;
            soundInputs.Visible = audioLabel.Visible = capture || mode.SelectedIndex == 3;
            captureResolution.Visible = captureLabel.Visible = capture;
        };
        mode.SelectedIndexChanged += (sender, args) => updateInputs();
        updateInputs();

        var output = Sheet();
        pages[1].Controls.Add(output);
        AddWide(output, 0, Section("録画画質"));
        AddField(output, 1, "画質プリセット", videoPreset);
        AddField(output, 2, "出力解像度", resolution);
        AddField(output, 3, "フレームレート", fps);
        AddField(output, 4, "映像レート (kbps)", bitrate);
        AddField(output, 5, "エンコーダー", encoderChoice);
        AddField(output, 6, "映像処理", backendChoice);
        AddWide(output, 7, Section("保存と配信"));
        AddField(output, 8, "録画先", folder);
        var openFolder = new Button { AutoSize = true, Text = "録画先を開く", AccessibleDescription = "Ctrl+Shift+O" };
        openFolder.Click += (sender, args) => OpenRecordingFolder();
        AddWide(output, 9, Actions(chooseFolder, openFolder));
        AddWide(output, 10, capacity);
        capacity.Text = "保存先を確認中…";
        folder.TextChanged += (sender, args) => nextCapacity = DateTime.UtcNow.AddMilliseconds(350);
        bitrate.ValueChanged += (sender, args) => nextCapacity = DateTime.MinValue;
        AddWide(output, 11, Section("録画・配信タイマー"));
        AddField(output, 12, "自動停止（分）", stopMinutes);
        AddWide(output, 13, Actions(cancelLimit, new Label { Text = "0 分でオフ。次の録画・配信のみ有効", AutoSize = true, Margin = new Padding(3, 9, 0, 3) }));
        stopMinutes.ValueChanged += (sender, args) => { cancelLimit.Enabled = stopMinutes.Value > 0; UpdateSession(); };
        cancelLimit.Enabled = false;
        cancelLimit.Click += (sender, args) => { duration = TimeSpan.Zero; stopMinutes.Value = 0; UpdateSession(); };
        AddWide(output, 14, Section("外部サービスへの配信"));
        AddField(output, 15, "RTMP URL（任意）", rtmp);
        AddWide(output, 16, new Label { AutoSize = true, MaximumSize = new Size(345, 0),
            Text = "リンク配信は専用の画質を使います。RTMP URL の入力は不要です。", Margin = new Padding(3, 10, 3, 0) });

        var clips = Sheet();
        pages[2].Controls.Add(clips);
        AddWide(clips, 0, Section("見せ場の保存"));
        AddField(clips, 1, "見せ場の長さ", buffer);
        AddWide(clips, 2, audioPeaks);
        AddWide(clips, 3, autoShort);
        AddWide(clips, 4, Actions(openClip));
        AddWide(clips, 5, Section("動画の書き出し"));
        AddWide(clips, 6, Actions(makeShort, convertFile, interpolate));
        AddWide(clips, 7, Section("録画中のショートカット"));
        AddWide(clips, 8, new Label { AutoSize = true, Text = "F8    見せ場を保存     F9    注目シーン\nF10  撃墜                  F11  試合終了" });
        pages[3].Padding = new Padding(12);
        pages[3].Controls.Add(activity);

        var right = new TableLayoutPanel { Dock = DockStyle.Fill, Padding = new Padding(10), ColumnCount = 1, RowCount = 6 };
        right.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        right.RowStyles.Add(new RowStyle(SizeType.Percent, 100));
        for (int i = 1; i < 6; i++) right.RowStyles.Add(new RowStyle(SizeType.AutoSize));
        right.Controls.Add(preview, 0, 0);
        var transport = new TableLayoutPanel { Dock = DockStyle.Top, Margin = new Padding(3), RowCount = 1 };
        var commands = new[] { previewButton, start, linkStart, stop, linkCopy, linkQr };
        foreach (Button command in commands) {
            command.AutoSize = false;
            command.AutoEllipsis = true;
            command.Dock = DockStyle.Fill;
            command.Margin = new Padding(3);
            transport.Controls.Add(command);
        }
        int previousColumns = 0;
        Action arrange = () => {
            int count = right.Width >= 762 ? 6 : 3;
            if (count == previousColumns) return;
            previousColumns = count;
            transport.SuspendLayout();
            transport.ColumnStyles.Clear();
            transport.RowStyles.Clear();
            transport.ColumnCount = count;
            transport.RowCount = commands.Length / count;
            transport.Height = 12 + transport.RowCount * 48;
            for (int i = 0; i < count; i++) transport.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100f / count));
            for (int i = 0; i < transport.RowCount; i++) transport.RowStyles.Add(new RowStyle(SizeType.Percent, 100f / transport.RowCount));
            for (int i = 0; i < commands.Length; i++) transport.SetCellPosition(commands[i], new TableLayoutPanelCellPosition(i % count, i / count));
            transport.ResumeLayout(true);
        };
        right.SizeChanged += (sender, args) => arrange();
        arrange();
        linkCopy.Text = "リンクをコピー";
        linkCopy.AccessibleName = "視聴リンクをコピー";
        linkQr.Text = "視聴QR";
        stop.EnabledChanged += (sender, args) => {
            stop.BackColor = stop.Enabled ? Color.FromArgb(176, 36, 64) : Color.White;
            stop.ForeColor = stop.Enabled ? Color.White : StudioColors.Ink;
        };
        transport.Padding = new Padding(5);
        transport.BackColor = StudioColors.Panel;
        right.Controls.Add(transport, 0, 1);
        audioLevel.AccessibleName = "録画・配信音声レベル";
        audioLevel.Margin = new Padding(3, 8, 3, 3);
        audioLevel.Height = 16;
        var meter = new FlowLayoutPanel { AutoSize = true, WrapContents = false, Margin = Padding.Empty };
        meter.Controls.AddRange(new Control[] { new Label { Text = "音量", AutoSize = true, Margin = new Padding(8, 7, 0, 0) }, audioLevel });
        right.Controls.Add(Actions(save, markers, shareWindow, phone, meter), 0, 2);
        right.Controls.Add(status, 0, 3);
        right.Controls.Add(clipStatus, 0, 4);
        right.Controls.Add(encoderStatus, 0, 5);
        foreach (var label in new[] { status, clipStatus, encoderStatus }) {
            label.AutoSize = false;
            label.Dock = DockStyle.Top;
            label.Height = 22;
            label.AutoEllipsis = true;
            label.Margin = new Padding(6, 1, 6, 1);
            label.Visible = label.Text.Length > 0;
            label.TextChanged += (sender, args) => label.Visible = label.Text.Length > 0;
        }
        desk.Panel2.Controls.Add(right);
        foreach (var action in new[] { save, markers, shareWindow, phone })
            action.AutoSizeMode = AutoSizeMode.GrowAndShrink;
        right.SizeChanged += (sender, args) => {
            bool narrow = right.Width < 660;
            save.Text = narrow ? "保存 F8" : "見せ場を保存（F8）";
            markers.Text = narrow ? "マーカー" : "試合マーカー";
            shareWindow.Text = narrow ? "画面共有" : "画面共有ウィンドウ";
            phone.Text = narrow ? "リモコン" : "スマホリモコン";
        };
        var header = new TableLayoutPanel { Dock = DockStyle.Top, Height = 62, Padding = new Padding(16, 0, 12, 0), BackColor = StudioColors.Ink, ColumnCount = 4, RowCount = 1 };
        header.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        header.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        header.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        header.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        var brand = new Label { Text = "STREAM SMASH", AutoSize = true, Anchor = AnchorStyles.Left,
            Font = new Font("Segoe UI", 16, FontStyle.Bold | FontStyle.Italic), Padding = new Padding(10, 0, 0, 0) };
        brand.Paint += (sender, e) => { using (var brush = new SolidBrush(StudioColors.Mint)) e.Graphics.FillRectangle(brush, 0, 5, 4, brand.Height - 9); };
        resourceUsage.BackColor = StudioColors.Ink;
        resourceUsage.AutoSize = false;
        resourceUsage.AutoEllipsis = true;
        resourceUsage.Dock = DockStyle.Fill;
        resourceUsage.TextAlign = ContentAlignment.MiddleRight;
        header.Controls.Add(brand, 0, 0);
        header.Controls.Add(resourceUsage, 1, 0);
        header.Controls.Add(session, 2, 0);
        header.Controls.Add(focus, 3, 0);
        Controls.Add(desk);
        Controls.Add(header);
        StudioColors.Apply(this);
        brand.ForeColor = Color.White;
        resourceUsage.ForeColor = Color.FromArgb(190, 209, 230);
        StudioColors.Primary(linkStart);
        linkStart.EnabledChanged += (sender, args) => linkStart.BackColor = linkStart.Enabled ? StudioColors.Accent : StudioColors.Background;
        start.ForeColor = StudioColors.Accent;
        previewButton.BackColor = Color.FromArgb(223, 242, 241);
        previewButton.FlatAppearance.BorderColor = Color.FromArgb(161, 211, 205);
        foreach (var command in new[] { linkCopy, linkQr, save, markers, stop }) {
            Action style = () => {
                if (command == stop && command.Enabled) return;
                command.BackColor = command.Enabled ? Color.White : StudioColors.Background;
                command.FlatAppearance.BorderColor = command.Enabled ? Color.FromArgb(167, 189, 205) : StudioColors.Background;
            };
            command.EnabledChanged += (sender, args) => style();
            style();
        }
        preview.StartRequested += () => { if (previewButton.Enabled) previewButton.PerformClick(); };
        previewButton.EnabledChanged += (sender, args) => preview.CanStart = previewButton.Enabled;
        preview.CanStart = previewButton.Enabled;
        stop.ForeColor = Color.FromArgb(171, 27, 55);
        focus.Click += (sender, args) => ToggleFocus();
        SelectPage(0);
        ResumeLayout(true);
    }

    static void AddField(TableLayoutPanel table, int row, string label, Control field)
    {
        table.Controls.Add(new Label { Text = label, TextAlign = ContentAlignment.MiddleLeft, Dock = DockStyle.Fill }, 0, row);
        field.Dock = DockStyle.Fill;
        table.Controls.Add(field, 1, row);
    }

    static void AddWide(TableLayoutPanel table, int row, Control control)
    {
        table.Controls.Add(control, 0, row);
        table.SetColumnSpan(control, 2);
    }

    static FlowLayoutPanel Actions(params Control[] controls)
    {
        var panel = new FlowLayoutPanel { AutoSize = true, Dock = DockStyle.Fill, WrapContents = true };
        panel.Controls.AddRange(controls);
        return panel;
    }

    void ConvertFile(bool ai)
    {
        using (var input = new OpenFileDialog { Title = "変換元を選ぶ" })
        using (var output = new SaveFileDialog {
            Title = "変換先を選ぶ", OverwritePrompt = false, AddExtension = true, DefaultExt = "mp4",
            Filter = ai ? "MP4 (*.mp4)|*.mp4" : "MP4 (*.mp4)|*.mp4|MKV (*.mkv)|*.mkv|WebM (*.webm)|*.webm|M4A (*.m4a)|*.m4a|WAV (*.wav)|*.wav|MP3 (*.mp3)|*.mp3|FLAC (*.flac)|*.flac|Ogg (*.ogg)|*.ogg"
        }) {
            if (input.ShowDialog(this) != DialogResult.OK) return;
            output.FileName = Path.GetFileNameWithoutExtension(input.FileName) + (ai ? "-ai-2x" : "-converted");
            if (output.ShowDialog(this) != DialogResult.OK) return;
            if (File.Exists(output.FileName)) {
                status.Text = "変換先には新しいファイル名を指定してください。";
                return;
            }
            Launch(new[] { ai ? "interpolate" : "convert", input.FileName, output.FileName }, false, "", conversion: true);
        }
    }

    void ScanDevices()
    {
        hasScanned = true;
        source.Items.Clear();
        audio.Items.Clear();
        Launch(new[] { "devices", "--names" }, false, "");
    }

    void RefreshBackend()
    {
        string backend = Backends[backendChoice.SelectedIndex];
        bool usingGstreamer = backend == "gstreamer";
        if (backend == "auto") {
            try {
                var info = new ProcessStartInfo(Engine, "backend") {
                    UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true,
                    RedirectStandardError = true
                };
                using (var probe = Process.Start(info)) {
                    if (probe.WaitForExit(2500)) usingGstreamer = probe.StandardOutput.ReadToEnd().Trim() == "gstreamer";
                    else probe.Kill();
                }
            } catch (System.ComponentModel.Win32Exception) { }
            catch (InvalidOperationException) { }
        }
        encoderStatus.Text = usingGstreamer ? "映像処理  GStreamer" : "映像処理  FFmpeg";
        UpdateControls();
    }

    void UpdateLinkActions()
    {
        UpdateSession();
        linkCopy.Enabled = liveLink != null && liveLink.Ready && !stopping;
        linkQr.Enabled = linkCopy.Enabled && liveLink.External;
        if (!linkQr.Enabled && qrWindow != null) qrWindow.Close();
        if (linkQr.Enabled && liveLink.ShowQrOnReady) {
            liveLink.ShowQrOnReady = false;
            ShowWatchQr();
        }
    }

    void ShowWatchQr()
    {
        if (liveLink == null || !liveLink.External || !liveLink.Ready || stopping) return;
        if (qrWindow != null) { qrWindow.Activate(); return; }
        Bitmap code;
        try { code = PairingQr.Draw(liveLink.Url); }
        catch (ArgumentException) {
            clipStatus.Text = "URLが長すぎます。「視聴リンクをコピー」をお使いください。";
            return;
        }
        var dialog = new Form { Text = "視聴リンクのQRコード", BackColor = Color.White,
            Font = Font, StartPosition = FormStartPosition.CenterParent, ShowInTaskbar = false,
            FormBorderStyle = FormBorderStyle.FixedDialog, MaximizeBox = false, MinimizeBox = false,
            ClientSize = new Size(424, code.Height + 160), KeyPreview = true };
        var image = new PictureBox { Image = code, Size = code.Size, AccessibleName = "視聴用QRコード",
            Location = new Point((424 - code.Width) / 2, 44) };
        var copy = new Button { AutoSize = true, Text = "視聴リンクをコピー" };
        var copyImage = new Button { AutoSize = true, Text = "QR画像をコピー", Name = "copyQrImage" };
        var close = new Button { AutoSize = true, Text = "閉じる" };
        var actions = new FlowLayoutPanel { AutoSize = true, WrapContents = false, Top = code.Height + 103 };
        actions.Controls.AddRange(new Control[] { copy, copyImage, close });
        dialog.Controls.AddRange(new Control[] {
            new Label { Text = "スマホのカメラで読み取って視聴", Width = 424, Height = 44, TextAlign = ContentAlignment.MiddleCenter },
            image, new Label { Text = "このQRコードを知っている人は視聴できます。\n配信を停止すると無効になります。",
                Top = code.Height + 44, Width = 424, Height = 56, TextAlign = ContentAlignment.MiddleCenter }, actions });
        StudioColors.Apply(dialog);
        StudioColors.Primary(copy);
        dialog.Shown += (sender, args) => actions.Left = (dialog.ClientSize.Width - actions.Width) / 2;
        copy.Click += (sender, args) => linkCopy.PerformClick();
        copyImage.Click += (sender, args) => {
            if (dialog != qrWindow || liveLink == null || !liveLink.Ready || stopping) return;
            try {
                CopyQrImage(code);
                dialog.Text = "視聴QR画像をコピーしました";
            } catch (System.Runtime.InteropServices.ExternalException) {
                dialog.Text = "コピーできませんでした。もう一度お試しください";
            }
        };
        close.Click += (sender, args) => dialog.Close();
        dialog.CancelButton = close;
        dialog.FormClosed += (sender, args) => { image.Image = null; code.Dispose(); qrWindow = null; };
        qrWindow = dialog;
        dialog.Show(this);
    }

    void UpdateControls()
    {
        bool idle = engine == null;
        timer.Enabled = !idle || mobile != null;
        stopMinutes.Enabled = idle || (previewing && !stopping);
        foreach (var control in new Control[] { mode, videoPreset, resolution, fps, bitrate, encoderChoice, backendChoice, folder, rtmp, chooseFolder, previewButton, livePreview }) control.Enabled = idle;
        linkStart.Enabled = idle || (previewing && !stopping);
        UpdateLinkActions();
        start.Enabled = idle || (previewing && !stopping);
        videoLabel.Text = mode.SelectedIndex == 3 ? "ゲーム画面" : mode.SelectedIndex == 2 ? "動画ファイル" : "映像機器";
        devices.Visible = mode.SelectedIndex == 1;
        browse.Visible = mode.SelectedIndex == 2;
        source.Visible = mode.SelectedIndex == 0 || mode.SelectedIndex == 1;
        mediaFile.Visible = mode.SelectedIndex == 2;
        gameWindow.Visible = gameAudio.Visible = refreshWindows.Visible = mode.SelectedIndex == 3;
        gameWindow.Enabled = gameAudio.Enabled = refreshWindows.Enabled = idle && mode.SelectedIndex == 3;
        audio.Visible = mode.SelectedIndex != 3;
        if (mode.SelectedIndex == 3) backendChoice.Enabled = false;
        source.Enabled = idle && mode.SelectedIndex == 1;
        mediaFile.Enabled = idle && mode.SelectedIndex == 2;
        audio.Enabled = idle && mode.SelectedIndex == 1;
        captureResolution.Enabled = idle && mode.SelectedIndex == 1;
        devices.Enabled = idle && mode.SelectedIndex == 1;
        browse.Enabled = idle && mode.SelectedIndex == 2;
        stop.Enabled = !idle && (recording || previewing) && !stopping;
        buffer.Enabled = idle;
        save.Enabled = stop.Enabled && recording && buffer.SelectedIndex > 0 && !highlightPending;
        audioPeaks.Enabled = buffer.Enabled && buffer.SelectedIndex > 0;
        chooseOverlay.Enabled = idle;
        cameraUrl.Enabled = idle;
        markers.Enabled = recording && !idle && !stopping;
        makeShort.Enabled = idle;
        convertFile.Enabled = idle;
        interpolate.Enabled = idle;
        autoShort.Enabled = idle;
        volume.Enabled = idle;
        clearOverlay.Enabled = opacity.Enabled = idle && overlay.Text.Length > 0;
        preview.SettingsEnabled = idle;
    }

    void RefreshGameWindows()
    {
        if (engine != null) return;
        var selected = gameWindow.SelectedItem as GameWindow;
        gameWindow.BeginUpdate();
        gameWindow.Items.Clear();
        foreach (var item in GameWindow.Visible()) {
            int index = gameWindow.Items.Add(item);
            if (selected != null && item.Argument == selected.Argument) gameWindow.SelectedIndex = index;
        }
        gameWindow.EndUpdate();
        if (selected == null || gameWindow.SelectedItem == null)
            status.Text = gameWindow.Items.Count == 0 ? "ゲームを開いてから、ウィンドウ一覧を更新してください。" : "配信するゲームのウィンドウを選んでください。";
    }

    bool HaveGameWindow()
    {
        var item = gameWindow.SelectedItem as GameWindow;
        if (item != null && item.IsCurrent()) return true;
        status.Text = "ゲームのウィンドウが見つかりません。一覧を更新して選び直してください。";
        return false;
    }

    void StartCapture(bool onlyPreview)
    {
        var link = onlyPreview ? null : pendingLink;
        pendingLink = null;
        string video = mode.SelectedIndex == 2 ? mediaFile.Text.Trim() : source.Text.Trim();
        if (mode.SelectedIndex == 3 && !HaveGameWindow()) return;
        if (((mode.SelectedIndex == 1 || mode.SelectedIndex == 2) && video.Length == 0)
            || (!onlyPreview && string.IsNullOrWhiteSpace(folder.Text)) || string.IsNullOrWhiteSpace(resolution.Text)) {
            status.Text = "入力、解像度、録画先を指定してください。";
            return;
        }
        string[] encoders = { "auto", "cpu", "amd", "nvidia", "intel" };
        string[] qualities = { "fast", "balanced", "detail", "detail", "fast", "balanced", "balanced" };
        var args = new List<string> {
            onlyPreview ? "preview" : "record", "--size", link == null ? resolution.Text.Trim() : link.VideoSize,
            "--fps", link == null ? fps.Value.ToString() : "30",
            "--output-dir", folder.Text.Trim(), "--bitrate", link == null ? bitrate.Value.ToString() : link.VideoKbps,
            "--encoder", encoders[encoderChoice.SelectedIndex], "--quality", link == null ? qualities[videoPreset.SelectedIndex] : "fast"
        };
        switch (mode.SelectedIndex) {
            case 0: args.Add("--test-pattern"); break;
            case 1:
                args.AddRange(new[] { "--video-device", video });
                if (!string.IsNullOrWhiteSpace(audio.Text)) args.AddRange(new[] { "--audio-device", audio.Text.Trim() });
                string capture = captureResolution.Text.Trim();
                if (capture == "機器の既定" || (link != null && capture == "出力と同じ")) args.AddRange(new[] { "--capture-size", "auto" });
                else if (capture.Length > 0 && capture != "出力と同じ") args.AddRange(new[] { "--capture-size", capture });
                break;
            case 2: args.AddRange(new[] { "--input", video }); break;
            case 3:
                var chosen = (GameWindow)gameWindow.SelectedItem;
                args.AddRange(new[] { "--window", chosen.Argument, "--backend", "ffmpeg" });
                if (!onlyPreview && (link == null ? gameAudio.Checked : link.GameAudio)) args.Add("--window-audio");
                break;
        }
        if (!onlyPreview && buffer.SelectedIndex > 0) {
            string[] lengths = { "", "10", "30", "60" };
            args.AddRange(new[] { "--highlights", lengths[buffer.SelectedIndex] });
            if (audioPeaks.Checked) args.Add("--audio-peaks");
        }
        if (!onlyPreview) args.AddRange(new[] { "--audio-volume", volume.Value.ToString(), "--audio-meter" });
        string destination = onlyPreview || recordWithoutStreaming || link != null ? "" : rtmp.Text.Trim();
        if (destination.Length > 0) args.Add("--stream");
        if (link != null) {
            args.AddRange(new[] { "--live-link-port", LiveLink.Port.ToString(CultureInfo.InvariantCulture) });
            if (link.GameAudio) args.Add("--live-link-game-audio");
        }
        if (overlay.Text.Length > 0)
            args.AddRange(new[] { "--overlay", overlay.Text, "--overlay-opacity", opacity.Value.ToString() });
        if (!string.IsNullOrWhiteSpace(cameraUrl.Text))
            args.AddRange(new[] { "--camera-url", cameraUrl.Text.Trim() });
        if (onlyPreview || livePreview.Checked) {
            try {
                preview.Begin();
                args.AddRange(preview.Arguments());
            } catch (System.Net.Sockets.SocketException error) {
                preview.End();
                if (onlyPreview) { status.Text = "プレビューを開始できませんでした。"; return; }
                encoderStatus.Text = error.Message;
            }
        }
        Launch(args, !onlyPreview, destination, onlyPreview, link: link);
        if (engine == null) preview.End();
        else if (link != null) clipStatus.Text = "リンク配信の映像を準備しています。";
    }

    static string Quote(string argument)
    {
        string escaped = Regex.Replace(argument, @"(\\*)""", "$1$1\\\"");
        return "\"" + Regex.Replace(escaped, @"(\\+)$", "$1$1") + "\"";
    }

    void Launch(IEnumerable<string> args, bool record, string destination, bool onlyPreview = false, bool shortExport = false, bool conversion = false, LiveLink link = null)
    {
        var info = new ProcessStartInfo {
            FileName = Engine, Arguments = string.Join(" ", args.Select(Quote)), UseShellExecute = false,
            CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true,
            RedirectStandardInput = true, StandardOutputEncoding = Encoding.UTF8, StandardErrorEncoding = Encoding.UTF8
        };
        info.EnvironmentVariables.Remove("STREAM_SMASH_LINK_TOKEN");
        if (link != null) info.EnvironmentVariables["STREAM_SMASH_LINK_TOKEN"] = link.Token;
        if (destination.Length > 0) info.EnvironmentVariables["STREAM_SMASH_RTMP_URL"] = destination;
        else {
            info.EnvironmentVariables.Remove("STREAM_SMASH_RTMP_URL");
            info.EnvironmentVariables.Remove("SMASH_MEDIA_RTMP_URL");
        }
        if (backendChoice.SelectedIndex > 0) info.EnvironmentVariables["SMASH_MEDIA_BACKEND"] = Backends[backendChoice.SelectedIndex];
        var child = new Process { StartInfo = info };
        child.OutputDataReceived += ReceiveLine;
        child.ErrorDataReceived += ReceiveLine;
        try { child.Start(); }
        catch (System.ComponentModel.Win32Exception error) {
            child.Dispose();
            status.Text = "Could not start the Rust engine: " + error.Message;
            return;
        }
        activity.Clear();
        if (record) encoderStatus.Text = "";
        closedPipes = 0;
        engine = child;
        liveLink = link;
        recording = record;
        if (record) {
            duration = TimeSpan.FromMinutes((double)stopMinutes.Value);
            elapsed.Restart();
            nextCapacity = DateTime.MinValue;
        }
        if (record) currentRecording = null;
        exporting = shortExport || conversion;
        converting = conversion;
        previewing = onlyPreview;
        stopping = false;
        highlightPending = false;
        status.Text = record ? "録画を開始しています…" : onlyPreview ? "プレビュー中" : conversion ? "ファイルを変換しています…" : shortExport ? "ショート動画を書き出しています…" : "接続機器を検索しています…";
        UpdateControls();
        child.BeginOutputReadLine();
        child.BeginErrorReadLine();
    }

    void ReceiveLine(object sender, DataReceivedEventArgs args)
    {
        if (args.Data == null) Interlocked.Increment(ref closedPipes);
        else messages.Enqueue(args.Data);
    }

    void StopRecording()
    {
        if (stopping || engine == null || engine.HasExited) return;
        try {
            engine.StandardInput.WriteLine("q");
            engine.StandardInput.Flush();
            stopping = true;
            status.Text = pendingLink != null ? "プレビューからリンク配信に切り替えています…" : previewing ? "プレビューを停止しています…" : "録画を保存しています…";
            UpdateControls();
        } catch (IOException error) { status.Text = error.Message; }
    }

    void SaveHighlight()
    {
        try {
            engine.StandardInput.WriteLine("h");
            engine.StandardInput.Flush();
            highlightPending = true;
            clipStatus.Text = "見せ場を保存しています…";
            UpdateControls();
        } catch (IOException error) { clipStatus.Text = error.Message; }
    }

    void SaveMarker(string kind)
    {
        if (!markers.Enabled || engine == null || engine.HasExited) return;
        try {
            engine.StandardInput.WriteLine("mark " + kind);
            engine.StandardInput.Flush();
        } catch (IOException error) { clipStatus.Text = error.Message; }
    }

    void ReadActivity()
    {
        if (engine == null) return;
        string line;
        while (messages.TryDequeue(out line)) {
            if (recording && line.StartsWith("Recording: ", StringComparison.Ordinal))
                currentRecording = Path.Combine(Path.GetFullPath(folder.Text), Path.GetFileName(line.Substring("Recording: ".Length)));
            if (line.StartsWith("Marker saved: ", StringComparison.Ordinal)) {
                var marker = line.Substring("Marker saved: ".Length).Split(' ');
                if (marker.Length == 3) {
                    string kind = marker[0] == "knockout" ? "撃墜" : marker[0] == "match-end" ? "試合終了" : "注目";
                    clipStatus.Text = mobileResult = string.Format("{0}  {1}（マーカー {2} 件）", kind, marker[1], marker[2]);
                    continue;
                }
            }
            if (line.StartsWith("Marker unavailable: ", StringComparison.Ordinal))
                clipStatus.Text = mobileResult = "マーカーを保存できませんでした。録画が進んでから試してください。";
            if (line.StartsWith("Short saved: ", StringComparison.Ordinal)) {
                latestClip = line.Substring("Short saved: ".Length);
                openClip.Enabled = true;
            }
            if (line.StartsWith("Audio level: ", StringComparison.Ordinal)) {
                double level;
                if (double.TryParse(line.Substring("Audio level: ".Length), NumberStyles.Float,
                    CultureInfo.InvariantCulture, out level))
                    audioLevel.Value = (int)Math.Max(0, Math.Min(60, level + 60));
                continue;
            }
            if (!recording && (line.StartsWith("video\t") || line.StartsWith("audio\t"))) {
                var choices = line.StartsWith("video\t") ? source : audio;
                choices.Items.Add(line.Substring(6));
                continue;
            }
            bool manualClip = line.StartsWith("Highlight saved: ", StringComparison.Ordinal);
            if (manualClip || line.StartsWith("Audio highlight saved: ", StringComparison.Ordinal)) {
                string name = Path.GetFileName(line.Substring(line.IndexOf(": ", StringComparison.Ordinal) + 2));
                latestClip = Path.Combine(Path.GetFullPath(folder.Text), name);
                clipStatus.Text = (manualClip ? "見せ場を保存しました　" : "音の盛り上がりを自動保存しました　") + name;
                openClip.Enabled = true;
                if (manualClip) highlightPending = false;
                mobileResult = "見せ場を保存しました。";
                UpdateControls();
            } else if (line.StartsWith("Highlight unavailable: ")) {
                clipStatus.Text = "クリップを保存できませんでした。詳細はログを確認してください。";
                highlightPending = false;
                mobileResult = "見せ場の保存に失敗しました。";
                UpdateControls();
            }
            if (line.StartsWith("Encoder: ", StringComparison.Ordinal))
                encoderStatus.Text = "使用中のエンコーダー　" + line.Substring("Encoder: ".Length);
            if (line.StartsWith("Media time: ", StringComparison.Ordinal)) {
                if (!stopping && recording)
                    status.Text = line.Substring("Media time: ".Length) + "  ｜  録画中";
                continue;
            }
            var progress = Progress.Match(line);
            if (progress.Success) {
                if (!stopping) {
                    var fields = progress.Groups;
                    status.Text = string.Format("{0}  ｜  {1} フレーム  ｜  間引き {2}・重複 {3}  ｜  配信再試行 {4}",
                        fields[1].Value.Split('.')[0], fields[2], fields[3], fields[4], fields[5]);
                    if (fields[6].Success) status.Text += string.Format("  ｜  処理 {0} fps", fields[6]);
                }
            } else {
                if (activity.TextLength > 20000) activity.Text = activity.Text.Substring(10000);
                activity.AppendText(line + Environment.NewLine);
            }
        }
        if (!engine.HasExited || Interlocked.CompareExchange(ref closedPipes, 0, 0) != 2 || !messages.IsEmpty) return;
        bool wasCapture = recording || previewing;
        bool beginRecording = recordAfterPreview && !closing && (pendingLink == null || engine.ExitCode == 0);
        if (!beginRecording) pendingLink = null;
        bool beginShort = recording && !closing && engine.ExitCode == 0 && autoShort.Checked && currentRecording != null;
        status.Text = engine.ExitCode == 0
            ? (converting ? "変換したファイルを保存しました" : exporting ? "ショート動画を保存しました" : recording ? "録画を保存しました" : previewing ? "プレビューを停止しました" : string.Format("映像機器 {0} 台・音声機器 {1} 台", source.Items.Count, audio.Items.Count))
            : "処理に失敗しました。詳細はログを確認してください。";
        engine.Dispose();
        engine = null;
        if (liveLink != null) clipStatus.Text = "配信を終了しました。視聴リンクは無効です。";
        liveLink = null;
        exporting = false;
        converting = false;
        audioLevel.Value = 0;
        previewing = false;
        if (recording) {
            elapsed.Reset();
            duration = TimeSpan.Zero;
            stopMinutes.Value = 0;
            nextCapacity = DateTime.MinValue;
        }
        recording = false;
        stopping = false;
        recordAfterPreview = false;
        if (wasCapture) preview.End();
        UpdateControls();
        if (closing) Close();
        else if (beginRecording) StartCapture(false);
        else if (beginShort) {
            string output = Path.ChangeExtension(currentRecording, ".short.mp4");
            Launch(new[] { "short", output, currentRecording }, false, "", shortExport: true);
        }
    }
}
