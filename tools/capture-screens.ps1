#requires -Version 7
param(
    [Parameter(Mandatory)][string]$TestBinary,
    [Parameter(Mandatory)][string]$Out,
    [ValidateSet('dark', 'light')][string[]]$Theme = @('dark', 'light'),
    [ValidateSet('models', 'pipelines', 'nodes', 'connect', 'settings', 'quit', 'confirm', 'first-run', 'first-render', 'update', 'update-apply', 'update-complete')]
    [string[]]$Screen = @('models', 'pipelines', 'nodes', 'connect', 'settings', 'quit', 'confirm', 'first-run', 'first-render', 'update', 'update-apply', 'update-complete')
)

$ErrorActionPreference = 'Stop'
Add-Type -Path (Join-Path $PSScriptRoot 'memory-soak/HiddenDesktop.cs')
$binary = (Resolve-Path -LiteralPath $TestBinary).ProviderPath
$output = (New-Item -ItemType Directory -Force $Out).FullName
$previous = $env:RENDER_BRIDGE_SCREEN_CAPTURE
try {
    foreach ($appearance in $Theme) {
        foreach ($view in $Screen) {
            $name = "$appearance-$view"
            $file = Join-Path $output "$name.png"
            if (Test-Path -LiteralPath $file) { throw "Choose an output folder without $name.png." }
            $env:RENDER_BRIDGE_SCREEN_CAPTURE = $file
            $command = '"' + $binary + '" --ignored --exact jobs_screenshots::capture_screen_client_area'
            $desktop = [HiddenDesktop]::Start("rb-screen-$PID-$name", $binary, $command, $output, [int16]4)
            $process = $null
            try {
                $process = [Diagnostics.Process]::GetProcessById($desktop.ProcessId)
                $null = $process.Handle
                if (!$process.WaitForExit(20000)) { throw "Timed out capturing $name." }
                if ($process.ExitCode -ne 0 -or !(Test-Path -LiteralPath $file)) {
                    throw "Capture failed for $name (exit $($process.ExitCode))."
                }
                $file
            } finally {
                if ($null -ne $process) {
                    if (!$process.HasExited) { $process.Kill(); $process.WaitForExit() }
                    $process.Dispose()
                }
                $desktop.Dispose()
            }
        }
    }
} finally {
    $env:RENDER_BRIDGE_SCREEN_CAPTURE = $previous
}
