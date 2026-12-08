#requires -Version 5.1
[CmdletBinding()]
param(
    [string]$TargetDirectory = (Join-Path $PSScriptRoot 'target'),
    [switch]$Offline,
    [ValidatePattern('^[0-9a-f]{40}$')][string]$DocsCommit
)

$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') {
    throw 'Build the Windows installer on a Windows host with the x64 MSVC toolchain.'
}

$repository = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).ProviderPath
$TargetDirectory = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($TargetDirectory)
$cargoDirectory = $env:CARGO_HOME
if (!$cargoDirectory) {
    $cargoDirectory = Join-Path $env:USERPROFILE '.cargo'
}
$cargoDirectory = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($cargoDirectory)

$rustFlags = @('-C', 'target-feature=+crt-static')
# Generated bindings can contain source paths under the Cargo target directory.
$paths = [ordered]@{
    '/render-bridge' = $repository
    '/cargo' = $cargoDirectory
    '/target' = $TargetDirectory
}
foreach ($mapping in $paths.GetEnumerator()) {
    foreach ($prefix in @($mapping.Value, $mapping.Value.Replace('\', '/')) | Select-Object -Unique) {
        $rustFlags += @('--remap-path-prefix', "$prefix=$($mapping.Key)")
    }
}

$target = 'x86_64-pc-windows-msvc'
$manifest = Join-Path $PSScriptRoot 'Cargo.toml'
$manifestVersion = Select-String -LiteralPath $manifest -Pattern '^version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"\s*$' |
    Select-Object -First 1
if (!$manifestVersion) {
    throw 'Cargo.toml must contain a three-part release version.'
}
$releaseVersion = $manifestVersion.Matches[0].Groups[1].Value
$buildArguments = @('build', '--release', '--locked', '--target', $target,
    '--manifest-path', $manifest, '--target-dir', $TargetDirectory)
if ($Offline) {
    $buildArguments += '--offline'
}

$appTargetDirectory = Join-Path $TargetDirectory 'app'
$appArguments = @('build', '--release', '--locked', '--target', $target,
    '--manifest-path', $manifest, '--target-dir', $appTargetDirectory)
if ($Offline) {
    $appArguments += '--offline'
}

function Assert-ProductMetadata([System.IO.FileInfo]$File, [string]$Description, [string]$OriginalName) {
    $metadata = $File.VersionInfo
    if ($metadata.ProductName -cne 'Render Bridge' -or
        $metadata.CompanyName -cne 'BlackRune LLC' -or
        $metadata.FileDescription -cne $Description -or
        $metadata.OriginalFilename -cne $OriginalName -or
        $metadata.FileVersion -cne $releaseVersion -or
        $metadata.ProductVersion -cne $releaseVersion -or
        ($metadata.FileMajorPart, $metadata.FileMinorPart, $metadata.FileBuildPart, $metadata.FilePrivatePart -join '.') -ne "$releaseVersion.0" -or
        ($metadata.ProductMajorPart, $metadata.ProductMinorPart, $metadata.ProductBuildPart, $metadata.ProductPrivatePart -join '.') -ne "$releaseVersion.0") {
        throw "$OriginalName has missing or stale product metadata. Update the version in installer/assets/render-bridge.rc and render-bridge-app.rc and regenerate both .res files for $releaseVersion."
    }
}

$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
$previousDocsRef = $env:RENDER_BRIDGE_DOCS_REF
$previousRole = $env:RENDER_BRIDGE_ROLE
$previousApp = $env:RENDER_BRIDGE_APP_EXE
try {
    if ($DocsCommit) {
        $env:RENDER_BRIDGE_DOCS_REF = $DocsCommit
    }
    $env:CARGO_ENCODED_RUSTFLAGS = $rustFlags -join [char]31

    # The installed app is its own program, listed by Windows as "Render Bridge".
    $env:RENDER_BRIDGE_ROLE = 'app'
    $env:RENDER_BRIDGE_APP_EXE = $null
    & cargo.exe @appArguments
    if ($LASTEXITCODE -ne 0) {
        throw "Render Bridge app build failed with exit code $LASTEXITCODE."
    }
    $app = Get-Item -LiteralPath (Join-Path $appTargetDirectory "$target/release/render-bridge-setup.exe")
    Assert-ProductMetadata $app 'Render Bridge' 'RenderBridgeMonitor.exe'

    # Setup embeds that app and installs it. It never installs a copy of itself.
    $env:RENDER_BRIDGE_ROLE = 'setup'
    $env:RENDER_BRIDGE_APP_EXE = $app.FullName
    & cargo.exe @buildArguments
    if ($LASTEXITCODE -ne 0) {
        throw "Windows installer build failed with exit code $LASTEXITCODE."
    }
}
finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
    $env:RENDER_BRIDGE_DOCS_REF = $previousDocsRef
    $env:RENDER_BRIDGE_ROLE = $previousRole
    $env:RENDER_BRIDGE_APP_EXE = $previousApp
}

$installer = Get-Item -LiteralPath (Join-Path $TargetDirectory "$target/release/render-bridge-setup.exe")
Assert-ProductMetadata $installer 'Render Bridge Setup' 'RenderBridgeSetup.exe'
$installer
