#requires -Version 7
# Memory soak for the Render Bridge app on Windows. Starts each build with
# --job-monitor on its own hidden desktop (no window or tray icon on yours),
# with its own fixture data folder, samples memory by PID into a CSV, and stops
# only the PIDs it started, pass or fail. See README.md in this directory.
#
#   pwsh tools/memory-soak/soak.ps1 -Out <empty output folder> -Minutes 35 -IntervalSeconds 60 `
#       -Runs 'old-up=C:\path\old.exe=http://127.0.0.1:8188=7', 'new-down=C:\path\new.exe=http://127.0.0.1:47613=7'
#
# Each run is label=exe=comfyUrl=show. show is 7 (minimized) or 4 (normal window).
# Use a local stub or an unused loopback port for comfyUrl. The app only reads
# ComfyUI's queue and status; it queues no jobs.
param(
    [Parameter(Mandatory)][string]$Out,
    [Parameter(Mandatory)][string[]]$Runs,
    [int]$Minutes = 5,
    [int]$IntervalSeconds = 30,
    [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Name = 'soak',
    # Seconds after the start for the first region map; the second is taken at the end.
    [int]$SnapshotAt = 150,
    [ValidateRange(1,65535)][int]$McpPort = 47614,
    [hashtable]$Servers = @{}
)
$ErrorActionPreference = 'Stop'
Add-Type -Path (Join-Path $PSScriptRoot 'HiddenDesktop.cs')
Add-Type -Path (Join-Path $PSScriptRoot 'VmMap.cs')
New-Item -ItemType Directory -Force $Out | Out-Null

$runtimeFiles = 'comfy_mcp_server.py', 'setup_render_bridge.py', 'verify_render_bridge.py', 'requirements.txt', 'LICENSE'
$started = @()
$csv = Join-Path $Out "$Name.csv"
$log = Join-Path $Out "$Name.log"
if ((Test-Path -LiteralPath $csv) -or (Test-Path -LiteralPath $log)) { throw "Choose a new soak name or output folder." }
"label,elapsed_s,private_mb,working_set_mb,handles,threads,cpu_s" | Set-Content $csv
$originalLocalData = $env:LOCALAPPDATA
$originalTokenPath = $env:MCP_TOKEN_FILE
$originalMcpPort = $env:MCP_PORT
$probes = @()
try {
    $index = 0
    foreach ($run in $Runs) {
        $label, $exe, $comfy, $show = $run -split '=', 4
        if ($label -cnotmatch '^[a-zA-Z0-9_-]+$' -or $show -notin '4','7' -or
            $comfy -cnotmatch '^http://127\.0\.0\.1:[1-9][0-9]{0,4}$') { throw "Invalid soak run: $label" }
        $exe = (Resolve-Path -LiteralPath $exe).ProviderPath
        $index++
        # A fresh fixture installation per run, never a real one.
        $data = Join-Path $Out "data-$Name-$label"
        if (Test-Path -LiteralPath $data) { throw "Fixture already exists: $data" }
        $app = Join-Path $data 'app'
        New-Item -ItemType Directory -Force (Join-Path $app '.venv\Scripts') | Out-Null
        New-Item -ItemType File (Join-Path $app '.venv\Scripts\python.exe') | Out-Null
        foreach ($file in $runtimeFiles) { New-Item -ItemType File (Join-Path $app $file) | Out-Null }
        foreach ($dir in 'input', 'output', 'models') { New-Item -ItemType Directory (Join-Path $data $dir) | Out-Null }
        # The test supervisor owns this listener, or reserves the port without listening.
        $port = if ($Servers.ContainsKey($label)) { $Servers[$label].Port } else { $McpPort }
        Set-Content -LiteralPath (Join-Path $data 'mcp-port') -Value $port -NoNewline
        @{ COMFY_ROOT = $data; COMFY_URL = $comfy; PAUSE_FLAG = (Join-Path $data 'gaming_mode.flag') } |
            ConvertTo-Json | Set-Content -LiteralPath (Join-Path $data 'settings.json')
        $desktop = "rb-soak-$PID-$index"
        $command = "`"$exe`" --job-monitor --data-dir `"$data`""
        $env:LOCALAPPDATA = (New-Item -ItemType Directory (Join-Path $data 'localappdata')).FullName
        $env:MCP_TOKEN_FILE = Join-Path $data 'unused-credential'
        $env:MCP_PORT = $null
        $launch = [HiddenDesktop]::Start($desktop, $exe, $command, $data, [int16]$show)
        $processId = $launch.ProcessId
        # Holding the process object keeps its handle, so the PID cannot be reused before the stop.
        try {
            $process = [Diagnostics.Process]::GetProcessById($processId)
            $null = $process.Handle
        } catch {
            $launch.Dispose()
            throw
        }
        $started += [pscustomobject]@{ Label = $label; Pid = $processId; Process = $process; Desktop = $launch }
        "$(Get-Date -Format o) started $label pid=$processId desktop=$desktop comfy=$comfy show=$show" | Add-Content $log
        if ($Servers.ContainsKey($label)) {
            $server = $Servers[$label]
            $probes += [pscustomobject]@{ Label = "$label-mcp"; Pid = $server.Process.Id; Process = $server.Process }
            if ($server.Launcher -and $server.Launcher.Id -ne $server.Process.Id) {
                $probes += [pscustomobject]@{ Label = "$label-helper"; Pid = $server.Launcher.Id; Process = $server.Launcher }
            }
        }
    }
    $begin = Get-Date
    $deadline = $begin.AddMinutes($Minutes)
    while ($true) {
        $elapsed = [int]((Get-Date) - $begin).TotalSeconds
        foreach ($run in ($started + $probes)) {
            $process = $run.Process
            $process.Refresh()
            if ($process.HasExited) {
                "$(Get-Date -Format o) $($run.Label) pid=$($run.Pid) exited" | Add-Content $log
                throw "Monitor $($run.Label) exited early."
            }
            [string]::Format([cultureinfo]::InvariantCulture, '{0},{1},{2:F1},{3:F1},{4},{5},{6:F1}', @(
                $run.Label, $elapsed, ($process.PrivateMemorySize64 / 1MB), ($process.WorkingSet64 / 1MB),
                $process.HandleCount, $process.Threads.Count, $process.TotalProcessorTime.TotalSeconds
            )) | Add-Content $csv
        }
        if (!$modulesSaved -and $elapsed -ge 60) {
            $modulesSaved = $true
            foreach ($run in ($started + $probes)) {
                $run.Process.Modules | Select-Object ModuleName, ModuleMemorySize, FileName |
                    Export-Csv -LiteralPath (Join-Path $Out "$Name-$($run.Label)-modules.csv")
            }
        }
        if ($elapsed -ge $SnapshotAt -and !$vmFirst) {
            $vmFirst = $true
            foreach ($run in ($started + $probes)) { [VmMap]::Snapshot($run.Pid) | Set-Content (Join-Path $Out "$Name-$($run.Label)-vm1.csv") }
        }
        if ((Get-Date) -ge $deadline) {
            foreach ($run in ($started + $probes)) { [VmMap]::Snapshot($run.Pid) | Set-Content (Join-Path $Out "$Name-$($run.Label)-vm2.csv") }
            break
        }
        Start-Sleep -Seconds $IntervalSeconds
    }
    "$(Get-Date -Format o) finished" | Add-Content $log
}
catch {
    "$(Get-Date -Format o) failed: $_" | Add-Content $log
    throw
}
finally {
    $env:LOCALAPPDATA = $originalLocalData
    $env:MCP_TOKEN_FILE = $originalTokenPath
    $env:MCP_PORT = $originalMcpPort
    foreach ($run in $started) {
        try {
            if (!$run.Process.HasExited) { $run.Process.Kill(); $run.Process.WaitForExit(10000) | Out-Null }
            "$(Get-Date -Format o) stopped $($run.Label) pid=$($run.Pid)" | Add-Content $log
        } finally {
            $run.Process.Dispose()
            $run.Desktop.Dispose()
        }
    }
}
