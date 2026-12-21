using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using System.Windows.Automation;

namespace YyIme;

internal static class WindowsInput
{
    public const int HotkeyMessage = 0x0312;
    public const int HotkeyId = 1;
    private const uint ModAltControlNoRepeat = 0x4003;

    public static bool Register(nint window) => RegisterHotKey(window, HotkeyId, ModAltControlNoRepeat, (uint)'K');
    public static void Unregister(nint window) => UnregisterHotKey(window, HotkeyId);

    public sealed record Target(nint Window, uint Thread, uint Process, nint Focus)
    {
        public bool SameFocus()
        {
            if (GetForegroundWindow() != Window ||
                GetWindowThreadProcessId(Window, out uint process) != Thread || process != Process) return false;
            return Focus == 0 || FocusedControl(Thread) == Focus;
        }
    }

    public static Target? Capture(nint panel)
    {
        nint hwnd = GetForegroundWindow();
        if (hwnd == 0 || hwnd == panel) return null;
        uint thread = GetWindowThreadProcessId(hwnd, out uint process);
        if (thread == 0 || process == Environment.ProcessId) return null;
        return new(hwnd, thread, process, FocusedControl(thread));
    }

    public static string SelectedText(Target target)
    {
        if (!target.SameFocus()) return "";
        try
        {
            var element = AutomationElement.FocusedElement;
            if (element is null || element.Current.IsPassword ||
                !element.TryGetCurrentPattern(TextPattern.Pattern, out var pattern)) return "";
            var ranges = ((TextPattern)pattern).GetSelection();
            if (ranges.Length != 1) return "";
            var text = ranges[0].GetText(4001);
            return target.SameFocus() && text.Length <= 4000 ? text : "";
        }
        catch (Exception e) when (e is ElementNotAvailableException or InvalidOperationException or COMException)
        {
            return "";
        }
    }

    public static bool Restore(Target target) =>
        GetWindowThreadProcessId(target.Window, out uint process) == target.Thread &&
        process == target.Process && SetForegroundWindow(target.Window);

    public static bool TypeText(string text)
    {
        if (new[] { 0x10, 0x11, 0x12, 0x5b, 0x5c }.Any(key => GetAsyncKeyState(key) < 0)) return false;
        var events = new List<Input>(text.Length * 2);
        foreach (var c in text.Replace("\r\n", "\n").Replace('\r', '\n'))
        {
            var code = c == '\n' ? '\r' : c;
            events.Add(new Input { Type = 1, Data = new InputData { Keyboard = new Keyboard { Scan = code, Flags = 4 } } });
            events.Add(new Input { Type = 1, Data = new InputData { Keyboard = new Keyboard { Scan = code, Flags = 6 } } });
        }
        return SendInput((uint)events.Count, events.ToArray(), Marshal.SizeOf<Input>()) == events.Count;
    }

    private static nint FocusedControl(uint thread)
    {
        var data = new ThreadInfo { Size = Marshal.SizeOf<ThreadInfo>() };
        return GetGUIThreadInfo(thread, ref data) ? data.Focus : 0;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Input { public uint Type; public InputData Data; }
    [StructLayout(LayoutKind.Explicit)]
    private struct InputData
    {
        [FieldOffset(0)] public Keyboard Keyboard;
        [FieldOffset(0)] public Mouse Mouse;
    }
    [StructLayout(LayoutKind.Sequential)]
    private struct Keyboard { public ushort Key, Scan; public uint Flags, Time; public nuint Extra; }
    [StructLayout(LayoutKind.Sequential)]
    private struct Mouse { public int X, Y; public uint Data, Flags, Time; public nuint Extra; }
    [StructLayout(LayoutKind.Sequential)]
    private struct ThreadInfo
    {
        public int Size;
        public uint Flags;
        public nint Active, Focus, Capture, Menu, MoveSize, Caret;
        public int Left, Top, Right, Bottom;
    }

    [DllImport("user32.dll")] private static extern bool RegisterHotKey(nint hwnd, int id, uint modifiers, uint key);
    [DllImport("user32.dll")] private static extern bool UnregisterHotKey(nint hwnd, int id);
    [DllImport("user32.dll")] private static extern bool SetForegroundWindow(nint hwnd);
    [DllImport("user32.dll")] private static extern nint GetForegroundWindow();
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(nint hwnd, out uint process);
    [DllImport("user32.dll")] private static extern bool GetGUIThreadInfo(uint thread, ref ThreadInfo info);
    [DllImport("user32.dll")] private static extern short GetAsyncKeyState(int key);
    [DllImport("user32.dll")] private static extern uint SendInput(uint count, Input[] inputs, int size);
}
