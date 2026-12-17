using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text.RegularExpressions;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows.Forms;

sealed class FunnelPlan
{
    public int Port;
    public string Origin;
    public bool Existing;
}

static class FunnelSetup
{
    public const string Mount = "/watch";
    public const string Target = "http://127.0.0.1:18717/watch";
    static readonly string InstallUrl = "https://tailscale.com/download/windows";
    static readonly int[] Ports = { 10000, 8443 };
    static readonly Regex HostPattern = new Regex(
        @"^(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.){2,5}ts\.net$",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);

    static IDictionary<string, object> Map(object v)
    {
        return v as IDictionary<string, object>;
    }

    static object Field(IDictionary<string, object> v, string key)
    {
        object value;
        return v != null && v.TryGetValue(key, out value) ? value : null;
    }

    static bool HasPort(IDictionary<string, object> config, int port, int depth)
    {
        if (config == null) return false;
        if (depth > 4) return true;
        string number = port.ToString(System.Globalization.CultureInfo.InvariantCulture);
        if (Field(Map(Field(config, "TCP")), number) != null) return true;
        foreach (string key in new[] { "Web", "AllowFunnel" })
        {
            var collection = Map(Field(config, key));
            if (collection != null && collection.Keys.Any(s => s.EndsWith(":" + number, StringComparison.Ordinal))) return true;
        }
        var foreground = Map(Field(config, "Foreground"));
        return foreground != null && foreground.Values.Any(v => HasPort(Map(v), port, depth + 1));
    }

    public static FunnelPlan Plan(string dnsName, string rawConfig)
    {
        string dns = (dnsName ?? "").TrimEnd('.').ToLowerInvariant();
        if (!HostPattern.IsMatch(dns)) return null;
        var json = new JavaScriptSerializer { MaxJsonLength = 300000, RecursionLimit = 24 };
        var config = Map(json.DeserializeObject(rawConfig));
        if (config == null && rawConfig.Trim() != "null") return null;
        foreach (string key in new[] { "Web", "AllowFunnel", "TCP", "Foreground" }) {
            var field = Field(config, key);
            if (field != null && Map(field) == null) return null;
        }
        foreach (int port in Ports)
        {
            string authority = dns + ":" + port;
            var web = Map(Field(Map(Field(config, "Web")), authority));
            var handlers = Map(Field(web, "Handlers"));
            var proxy = Map(Field(handlers, Mount) ?? Field(handlers, Mount + "/"));
            var tcp = Map(Field(Map(Field(config, "TCP")), port.ToString(System.Globalization.CultureInfo.InvariantCulture)));
            if (handlers != null && handlers.Count == 1 && proxy != null && object.Equals(Field(tcp, "HTTPS"), true)
                && object.Equals(Field(Map(Field(config, "AllowFunnel")), authority), true)
                && (object.Equals(Field(proxy, "Proxy"), Target) || object.Equals(Field(proxy, "Proxy"), Target + "/")))
                return new FunnelPlan { Port = port, Origin = "https://" + authority, Existing = true };
        }
        foreach (int port in Ports)
            if (!HasPort(config, port, 0))
                return new FunnelPlan { Port = port, Origin = "https://" + dns + ":" + port, Existing = false };
        return null;
    }

