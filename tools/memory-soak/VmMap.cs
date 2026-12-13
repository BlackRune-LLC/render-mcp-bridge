using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

// Read-only map of a test process's committed private memory, grouped by allocation base.
public static class VmMap
{
    [StructLayout(LayoutKind.Sequential)]
    struct MEMORY_BASIC_INFORMATION
    {
        public IntPtr BaseAddress, AllocationBase;
        public uint AllocationProtect;
        public ushort PartitionId;
        public IntPtr RegionSize;
        public uint State, Protect, Type;
    }

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
    [DllImport("kernel32.dll")]
    static extern bool CloseHandle(IntPtr h);
    [DllImport("kernel32.dll")]
    static extern IntPtr VirtualQueryEx(IntPtr h, IntPtr address, out MEMORY_BASIC_INFORMATION info, IntPtr length);

    const uint PROCESS_QUERY_INFORMATION = 0x400;
    const uint MEM_COMMIT = 0x1000, MEM_PRIVATE = 0x20000;
    const uint PAGE_GUARD = 0x100;

    // Returns lines: allocationBase,committedPrivateBytes,reservedBytes,hasGuardPage
    public static string Snapshot(int pid)
    {
        IntPtr h = OpenProcess(PROCESS_QUERY_INFORMATION, false, pid);
        if (h == IntPtr.Zero) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        var committed = new SortedDictionary<long, long>();
        var reserved = new Dictionary<long, long>();
        var guard = new HashSet<long>();
        try
        {
            long address = 0;
            MEMORY_BASIC_INFORMATION info;
            int size = Marshal.SizeOf(typeof(MEMORY_BASIC_INFORMATION));
            while (VirtualQueryEx(h, new IntPtr(address), out info, new IntPtr(size)) != IntPtr.Zero)
            {
                long region = info.RegionSize.ToInt64();
                if (info.Type == MEM_PRIVATE)
                {
                    long b = info.AllocationBase.ToInt64();
                    long r;
                    reserved.TryGetValue(b, out r);
                    reserved[b] = r + region;
                    if (info.State == MEM_COMMIT)
                    {
                        long c;
                        committed.TryGetValue(b, out c);
                        committed[b] = c + region;
                        if ((info.Protect & PAGE_GUARD) != 0) guard.Add(b);
                    }
                }
                long next = info.BaseAddress.ToInt64() + region;
                if (next <= address) break;
                address = next;
            }
        }
        finally { CloseHandle(h); }
        var text = new StringBuilder();
        foreach (var pair in committed)
            text.AppendLine(string.Format("{0:X},{1},{2},{3}", pair.Key, pair.Value, reserved[pair.Key], guard.Contains(pair.Key) ? 1 : 0));
        return text.ToString();
    }
}
