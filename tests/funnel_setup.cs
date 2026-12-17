using System;
using System.Reflection;

static class FunnelSetupTest
{
    const string Host = "studio.tailnet.ts.net";
    static void Yes(bool condition, string name) {
        if (!condition) throw new Exception("Failed: " + name);
    }

    static string Existing(string path, string target, string extras, bool isPublic) {
        return "{\"TCP\":{\"10000\":{\"HTTPS\":true}},\"Web\":{\"" + Host + ":10000\":{\"Handlers\":{\"" +
            path + "\":{\"Proxy\":\"" + target + "\"}" + extras + "}}},\"AllowFunnel\":{\"" +
            Host + ":10000\":" + (isPublic ? "true" : "false") + "}}";
    }

    static void Main() {
        var p = FunnelSetup.Plan(Host + ".", "null");
        Yes(p != null && p.Port == 10000 && !p.Existing && p.Origin == "https://" + Host + ":10000", "empty config");
        Yes(FunnelSetup.Plan("example.com", "{}") == null, "not Tailscale DNS");
        Yes(FunnelSetup.Plan(Host, "{\"TCP\":[]}") == null, "unknown TCP shape fails closed");
        p = FunnelSetup.Plan(Host, "{\"TCP\":{\"10000\":{\"HTTPS\":true},\"443\":{\"HTTPS\":true}}}");
        Yes(p != null && p.Port == 8443 && !p.Existing, "existing private Serve preserved");
        p = FunnelSetup.Plan(Host, "{\"Foreground\":{\"session\":{\"TCP\":{\"10000\":{\"HTTPS\":true}}}}}");
        Yes(p != null && p.Port == 8443 && !p.Existing, "foreground preserved");
        Yes(FunnelSetup.Plan(Host, "{\"TCP\":{\"10000\":{},\"8443\":{}}}") == null, "both occupied");
        p = FunnelSetup.Plan(Host, Existing(FunnelSetup.Mount, FunnelSetup.Target, "", true));
        Yes(p != null && p.Existing && p.Port == 10000, "reuse exact public target");
        p = FunnelSetup.Plan(Host, Existing(FunnelSetup.Mount, FunnelSetup.Target, "", false));
        Yes(p != null && !p.Existing && p.Port == 8443, "don't publish an existing private route");
        p = FunnelSetup.Plan(Host, Existing(FunnelSetup.Mount, FunnelSetup.Target, ",\"/another\":{\"Proxy\":\"http://127.0.0.1:90\"}", true));
        Yes(p != null && !p.Existing && p.Port == 8443, "don't reuse another app's mixed listener");
        p = FunnelSetup.Plan(Host, Existing(FunnelSetup.Mount, "http://127.0.0.1:8123/watch", "", true));
        Yes(p != null && !p.Existing && p.Port == 8443, "wrong service never used");
        Console.WriteLine("Funnel setup: allowed ports, same target only, private/public separation, no occupied-port overwrite");
    }
}
