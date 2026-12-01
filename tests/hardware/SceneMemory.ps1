# Windows exposes physical availability and system-wide commit in a single native snapshot.
if (!('Victory.Hardware.SceneMemory' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;

namespace Victory.Hardware
{
    public static class SceneMemory
    {
        [StructLayout(LayoutKind.Sequential)]
        private struct PerformanceInfo
        {
            public uint Size;
            public UIntPtr CommitTotal, CommitLimit, CommitPeak, PhysicalTotal, PhysicalAvailable;
            public UIntPtr SystemCache, KernelTotal, KernelPaged, KernelNonpaged, PageSize;
            public uint Handles, Processes, Threads;
        }

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern bool K32GetPerformanceInfo(out PerformanceInfo info, uint size);
        [DllImport("kernel32.dll")]
        private static extern IntPtr GetCurrentProcess();
        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern bool K32EmptyWorkingSet(IntPtr process);

        public static bool ReleaseSupervisorPages()
        {
            // Only the test supervisor, after hashing and copying the seed.
            return K32EmptyWorkingSet(GetCurrentProcess());
        }

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern bool GetProcessWorkingSetSizeEx(IntPtr process, out UIntPtr min, out UIntPtr max, out uint flags);
        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern bool SetProcessWorkingSetSizeEx(IntPtr process, UIntPtr min, UIntPtr max, uint flags);

        public static void LimitResidentMiB(IntPtr child, int mib)
        {
            const uint HardMaxEnable = 4, HardMaxDisable = 8;
            UIntPtr min, max;
            uint flags;
            if (!GetProcessWorkingSetSizeEx(child, out min, out max, out flags))
                throw new Win32Exception(Marshal.GetLastWin32Error());
            var limit = new UIntPtr(checked((ulong)mib * 1048576));
            if (!SetProcessWorkingSetSizeEx(child, min, limit, (flags & ~HardMaxDisable) | HardMaxEnable))
                throw new Win32Exception(Marshal.GetLastWin32Error());
            if (!GetProcessWorkingSetSizeEx(child, out min, out max, out flags))
                throw new Win32Exception(Marshal.GetLastWin32Error());
            if ((flags & HardMaxEnable) == 0 || max != limit)
                throw new InvalidOperationException("Windows did not confirm the requested resident limit.");
        }

        public static long[] ReadMiB()
        {
            PerformanceInfo info;
            if (!K32GetPerformanceInfo(out info, (uint)Marshal.SizeOf(typeof(PerformanceInfo))))
                throw new Win32Exception(Marshal.GetLastWin32Error());
            ulong page = info.PageSize.ToUInt64();
            ulong used = info.CommitTotal.ToUInt64(), limit = info.CommitLimit.ToUInt64();
            if (page == 0 || info.PhysicalTotal.ToUInt64() == 0)
                throw new InvalidOperationException("Windows returned invalid memory counters.");
            return new long[] {
                checked((long)(info.PhysicalAvailable.ToUInt64() * page / 1048576)),
                checked((long)((limit > used ? limit - used : 0) * page / 1048576))
            };
        }
    }
}
'@
}

function Stop-SceneOnMemoryPressure {
    param([long[]]$Sample, [long]$MinAvailableMiB, [long]$MinCommitMiB, [Diagnostics.Process]$Child)
    if ($Sample.Count -ne 2 -or $Sample[0] -lt 0 -or $Sample[1] -lt 0) { throw 'Invalid Windows memory sample.' }
    if ($Sample[0] -gt $MinAvailableMiB -and $Sample[1] -gt $MinCommitMiB) { return }
    if ($null -ne $Child -and !$Child.HasExited) {
        try { $Child.Kill($true) } catch [InvalidOperationException] { if (!$Child.HasExited) { throw } }
    }
    "Available RAM $($Sample[0]) MiB (floor $MinAvailableMiB), commit headroom $($Sample[1]) MiB (floor $MinCommitMiB)."
}
