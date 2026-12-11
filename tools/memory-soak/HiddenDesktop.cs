using System;
using System.Runtime.InteropServices;
using System.Text;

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
    public static HiddenDesktop Start(string desktop, string exe, string commandLine, string directory, short showWindow)
    {
        IntPtr handle = CreateDesktopW(desktop, IntPtr.Zero, IntPtr.Zero, 0, GENERIC_ALL, IntPtr.Zero);
        if (handle == IntPtr.Zero)
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error(), "CreateDesktop");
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
            CloseDesktop(desktopHandle);
            desktopHandle = IntPtr.Zero;
        }
    }
}
