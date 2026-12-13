#requires -Version 7
param(
    [Parameter(Mandatory)][string]$TestBinary,
    [Parameter(Mandatory)][string]$Out,
    [ValidateSet('dark', 'light')][string[]]$Theme = @('dark', 'light'),
    [ValidateSet(100, 125, 150, 200)][int[]]$Scale = @(100, 125, 150, 200),
    [string[]]$Screen,
    [ValidateSet('minimum', 'narrow', 'short', 'default', '4k', 'ultrawide')][string[]]$Size,
    [switch]$FullSize,
    [switch]$Resume
)

$ErrorActionPreference = 'Stop'
Add-Type -Path (Join-Path $PSScriptRoot 'memory-soak/HiddenDesktop.cs')
$binary = (Resolve-Path -LiteralPath $TestBinary).ProviderPath
$output = (New-Item -ItemType Directory -Force $Out).FullName
$settings = @{
    RB_RESPONSIVE_OUTPUT = $null
    RB_RESPONSIVE_THEME = $null
    RB_RESPONSIVE_SCALE = $null
    RB_RESPONSIVE_SCREENS = $Screen -join ','
    RB_RESPONSIVE_SIZES = $Size -join ','
    RB_RESPONSIVE_FULL_SIZE = if ($FullSize) { '1' } else { $null }
    RB_RESPONSIVE_RESUME = if ($Resume) { '1' } else { $null }
}
$prior = @{}
foreach ($key in $settings.Keys) {
    $prior[$key] = [Environment]::GetEnvironmentVariable($key)
    [Environment]::SetEnvironmentVariable($key, $settings[$key])
}
try {
    foreach ($appearance in $Theme) {
        foreach ($dpi in $Scale) {
            $name = "$appearance-$dpi"
            $destination = Join-Path $output $name
            $null = New-Item -ItemType Directory $destination -Force:$Resume
            $env:RB_RESPONSIVE_OUTPUT = $destination
            $env:RB_RESPONSIVE_THEME = $appearance
            $env:RB_RESPONSIVE_SCALE = $dpi
            $command = '"' + $binary + '" --ignored --exact jobs_screenshots::responsive_review::capture_responsive_matrix'
            $desktop = [HiddenDesktop]::Start("rb-responsive-$PID-$name", $binary, $command, $output, [int16]4)
            $process = $null
            try {
                $process = [Diagnostics.Process]::GetProcessById($desktop.ProcessId)
                $null = $process.Handle
                if (!$process.WaitForExit(360000)) { throw "Timed out capturing $name." }
                if ($process.ExitCode -ne 0) { throw "$name capture exited with $($process.ExitCode)." }
                $rows = Import-Csv -LiteralPath (Join-Path $destination 'sizes.csv')
                Write-Output "$name captured $($rows.Count) client frames."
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
    foreach ($key in $prior.Keys) { [Environment]::SetEnvironmentVariable($key, $prior[$key]) }
}
