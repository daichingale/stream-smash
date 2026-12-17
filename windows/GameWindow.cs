using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.Runtime.InteropServices;
using System.Text;

sealed class GameWindow
{
    readonly IntPtr handle;
    readonly uint processId;
    readonly string label;

    GameWindow(IntPtr handle, uint processId, string label)
    {
        this.handle = handle;
        this.processId = processId;
        this.label = label;
    }

    public override string ToString() { return label; }
    public string Argument
    {
        get {
            ulong id = IntPtr.Size == 8 ? unchecked((ulong)handle.ToInt64()) : unchecked((uint)handle.ToInt32());
            return id.ToString(CultureInfo.InvariantCulture) + ":" + processId.ToString(CultureInfo.InvariantCulture);
        }
    }

    public bool IsCurrent()
    {
        uint actual;
        return IsWindow(handle) && IsWindowVisible(handle)
            && GetWindowThreadProcessId(handle, out actual) != 0 && actual == processId;
    }

    public static List<GameWindow> Visible()
    {
        var list = new List<GameWindow>();
        uint current = GetCurrentProcessId();
        uint activeSession = 0;
        if (!ProcessIdToSessionId(current, out activeSession)) return list;
        EnumWindows((window, unused) => {
            uint pid, session;
            if (!IsWindowVisible(window) || GetWindow(window, 4) != IntPtr.Zero
                || GetWindowThreadProcessId(window, out pid) == 0 || pid == current || pid == 0
                || !ProcessIdToSessionId(pid, out session) || session != activeSession)
                return true;
            int length = GetWindowTextLength(window);
            if (length <= 0) return true;
            int cloaked;
            if (DwmGetWindowAttribute(window, 14, out cloaked, sizeof(int)) == 0 && cloaked != 0) return true;
            var text = new StringBuilder(Math.Min(length + 1, 385));
            if (GetWindowText(window, text, text.Capacity) == 0) return true;
            string title = text.ToString().Trim(), processName = "";
            if (title.Length == 0) return true;
            try { using (var process = Process.GetProcessById((int)pid)) processName = process.ProcessName; }
            catch (ArgumentException) { return true; }
            catch (System.ComponentModel.Win32Exception) { }
            if (processName.Length > 0) title += "  [" + processName + "]";
            list.Add(new GameWindow(window, pid, title));
            return true;
        }, IntPtr.Zero);
        list.Sort((a, b) => StringComparer.CurrentCultureIgnoreCase.Compare(a.label, b.label));
        return list;
    }

    delegate bool EnumerateProc(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumerateProc callback, IntPtr data);
    [DllImport("user32.dll")] static extern bool IsWindow(IntPtr window);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr window, uint relationship);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint processId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextLength(IntPtr window);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr window, StringBuilder text, int capacity);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr window, int attribute, out int value, int size);
    [DllImport("kernel32.dll")] static extern uint GetCurrentProcessId();
    [DllImport("kernel32.dll")] static extern bool ProcessIdToSessionId(uint pid, out uint sessionId);
}
