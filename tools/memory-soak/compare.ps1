#requires -Version 7
# Run comparison monitors and managed MCP servers against an owned idle stub.
param(
    [Parameter(Mandatory)][string]$Out,
    [Parameter(Mandatory)][string]$Python,
    [Parameter(Mandatory)][string]$Dependencies,
    # label=monitor.exe=directory containing the matching Python runtime files
    [Parameter(Mandatory)][string[]]$Builds,
    [ValidateRange(1,1440)][int]$Minutes = 35,
    [ValidateRange(1,120)][int]$IntervalSeconds = 30
)

$ErrorActionPreference = 'Stop'
$outPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
if (Test-Path -LiteralPath $outPath) { throw 'Use a new comparison output directory.' }
$null = New-Item -ItemType Directory -Path $outPath
$pythonPath = (Resolve-Path -LiteralPath $Python).ProviderPath
$depsPath = (Resolve-Path -LiteralPath $Dependencies).ProviderPath
$fixtureScript = Join-Path $PSScriptRoot 'fixture.py'
$logPath = Join-Path $outPath 'fixture.log'
$fixtures = [Collections.Generic.List[object]]::new()
$runs = [Collections.Generic.List[string]]::new()
$servers = @{}

function Start-Fixture([string]$Label, [string[]]$Arguments) {
    $start = [Diagnostics.ProcessStartInfo]::new($pythonPath)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardInput = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    foreach ($argument in (@('-IB', $fixtureScript) + $Arguments)) { $start.ArgumentList.Add($argument) }
    $process = [Diagnostics.Process]::Start($start)
    $fixture = [pscustomobject]@{
        Label = $Label; Launcher = $process; Child = $null
        Stdout = $process.StandardOutput.ReadToEndAsync(); Stderr = $process.StandardError.ReadToEndAsync()
    }
    $fixtures.Add($fixture)
    "Started $Label launcher PID $($process.Id)" | Add-Content -LiteralPath $logPath
    $fixture
}

function Read-FixtureReady($Fixture, [string]$ReadyPath) {
    $deadline = [DateTime]::UtcNow.AddSeconds(25)
    while (!(Test-Path -LiteralPath $ReadyPath)) {
        if ($Fixture.Launcher.HasExited) { throw "$($Fixture.Label) exited before readiness." }
        if ([DateTime]::UtcNow -ge $deadline) { throw "$($Fixture.Label) did not report readiness." }
        Start-Sleep -Milliseconds 100
    }
    Get-Content -LiteralPath $ReadyPath -Raw | ConvertFrom-Json
}

function Wait-ForHealth([int]$Port, [string]$Expected) {
    $deadline = [DateTime]::UtcNow.AddSeconds(30)
    $detail = 'no health response'
    while ([DateTime]::UtcNow -lt $deadline) {
        try {
            $health = Invoke-RestMethod "http://127.0.0.1:$Port/health" -ConnectionTimeoutSeconds 8 -OperationTimeoutSeconds 8
            if ($health.mcp -eq 'ok' -and $health.comfyui -eq $Expected -and
                $health.wizard_session -eq 'memory-soak') { return }
            $detail = "MCP=$($health.mcp), backend=$($health.comfyui), session=$($health.wizard_session)"
        } catch {
            # The process becomes ready after publishing its reserved port.
            $detail = $_.Exception.Message
        }
        Start-Sleep -Milliseconds 250
    }
    throw "Fixture on port $Port did not report the expected health of $Expected ($detail)."
}

try {
    $ready = Join-Path $outPath 'backend.json'
    $backend = Start-Fixture 'backend' @('backend', $ready)
    $ports = Read-FixtureReady $backend $ready
    $backend.Child = Get-Process -Id $ports.pid
    "Started backend stub PID $($ports.pid) on $($ports.reachable)" | Add-Content -LiteralPath $logPath
    $null = Invoke-RestMethod "http://127.0.0.1:$($ports.reachable)/system_stats" -ConnectionTimeoutSeconds 2
    foreach ($build in $Builds) {
        $label, $exe, $source = $build -split '=', 3
        if ($label -cnotmatch '^[a-zA-Z0-9_-]+$') { throw 'Use letters, numbers, underscores or hyphens in each label.' }
        $sourcePath = (Resolve-Path -LiteralPath $source).ProviderPath
        foreach ($state in 'reachable', 'unreachable') {
            $run = "$label-$state"
            if ($servers.ContainsKey($run)) { throw "Duplicate run label: $run" }
            $backendPort = [int]$ports.$state
            $ready = Join-Path $outPath "$run.json"
            $data = Join-Path $outPath "mcp-$run"
            $fixture = Start-Fixture $run @('server', $sourcePath, $depsPath, $data, "$backendPort", $ready)
            $server = Read-FixtureReady $fixture $ready
            $fixture.Child = Get-Process -Id $server.pid
            "Started $run MCP PID $($server.pid) on $($server.port)" | Add-Content -LiteralPath $logPath
            $expected = if ($state -eq 'reachable') { 'ok' } else { 'stopped' }
            Wait-ForHealth $server.port $expected
            $servers[$run] = @{ Port = $server.port; Process = $fixture.Child; Launcher = $fixture.Launcher }
            $runs.Add("$run=$exe=http://127.0.0.1:$backendPort=7")
        }
    }
    & "$PSScriptRoot/soak.ps1" -Out $outPath -Minutes $Minutes -IntervalSeconds $IntervalSeconds -Runs $runs -Servers $servers
    $summary = foreach ($group in (Import-Csv -LiteralPath (Join-Path $outPath 'soak.csv') | Group-Object label)) {
        $start = $group.Group | Where-Object { [int]$_.elapsed_s -ge [Math]::Min(300, $Minutes * 30) } | Select-Object -First 1
        $end = $group.Group[-1]
        $duration = [int]$end.elapsed_s - [int]$start.elapsed_s
        $growth = if ($duration -gt 0) { [Math]::Round(([double]$end.private_mb - [double]$start.private_mb) * 3600 / $duration, 1) }
        [pscustomobject]@{
            Process = $group.Name; StartSeconds = $start.elapsed_s; EndSeconds = $end.elapsed_s
            StartPrivateMiB = $start.private_mb; StartWorkingSetMiB = $start.working_set_mb
            EndPrivateMiB = $end.private_mb; EndWorkingSetMiB = $end.working_set_mb
            PrivateGrowthMiBPerHour = $growth
        }
    }
    $summary | Export-Csv -LiteralPath (Join-Path $outPath 'summary.csv')
} finally {
    foreach ($fixture in $fixtures) {
        if (!$fixture.Launcher.HasExited) { $fixture.Launcher.StandardInput.Close() }
    }
    foreach ($fixture in $fixtures) {
        if ($fixture.Child -and !$fixture.Child.HasExited -and !$fixture.Child.WaitForExit(5000)) {
            $fixture.Child.Kill()
            $fixture.Child.WaitForExit()
        }
        if (!$fixture.Launcher.HasExited) {
            $fixture.Launcher.Kill()
            $fixture.Launcher.WaitForExit()
        }
        if ($fixture.Child) { "Stopped or confirmed exited $($fixture.Label) child PID $($fixture.Child.Id)" | Add-Content -LiteralPath $logPath }
        "Stopped or confirmed exited $($fixture.Label) launcher PID $($fixture.Launcher.Id)" | Add-Content -LiteralPath $logPath
        $fixture.Stdout.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $outPath "$($fixture.Label)-stdout.log")
        $fixture.Stderr.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $outPath "$($fixture.Label)-stderr.log")
    }
}
