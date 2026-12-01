# Driver checks run in the memory supervisor so a second PowerShell process
# does not compete with the title for RAM. Event-log failures stop the trial.
function Test-RadeonReset([datetimeoffset]$Since) {
    $utc = $Since.UtcDateTime.ToString('o')
    $filter = "*[System[EventID=4101 and TimeCreated[@SystemTime >= '$utc']]]"
    $query = [Diagnostics.Eventing.Reader.EventLogQuery]::new('System','LogName',$filter)
    $query.ReverseDirection = $true
    $reader = [Diagnostics.Eventing.Reader.EventLogReader]::new($query)
    try {
        $event = $reader.ReadEvent()
        if (!$event) { return $false }
        $event.Dispose()
        return $true
    } finally { $reader.Dispose() }
}

function Test-OtherSceneRuntime([int]$ChildId, [string]$Name = 'victory') {
    $instances = [Diagnostics.Process]::GetProcessesByName($Name)
    try {
        foreach ($instance in $instances) {
            if ($instance.Id -ne $ChildId) { return $true }
        }
        return $false
    } finally {
        foreach ($instance in $instances) { $instance.Dispose() }
    }
}

function Assert-RadeonReady($Adapters, [datetime]$Boot, [string]$Cooldown, $Settings) {
    if (!($Adapters | Where-Object { $_.Name -match 'RX 580' -and $_.Status -eq 'OK' -and $_.ConfigManagerErrorCode -eq 0 })) { throw 'RX 580 unavailable.' }
    if ((Get-Date) -lt $Boot.AddMinutes(30)) { throw 'Recent system restart.' }
    if (!(Test-Path -LiteralPath (Split-Path -Parent $Cooldown) -PathType Container)) { throw 'Cooldown directory unavailable.' }
    if ((Test-Path -LiteralPath $Cooldown) -and (Get-Item -LiteralPath $Cooldown).LastWriteTime -gt (Get-Date).AddMinutes(-30)) { throw 'Recent GPU cooldown.' }
    if (Test-RadeonReset ([datetimeoffset]::Now.AddMinutes(-10))) { throw 'Recent display driver reset.' }
    if (Get-Process -Name victory,MSIAfterburner,RTSS,RTSSHooksLoader,RTSSHooksLoader64 -ErrorAction SilentlyContinue) { throw 'Another runtime or overlay is active.' }
    foreach ($key in 'VICTORY_D3D12_WARP','VICTORY_D3D12_DEBUG','VICTORY_D3D12_DRED') {
        if ($Settings.ContainsKey($key)) { throw "Unexpected option in a physical trial: $key" }
    }
}
