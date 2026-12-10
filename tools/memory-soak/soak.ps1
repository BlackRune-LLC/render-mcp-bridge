#requires -Version 7
# Memory soak for the Render Bridge app on Windows. Starts each build with
# --job-monitor on its own hidden desktop (no window or tray icon on yours),
# with its own fixture data folder, samples memory by PID into a CSV, and stops
# only the PIDs it started, pass or fail. See docs/handoff-ram.md.
#
#   pwsh tools/memory-soak/soak.ps1 -Out <empty output folder> -Minutes 35 -IntervalSeconds 60 `
#       -Runs 'old-up=C:\path\old.exe=http://127.0.0.1:8188=7', 'new-down=C:\path\new.exe=http://127.0.0.1:47613=7'
#
# Each run is label=exe=comfyUrl=show. show is 7 (minimized) or 4 (normal window).
# Point comfyUrl at a ComfyUI that is already running for the reachable case, or at
# an unused port for the unreachable case. The app only reads ComfyUI's queue and
# status; it queues no jobs.
param(
    [Parameter(Mandatory)][string]$Out,
    [Parameter(Mandatory)][string[]]$Runs,
    [int]$Minutes = 5,
    [int]$IntervalSeconds = 30,
    [string]$Name = 'soak',
    # Seconds after the start for the first region map; the second is taken at the end.
    [int]$SnapshotAt = 150
)
$ErrorActionPreference = 'Stop'
Add-Type -Path (Join-Path $PSScriptRoot 'HiddenDesktop.cs')
Add-Type -Path (Join-Path $PSScriptRoot 'VmMap.cs')
New-Item -ItemType Directory -Force $Out | Out-Null

$runtimeFiles = 'comfy_mcp_server.py', 'setup_render_bridge.py', 'verify_render_bridge.py', 'requirements.txt', 'LICENSE'
$started = @()
$csv = Join-Path $Out "$Name.csv"
$log = Join-Path $Out "$Name.log"
"label,elapsed_s,private_mb,working_set_mb,handles,threads,cpu_s" | Set-Content $csv
try {
    $index = 0
    foreach ($run in $Runs) {
        $label, $exe, $comfy, $show = $run -split '=', 4
        $index++
        # A fresh fixture installation per run, never a real one.
        $data = Join-Path $Out "data-$Name-$label"
        if (Test-Path $data) { Remove-Item -LiteralPath $data -Recurse -Force }
        $app = Join-Path $data 'app'
        New-Item -ItemType Directory -Force (Join-Path $app '.venv\Scripts') | Out-Null
        New-Item -ItemType File (Join-Path $app '.venv\Scripts\python.exe') | Out-Null
        foreach ($file in $runtimeFiles) { New-Item -ItemType File (Join-Path $app $file) | Out-Null }
        foreach ($dir in 'input', 'output', 'models') { New-Item -ItemType Directory (Join-Path $data $dir) | Out-Null }
        # An unused MCP port, so the app's server check never reaches a real Render Bridge.
        Set-Content -LiteralPath (Join-Path $data 'mcp-port') -Value '47614' -NoNewline
        @{ COMFY_ROOT = $data; COMFY_URL = $comfy; PAUSE_FLAG = (Join-Path $data 'gaming_mode.flag') } |
            ConvertTo-Json | Set-Content -LiteralPath (Join-Path $data 'settings.json')
        $desktop = "rb-soak-$PID-$index"
        $command = "`"$exe`" --job-monitor --data-dir `"$data`""
        $processId = [HiddenDesktop]::Start($desktop, $exe, $command, $data, [int16]$show)
        # Holding the process object keeps its handle, so the PID cannot be reused before the stop.
        $started += [pscustomobject]@{ Label = $label; Pid = $processId; Process = (Get-Process -Id $processId) }
        "$(Get-Date -Format o) started $label pid=$processId desktop=$desktop comfy=$comfy show=$show" | Add-Content $log
    }
    $begin = Get-Date
    $deadline = $begin.AddMinutes($Minutes)
    while ($true) {
        $elapsed = [int]((Get-Date) - $begin).TotalSeconds
        foreach ($run in $started) {
            $process = $run.Process
            $process.Refresh()
            if ($process.HasExited) {
                "$(Get-Date -Format o) $($run.Label) pid=$($run.Pid) exited" | Add-Content $log
                throw "Monitor $($run.Label) exited early."
            }
            '{0},{1},{2:F1},{3:F1},{4},{5},{6:F1}' -f $run.Label, $elapsed,
                ($process.PrivateMemorySize64 / 1MB), ($process.WorkingSet64 / 1MB),
                $process.HandleCount, $process.Threads.Count, $process.TotalProcessorTime.TotalSeconds |
                Add-Content $csv
        }
        if (!$modulesSaved -and $elapsed -ge 60) {
            $modulesSaved = $true
            $started[0].Process.Modules | Select-Object ModuleName, FileName, @{n='Company';e={$_.FileVersionInfo.CompanyName}} |
                Format-Table -AutoSize | Out-String -Width 300 | Set-Content (Join-Path $Out "$Name-modules.txt")
        }
        if ($elapsed -ge $SnapshotAt -and !$vmFirst) {
            $vmFirst = $true
            foreach ($run in $started) { [VmMap]::Snapshot($run.Pid) | Set-Content (Join-Path $Out "$Name-$($run.Label)-vm1.csv") }
        }
        if ((Get-Date) -ge $deadline) {
            foreach ($run in $started) { [VmMap]::Snapshot($run.Pid) | Set-Content (Join-Path $Out "$Name-$($run.Label)-vm2.csv") }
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
    foreach ($run in $started) {
        if (!$run.Process.HasExited) { $run.Process.Kill(); $run.Process.WaitForExit(10000) | Out-Null }
        "$(Get-Date -Format o) stopped $($run.Label) pid=$($run.Pid)" | Add-Content $log
    }
}