    static string Executable()
    {
        var folders = new[] { Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles) };
        return folders.Where(s => !string.IsNullOrWhiteSpace(s) && System.IO.Path.IsPathRooted(s))
            .Select(s => System.IO.Path.Combine(s, "Tailscale", "tailscale.exe"))
            .FirstOrDefault(File.Exists);
    }

    static string ReadJson(string exe, string args)
    {
        using (var p = new Process { StartInfo = new ProcessStartInfo(exe, args) {
            UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true,
        } })
        {
            p.Start();
            var output = p.StandardOutput.ReadToEndAsync();
            var errors = p.StandardError.ReadToEndAsync();
            if (!p.WaitForExit(3500))
            {
                try { p.Kill(); } catch (InvalidOperationException) { }
                return null;
            }
            if (p.ExitCode != 0 || !Task.WaitAll(new Task[] { output, errors }, 500)) return null;
            var raw = output.Result;
            return raw.Length <= 300000 ? raw : null;
        }
    }

    static FunnelPlan Check(string exe)
    {
        var state = ReadJson(exe, "status --json --peers=false");
        if (state == null) return null;
        var json = new JavaScriptSerializer { MaxJsonLength = 300000, RecursionLimit = 24 };
        var root = Map(json.DeserializeObject(state));
        if (!object.Equals(Field(root, "BackendState"), "Running")) return null;
        var dns = Field(Map(Field(root, "Self")), "DNSName") as string;
        var config = ReadJson(exe, "serve status --json");
        if (config == null) return null;
        return Plan(dns, config);
    }

    static void Open(string url)
    {
        Process.Start(new ProcessStartInfo(url) { UseShellExecute = true });
    }

    // Only a direct click can trigger elevation. Use the installed Tailscale executable,
    // with fixed arguments; never elevate the app, a shell, or a writable script.
    public static async Task<string> Configure(IWin32Window owner, Action<string> report)
    {
        var exe = Executable();
        if (exe == null) {
            if (MessageBox.Show(owner, "外部視聴の初期設定には配信PCのTailscaleが必要です。公式ダウンロードページを開きますか？",
                    "Tailscaleが見つかりません", MessageBoxButtons.YesNo, MessageBoxIcon.Information) == DialogResult.Yes)
                Open(InstallUrl);
            return null;
        }
        report("Tailscaleと既存の共有設定を確認中…");
        var plan = await Task.Run(() => Check(exe));
        if (plan == null) {
            report("設定できません。Tailscaleの接続、または10000/8443番の既存設定を確認してください。");
            return null;
        }
        if (plan.Existing) {
            report("配信用のHTTPS入口を確認しました。");
            return plan.Origin;
        }
        if (MessageBox.Show(owner,
            "配信専用のHTTPS入口を作ります。公開するのは視聴ページだけです。\r\n既存の設定には手を加えません。リンクを知っている人は視聴できます。\r\n\r\nWindowsとTailscaleに承認画面が出たら、このPCの所有者が承認してください。",
            "外部視聴を設定", MessageBoxButtons.OKCancel, MessageBoxIcon.Information,
            MessageBoxDefaultButton.Button2) != DialogResult.OK) {
            report("外部視聴の設定をキャンセルしました。");
            return null;
        }
        // Re-read the configuration immediately before asking Windows to elevate.
        var fresh = await Task.Run(() => Check(exe));
        if (fresh == null || fresh.Port != plan.Port || fresh.Origin != plan.Origin || fresh.Existing) {
            report("設定が変わったため中止しました。もう一度ご確認ください。");
            return null;
        }
        report("Windowsの許可と、必要に応じてTailscaleのブラウザー承認を待っています…");
        using (var apply = Process.Start(new ProcessStartInfo(exe,
            "funnel --bg --https=" + plan.Port + " --set-path=" + Mount + " " + Target) {
            UseShellExecute = true, Verb = "runas", WindowStyle = ProcessWindowStyle.Normal
        }))
        {
            if (apply == null || !await Task.Run(() => apply.WaitForExit(40000))) {
                report("承認後にもう一度「外部視聴を設定」を押して確認してください。");
                return null;
            }
        }
        var verified = await Task.Run(() => Check(exe));
        if (verified != null && verified.Existing && verified.Origin == plan.Origin) {
            report("外部視聴を設定しました。配信開始時に接続を確認します。");
            return verified.Origin;
        }
        report("配信用の入口を確認できません。Tailscaleの承認を済ませてからもう一度お試しください。");
        return null;
    }
}
