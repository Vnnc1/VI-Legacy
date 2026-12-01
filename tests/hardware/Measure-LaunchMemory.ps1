# Capture before starting the scene supervisor so the sampler can exit before admission.
#requires -Version 7.2
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$os = Get-CimInstance Win32_OperatingSystem -Property TotalVisibleMemorySize
$memory = Get-CimInstance Win32_PerfFormattedData_PerfOS_Memory
$stamp = [datetime]::UtcNow
$rows = @(Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Property Name,IDProcess,WorkingSetPrivate |
    Where-Object { $_.Name -notin '_Total','Idle' })
if (!$os.TotalVisibleMemorySize -or !$memory -or $null -eq $memory.AvailableMBytes -or !$rows.Count) {
    throw 'Windows memory counters are unavailable.'
}
function MiB([double]$bytes) { [Math]::Round($bytes / 1MB, 1) }
$apps = foreach ($group in ($rows | Group-Object { $_.Name -replace '#\d+$','' })) {
    [pscustomobject]@{
        Name = $group.Name
        Instances = $group.Count
        PrivateResidentMiB = MiB (($group.Group | Measure-Object WorkingSetPrivate -Sum).Sum)
    }
}
[pscustomobject]@{
    UTC = $stamp.ToString('o')
    TotalVisibleMiB = MiB ($os.TotalVisibleMemorySize * 1KB)
    AvailableMiB = $memory.AvailableMBytes
    FreeAndZeroMiB = MiB $memory.FreeAndZeroPageListBytes
    StandbyMiB = MiB ($memory.StandbyCacheCoreBytes + $memory.StandbyCacheNormalPriorityBytes + $memory.StandbyCacheReserveBytes)
    ModifiedMiB = MiB $memory.ModifiedPageListBytes
    NonpagedPoolMiB = MiB $memory.PoolNonpagedBytes
    ResidentPagedPoolMiB = MiB $memory.PoolPagedResidentBytes
    ResidentSystemCacheMiB = MiB $memory.SystemCacheResidentBytes
    CommitHeadroomMiB = MiB ($memory.CommitLimit - $memory.CommittedBytes)
    PrivateResidentMiB = MiB (($rows | Measure-Object WorkingSetPrivate -Sum).Sum)
    SamplerPrivateResidentMiB = MiB (($rows | Where-Object IDProcess -eq $PID | Measure-Object WorkingSetPrivate -Sum).Sum)
    Processes = @($apps | Sort-Object PrivateResidentMiB -Descending)
}
