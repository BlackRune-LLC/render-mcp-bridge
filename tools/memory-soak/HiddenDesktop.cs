using System;
using System.Collections.Concurrent;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

// Starts a program on a separate, never-shown desktop so its windows and any
// notification-area icon stay off the interactive desktop.
public sealed class HiddenDesktop : IDisposable
{
    IntPtr desktopHandle;
    public int ProcessId { get; private set; }

    HiddenDesktop(IntPtr desktopHandle, int processId)
    {
        this.desktopHandle = desktopHandle;
        ProcessId = processId;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct STARTUPINFO
    {
        public int cb;
        public string lpReserved;
        public string lpDesktop;
        public string lpTitle;
        public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute;
        public int dwFlags;
        public short wShowWindow;
        public short cbReserved2;
        public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct PROCESS_INFORMATION
    {
        public IntPtr hProcess, hThread;
        public int dwProcessId, dwThreadId;
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr CreateDesktopW(string name, IntPtr device, IntPtr mode, int flags, uint access, IntPtr attributes);

    [DllImport("user32.dll", SetLastError = true)]
    static extern bool CloseDesktop(IntPtr handle);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CreateProcessW(string app, StringBuilder command, IntPtr pa, IntPtr ta, bool inherit,
        int flags, IntPtr env, string dir, ref STARTUPINFO si, out PROCESS_INFORMATION pi);

    [DllImport("kernel32.dll")]
    static extern bool CloseHandle(IntPtr handle);

    const uint GENERIC_ALL = 0x10000000;
    const int STARTF_USESHOWWINDOW = 1;

    // showWindow: 7 = SW_SHOWMINNOACTIVE (minimized), 4 = SW_SHOWNOACTIVATE.
    public static HiddenDesktop Start(string desktop, string exe, string commandLine, string directory, short showWindow, bool simulateTray = false)
    {
        IntPtr handle = CreateDesktopW(desktop, IntPtr.Zero, IntPtr.Zero, 0, GENERIC_ALL, IntPtr.Zero);
        if (handle == IntPtr.Zero)
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error(), "CreateDesktop");
        if (simulateTray && !TryStartShell(handle))
        {
            CloseDesktop(handle);
            throw new InvalidOperationException("The private notification area did not start.");
        }
        var si = new STARTUPINFO();
        si.cb = Marshal.SizeOf(si);
        si.lpDesktop = "WinSta0\\" + desktop;
        si.dwFlags = STARTF_USESHOWWINDOW;
        si.wShowWindow = showWindow;
        PROCESS_INFORMATION pi;
        var command = new StringBuilder(commandLine);
        bool ok = CreateProcessW(exe, command, IntPtr.Zero, IntPtr.Zero, false, 0, IntPtr.Zero, directory, ref si, out pi);
        int error = Marshal.GetLastWin32Error();
        if (!ok)
        {
            StopShell(handle);
            CloseDesktop(handle);
            throw new System.ComponentModel.Win32Exception(error, "CreateProcess");
        }
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        return new HiddenDesktop(handle, pi.dwProcessId);
    }

    public void Dispose()
    {
        if (desktopHandle != IntPtr.Zero)
        {
            StopShell(desktopHandle);
            CloseDesktop(desktopHandle);
            desktopHandle = IntPtr.Zero;
        }
    }
    const uint WM_CLOSE = 0x0010;
    const uint WM_COPYDATA = 0x004A;

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct ShellClass
    {
        public uint style;
        public ShellProc procedure;
        public int classExtra, windowExtra;
        public IntPtr instance, icon, cursor, background;
        public string menuName, className;
    }

    delegate IntPtr ShellProc(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll", SetLastError = true)] static extern bool SetThreadDesktop(IntPtr desktop);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern ushort RegisterClassW(ref ShellClass windowClass);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr CreateWindowExW(
        uint extraStyle, string className, string title, uint style, int x, int y, int width,
        int height, IntPtr parent, IntPtr menu, IntPtr instance, IntPtr parameters);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr DefWindowProcW(
        IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")] static extern void PostQuitMessage(int exitCode);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern IntPtr GetModuleHandleW(string moduleName);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetMessageW(
        IntPtr message, IntPtr window, uint min, uint max);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr DispatchMessageW(IntPtr msg);

    static readonly ConcurrentDictionary<IntPtr, IntPtr> shells = new ConcurrentDictionary<IntPtr, IntPtr>();

    // Explorer owns the notification area on the interactive desktop. For
    // tray tests, acknowledge Shell_NotifyIcon on the private desktop only.
    static bool TryStartShell(IntPtr desktop)
    {
        var ready = new ManualResetEventSlim();
        var thread = new Thread(() => {
            IntPtr message = IntPtr.Zero;
            try
            {
                if (!SetThreadDesktop(desktop))
                    return;
                ShellProc procedure = (window, id, wParam, lParam) => {
                    if (id == WM_COPYDATA)
                        return new IntPtr(1);
                    if (id == WM_CLOSE)
                    {
                        PostQuitMessage(0);
                        return IntPtr.Zero;
                    }
                    return DefWindowProcW(window, id, wParam, lParam);
                };
                var windowClass = new ShellClass {
                    procedure = procedure, instance = GetModuleHandleW(null), className = "Shell_TrayWnd"
                };
                RegisterClassW(ref windowClass);
                var shell = CreateWindowExW(0, windowClass.className, "", 0, 0, 0, 0, 0,
                    IntPtr.Zero, IntPtr.Zero, windowClass.instance, IntPtr.Zero);
                if (shell == IntPtr.Zero)
                    return;
                shells[desktop] = shell;
                message = Marshal.AllocHGlobal(64);
                ready.Set();
                while (GetMessageW(message, IntPtr.Zero, 0, 0) > 0)
                    DispatchMessageW(message);
                GC.KeepAlive(procedure);
            }
            finally
            {
                if (message != IntPtr.Zero)
                    Marshal.FreeHGlobal(message);
                ready.Set();
            }
        });
        thread.IsBackground = true;
        thread.Start();
        return ready.Wait(4000) && shells.ContainsKey(desktop);
    }
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool EnumDesktopWindows(IntPtr desktop, EnumProc callback, IntPtr param);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out int pid);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr hwnd, StringBuilder name, int count);

    delegate bool EnumProc(IntPtr hwnd, IntPtr param);

    static void StopShell(IntPtr desktop)
    {
        IntPtr window;
        if (shells.TryRemove(desktop, out window))
            PostMessage(window, WM_CLOSE, IntPtr.Zero, IntPtr.Zero);
    }

    public bool HasHiddenTrayPanel()
    {
        bool hasTray = false, hasPanel = false, panelVisible = false;
        EnumDesktopWindows(desktopHandle, (window, _) => {
            int processId;
            GetWindowThreadProcessId(window, out processId);
            if (processId != ProcessId)
                return true;
            var name = new StringBuilder(128);
            GetClassName(window, name, name.Capacity);
            if (name.ToString() == "BlackRune.RenderBridge.Jobs.Tray")
                hasTray = true;
            else if (name.ToString() == "Window Class")
            {
                hasPanel = true;
                panelVisible |= IsWindowVisible(window);
            }
            return true;
        }, IntPtr.Zero);
        return hasTray && hasPanel && !panelVisible;
    }
}
