#requires -Version 7
param(
    [Parameter(Mandatory)][string]$TestBinary,
    [Parameter(Mandatory)][string]$Screenshot
)

$ErrorActionPreference = 'Stop'
Add-Type -Path (Join-Path $PSScriptRoot 'memory-soak/HiddenDesktop.cs')
$binary = (Resolve-Path -LiteralPath $TestBinary).ProviderPath
$image = [IO.Path]::GetFullPath($Screenshot)
if (Test-Path -LiteralPath $image) { throw 'Choose a new path for the screenshot.' }
$previous = $env:RB_UNINSTALL_CAPTURE
$env:RB_UNINSTALL_CAPTURE = $image
try {
    $checks = @(
        'uninstall::fixtures::remove_while_app_and_engine_are_running',
        'uninstall_ui::tests::temporary_uninstaller_removes_itself',
        'uninstall_ui::tests::capture_confirmation'
    )
    for ($i = 0; $i -lt $checks.Count; $i++) {
        $check = $checks[$i]
        $command = '"' + $binary + '" --ignored --exact ' + $check
        $desktop = [HiddenDesktop]::Start("rb-uninstall-$PID-$i", $binary, $command, (Split-Path $image), [int16]4)
        $process = $null
        try {
            $process = [Diagnostics.Process]::GetProcessById($desktop.ProcessId)
            $null = $process.Handle
            if (!$process.WaitForExit(30000)) { throw "Timed out running $check." }
            if ($process.ExitCode -ne 0) { throw "$check exited with $($process.ExitCode)." }
            Write-Output "Passed $check"
        } finally {
            if ($null -ne $process) {
                if (!$process.HasExited) { $process.Kill($true); $process.WaitForExit() }
                $process.Dispose()
            }
            $desktop.Dispose()
        }
    }
    if (!(Test-Path -LiteralPath $image)) { throw 'The confirmation screenshot was not written.' }
} finally {
    $env:RB_UNINSTALL_CAPTURE = $previous
}
