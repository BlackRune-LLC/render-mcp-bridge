$ErrorActionPreference = 'Stop'
$program = $env:RENDER_BRIDGE_UNINSTALL_IMAGE
$folder = [IO.Path]::GetDirectoryName($program)
try {
    # Use a handle for deletion so changing the name after verification cannot
    # redirect removal to another file. The staged image is pinned while it runs.
    Add-Type -TypeDefinition @"
using System;
using System.IO;
using System.ComponentModel;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

public static class RenderBridgeUninstall {
    [StructLayout(LayoutKind.Sequential)]
    struct FileInfo {
        public uint Attributes;
        public System.Runtime.InteropServices.ComTypes.FILETIME Created, Accessed, Written;
        public uint Volume, SizeHigh, SizeLow, Links, IndexHigh, IndexLow;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern SafeFileHandle CreateFile(
        string path, uint access, uint share, IntPtr security, uint mode, uint flags, IntPtr template);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetFileInformationByHandle(SafeFileHandle file, out FileInfo info);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool SetFileInformationByHandle(SafeFileHandle file, int type, ref byte delete, uint size);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int MessageBoxW(IntPtr owner, string text, string title, uint flags);

    public static SafeFileHandle Open(string path, bool directory, bool delete, uint share) {
        uint flags = 0x00200000; // Open the reparse point itself.
        if (directory) flags |= 0x02000000; // A directory needs backup semantics.
        uint access = directory ? 0x81u : 0x80000000u;
        if (delete) access |= 0x00010000;
        var handle = CreateFile(path, access, share, IntPtr.Zero, 3, flags, IntPtr.Zero);
        if (handle.IsInvalid) throw new Win32Exception();
        FileInfo info;
        if (!GetFileInformationByHandle(handle, out info) ||
            (info.Attributes & 0x400) != 0 ||
            ((info.Attributes & 0x10) != 0) != directory ||
            (!directory && info.Links != 1)) {
            handle.Dispose();
            throw new IOException("Unexpected uninstall entry");
        }
        return handle;
    }

    public static string Id(SafeFileHandle handle) {
        FileInfo info;
        if (!GetFileInformationByHandle(handle, out info)) throw new Win32Exception();
        return String.Format("{0:x}-{1:x}-{2:x}", info.Volume, info.IndexHigh, info.IndexLow);
    }

    public static void DeleteImage(SafeFileHandle handle) {
        var elapsed = System.Diagnostics.Stopwatch.StartNew();
        while (true) {
            try {
                Delete(handle);
                return;
            } catch (Win32Exception error) {
                if ((error.NativeErrorCode != 5 && error.NativeErrorCode != 32
                    && error.NativeErrorCode != 33) || elapsed.ElapsedMilliseconds >= 2000) throw;
                // Process exit can signal before Windows releases the image section.
                System.Threading.Thread.Sleep(20);
            }
        }
    }

    public static void DeleteEmptyStage(SafeFileHandle handle, string directory, string image) {
        var elapsed = System.Diagnostics.Stopwatch.StartNew();
        while (true) {
            try {
                Delete(handle);
                return;
            } catch (Win32Exception error) {
                if (error.NativeErrorCode != 145 || elapsed.ElapsedMilliseconds >= 2000) throw;
                // An image marked for deletion can remain visible until the filesystem
                // releases it. Leave any other entry alone.
                foreach (string entry in Directory.EnumerateFileSystemEntries(directory)) {
                    if (!String.Equals(entry, image, StringComparison.OrdinalIgnoreCase)) throw;
                }
                System.Threading.Thread.Sleep(20);
            }
        }
    }

    static void Delete(SafeFileHandle handle) {
        byte delete = 1;
        if (!SetFileInformationByHandle(handle, 4, ref delete, 1)) throw new Win32Exception();
    }
}
"@
    $directory = [RenderBridgeUninstall]::Open($folder, $true, $true, 3)
    try {
        $image = [RenderBridgeUninstall]::Open($program, $false, $false, 5)
        try {
            $pin = [RenderBridgeUninstall]::Open($program, $false, $false, 1)
            try {
                if ([RenderBridgeUninstall]::Id($pin) -cne $env:RENDER_BRIDGE_UNINSTALL_ID) {
                    throw 'The staged uninstaller was replaced.'
                }
                $start = New-Object System.Diagnostics.ProcessStartInfo
                $start.FileName = $program
                $start.Arguments = $env:RENDER_BRIDGE_UNINSTALL_ARGS
                $start.WorkingDirectory = [Environment]::SystemDirectory
                $start.UseShellExecute = $false
                $start.CreateNoWindow = $true
                $process = [Diagnostics.Process]::Start($start)
            } finally { $pin.Dispose() }
            try { $process.WaitForExit() } finally { $process.Dispose() }
            $delete = [RenderBridgeUninstall]::Open($program, $false, $true, 1)
            try {
                if ([RenderBridgeUninstall]::Id($delete) -cne $env:RENDER_BRIDGE_UNINSTALL_ID) {
                    throw 'The staged uninstaller was replaced.'
                }
                [RenderBridgeUninstall]::DeleteImage($delete)
            } finally { $delete.Dispose() }
        } finally { $image.Dispose() }
        [RenderBridgeUninstall]::DeleteEmptyStage($directory, $folder, $program)
    } finally { $directory.Dispose() }
} catch {
    $message = "Check the temporary uninstaller files at $folder."
    if ('RenderBridgeUninstall' -as [type]) {
        [void][RenderBridgeUninstall]::MessageBoxW([IntPtr]::Zero, $message, 'Render Bridge', 0x30)
    } else {
        # Script compilation can fail under a restricted PowerShell policy.
        try {
            $dialog = New-Object -ComObject WScript.Shell
            [void]$dialog.Popup($message, 0, 'Render Bridge', 0x30)
        } catch { }
    }
    exit 1
}
