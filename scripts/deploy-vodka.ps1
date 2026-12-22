param(
    [string]$ModsDir
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $repoRoot
try {
    Write-Host "Building gtbikevi-plugin and gtbikevi-bridge (release)..."
    cargo build --release -p gtbikevi-plugin -p gtbikevi-bridge
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    $dll = Join-Path $repoRoot "target\release\gtbikevi_plugin.dll"
    $asi = Join-Path $repoRoot "target\release\GTBikeVI.asi"
    Copy-Item -LiteralPath $dll -Destination $asi -Force

    if (-not $ModsDir) {
        $candidates = @()
        if ($env:LARP_MODS_DIR) { $candidates += $env:LARP_MODS_DIR }
        $candidates += (Join-Path $env:LOCALAPPDATA "AmericasLauncher\sources\vodka\target\release\mods")
        $candidates += (Join-Path $env:LOCALAPPDATA "VODKA\mods")
        $candidates += (Join-Path $env:LOCALAPPDATA "larp\mods")
        foreach ($c in $candidates) {
            if ($c -and (Test-Path (Join-Path $c "ViceHook.dll"))) {
                $ModsDir = $c
                break
            }
        }
        if (-not $ModsDir) {
            $ModsDir = $candidates[0]
        }
    }

    New-Item -ItemType Directory -Force -Path $ModsDir | Out-Null
    Copy-Item -LiteralPath $asi -Destination (Join-Path $ModsDir "GTBikeVI.asi") -Force
    Write-Host "Installed GTBikeVI.asi -> $ModsDir\GTBikeVI.asi"

    if (-not (Test-Path (Join-Path $ModsDir "ViceHook.dll"))) {
        Write-Warning "ViceHook.dll was not found in '$ModsDir'. Install ViceHook from https://github.com/0x000NULL/vicehook/releases and make sure LARP_NO_MODS=0 in AmericasLauncher."
    }

    Write-Host "Bridge binary: $(Join-Path $repoRoot 'target\release\gtbikevi-bridge.exe')"
    Write-Host "Web UI URL:    http://127.0.0.1:47612"
} finally {
    Pop-Location
}
