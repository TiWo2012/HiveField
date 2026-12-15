<#
.SYNOPSIS
    hiveField Terminal installer for Windows.

.DESCRIPTION
    Downloads a hiveField Terminal release from GitHub and installs it to
    %LOCALAPPDATA%\hivefield\bin (unless HF_INSTALL_DIR overrides), then adds
    that directory to the user PATH so `hivefield` runs from any shell.

    Usage (piped straight into PowerShell, no git clone needed):

        irm https://raw.githubusercontent.com/TiWo2012/HiveField/master/install.ps1 | iex

    The install location, asset naming, and env overrides mirror the repo's
    install.sh and the app's built-in updater (crates/hivefield-app/src/updater.rs) —
    the three MUST agree.

    After installing, a Start Menu shortcut (hiveField.lnk) is created under
    %APPDATA%\Microsoft\Windows\Start Menu\Programs pointing at the
    installed executable, so the app shows up in the Start Menu. The
    shortcut is (re)written on every install/update so it always points at
    the current install location (mirror of updater.rs
    register_start_menu_shortcut). A second "hiveField Demo" shortcut seeds a
    throwaway demo project and runs `hivefield --demo`, which opens it with a
    host compatibility report.

    Environment overrides:
        HF_VERSION        release tag to install, e.g. "v0.2.0" (default: latest)
        HF_INSTALL_DIR    directory to install into
                          (default: %LOCALAPPDATA%\hivefield\bin, created if missing)
        HF_NO_PATH        set to "1" to skip adding the install dir to the user PATH
        HF_NO_SHORTCUT    set to "1" to skip creating the Start Menu shortcut
        HF_DEMO_DIR       demo project directory
                          (default: %APPDATA%\dev.hivefield.terminal\demo)
        HF_NO_DEMO        set to "1" to skip the demo project and launcher
        HF_REPO           GitHub repo to fetch from (default: TiWo2012/HiveField)
        HF_API_BASE       GitHub API base URL override (testing only)
        HF_DOWNLOAD_BASE  download base URL override (testing only)

    Prints where the binary was installed. Exits non-zero on any failure.
#>

$ErrorActionPreference = 'Stop'
# Skip progress-bar rendering (dramatically speeds up downloads on PS 5.1).
$ProgressPreference = 'SilentlyContinue'
# Ensure TLS 1.2 on older Windows PowerShell builds.
try { [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12 } catch {}

$repo = if ($env:HF_REPO) { $env:HF_REPO } else { 'TiWo2012/HiveField' }
$apiBase = if ($env:HF_API_BASE) { $env:HF_API_BASE } else { "https://api.github.com/repos/$repo" }
$downloadBase = if ($env:HF_DOWNLOAD_BASE) { $env:HF_DOWNLOAD_BASE } else { "https://github.com/$repo/releases/download" }
$binName = 'hivefield.exe'
$headers = @{ 'User-Agent' = 'hivefield-installer/1.0' }

function Write-Step { param([string]$Message) Write-Host "==> $Message" }

# Create/refresh the Start Menu shortcut pointing at the installed executable
# so hiveField shows up in the Start Menu (best-effort: a failure warns but
# does not fail the install). Mirrors updater.rs `register_start_menu_shortcut`
# — same location, same mechanism (WScript.Shell COM).
function New-StartMenuShortcut {
    param([string]$ExePath)
    if ($env:HF_NO_SHORTCUT -eq '1') {
        Write-Host 'Start Menu shortcut skipped (HF_NO_SHORTCUT=1).'
        return
    }
    if (-not $env:APPDATA) {
        Write-Host 'warning: APPDATA is not set; skipping Start Menu shortcut'
        return
    }
    $programs = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
    $lnk = Join-Path $programs 'hiveField.lnk'
    try {
        New-Item -ItemType Directory -Force -Path $programs | Out-Null
        $ws = New-Object -ComObject WScript.Shell
        $sc = $ws.CreateShortcut($lnk)
        $sc.TargetPath = $ExePath
        $sc.WorkingDirectory = Split-Path -Parent $ExePath
        $sc.Description = 'hiveField Terminal'
        $sc.Save()
        Write-Host "Created Start Menu shortcut: $lnk"
    } catch {
        Write-Host "warning: could not create Start Menu shortcut: $($_.Exception.Message)"
    }
}

# Create/refresh the "hiveField Demo" Start Menu shortcut and seed its sample
# project directory. The shortcut runs `hivefield --demo`, which opens the
# throwaway project plus a host compatibility report. Best-effort, like the
# normal shortcut.
function New-DemoShortcut {
    param([string]$ExePath)
    if ($env:HF_NO_DEMO -eq '1') {
        Write-Host 'Demo launcher skipped (HF_NO_DEMO=1).'
        return
    }
    $demoDir = if ($env:HF_DEMO_DIR) { $env:HF_DEMO_DIR } elseif ($env:APPDATA) { Join-Path $env:APPDATA 'dev.hivefield.terminal\demo' } else { $null }
    if (-not $demoDir) {
        Write-Host 'warning: APPDATA is not set; skipping the demo launcher'
        return
    }
    try {
        New-Item -ItemType Directory -Force -Path $demoDir | Out-Null
        $readme = Join-Path $demoDir 'README.md'
        if (-not (Test-Path $readme)) {
            @'
# hiveField demo project

This throwaway project is created by the hiveField installer. Launch
"hiveField Demo" (or run `hivefield --demo`) to open it with a compatibility
report. Edit or delete it at any time; the next demo launch recreates it.
'@ | Set-Content -Path $readme -Encoding UTF8
        }
        if ($env:HF_NO_SHORTCUT -eq '1') { Write-Host 'Demo project ready (shortcut skipped).'; return }
        if (-not $env:APPDATA) { return }
        $programs = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
        $lnk = Join-Path $programs 'hiveField Demo.lnk'
        New-Item -ItemType Directory -Force -Path $programs | Out-Null
        $ws = New-Object -ComObject WScript.Shell
        $sc = $ws.CreateShortcut($lnk)
        $sc.TargetPath = $ExePath
        $sc.Arguments = '--demo'
        $sc.WorkingDirectory = Split-Path -Parent $ExePath
        $sc.Description = 'hiveField Terminal demo'
        $sc.Save()
        Write-Host "Created demo Start Menu shortcut: $lnk"
        Write-Host "Demo project ready at $demoDir"
    } catch {
        Write-Host "warning: could not create the demo launcher: $($_.Exception.Message)"
    }
}

# Resolve the install directory. Must mirror updater.rs `install_dir()` and
# install.sh's `install_dir()`.
function Resolve-InstallDir {
    if ($env:HF_INSTALL_DIR) { return $env:HF_INSTALL_DIR }
    if ($env:LOCALAPPDATA) { return (Join-Path $env:LOCALAPPDATA 'hivefield\bin') }
    throw 'HF_INSTALL_DIR is not set and LOCALAPPDATA is unavailable; set HF_INSTALL_DIR to choose an install location'
}

# Map the processor architecture to the keys used in release asset names
# (PROCESSOR_ARCHITEW6432 covers 32-bit PowerShell on a 64-bit OS).
function Resolve-Arch {
    $proc = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
    switch ($proc) {
        'AMD64' { return 'x86_64' }
        'ARM64' { return 'aarch64' }
        default { throw "unsupported architecture: $proc" }
    }
}

# Look up an asset's SHA-256 in the release's checksums.txt (sha256sum format,
# `<hex>  <name>` per line, generated by .github/workflows/release.yml).
# Returns the lowercase digest, or $null when the asset has no entry. Must
# mirror install.sh's verify_checksum / updater.rs's parse_checksums.
function Get-ExpectedChecksum {
    param([string]$ChecksumsFile, [string]$AssetName)
    foreach ($line in Get-Content -Path $ChecksumsFile) {
        $trimmed = $line.Trim()
        if (-not $trimmed) { continue }
        $parts = $trimmed -split '\s+', 2
        if ($parts.Count -lt 2) { continue }
        $file = $parts[1].TrimStart('*')
        if ($file -eq $AssetName) { return $parts[0].ToLowerInvariant() }
    }
    return $null
}

# Resolve the release tag: HF_VERSION override, else the latest release.
function Resolve-Version {
    if ($env:HF_VERSION) {
        $v = $env:HF_VERSION.TrimStart('v')
        Write-Step "Installing hiveField v$v"
        return $v
    }
    Write-Step 'Checking GitHub for the latest hiveField release...'
    $latest = Invoke-RestMethod -Uri "$apiBase/releases/latest" -Headers $headers
    $v = $latest.tag_name.TrimStart('v')
    Write-Step "Latest release: v$v"
    return $v
}

$arch = Resolve-Arch
$installDir = Resolve-InstallDir
$version = Resolve-Version

# Canonical Windows asset name from the repo-root install-assets.json contract
# (asserted by scripts/install-assets.test.ts).
$asset = "hivefield-windows-$arch.exe"
$url = "$downloadBase/v$version/$asset"
Write-Step "Downloading $asset..."
$tmpDir = Join-Path $env:TEMP "hivefield-install-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null
$tmpExe = Join-Path $tmpDir $asset
try {
    Invoke-WebRequest -Uri $url -OutFile $tmpExe -Headers $headers -UseBasicParsing
} catch {
    Remove-Item -Recurse -Force $tmpDir -ErrorAction SilentlyContinue
    throw "failed to download $url : $($_.Exception.Message)"
}

# Verify the download against the release's published SHA-256 before it is
# installed. A missing checksums.txt, a missing entry, or a digest mismatch is
# fatal (see docs/INFRA_PLAN.md §5); an unverified binary is never installed.
Write-Step "Verifying SHA-256 checksum for $asset..."
$checksumsFile = Join-Path $tmpDir 'checksums.txt'
$checksumsUrl = "$downloadBase/v$version/checksums.txt"
try {
    Invoke-WebRequest -Uri $checksumsUrl -OutFile $checksumsFile -Headers $headers -UseBasicParsing
} catch {
    Remove-Item -Recurse -Force $tmpDir -ErrorAction SilentlyContinue
    throw "release v$version does not publish checksums.txt; refusing to install an unverified binary ($($_.Exception.Message))"
}
$expected = Get-ExpectedChecksum -ChecksumsFile $checksumsFile -AssetName $asset
if (-not $expected) {
    Remove-Item -Recurse -Force $tmpDir -ErrorAction SilentlyContinue
    throw "checksums.txt for release v$version has no entry for $asset; refusing to install"
}
$actual = (Get-FileHash -Path $tmpExe -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actual -ne $expected) {
    Remove-Item -Recurse -Force $tmpDir -ErrorAction SilentlyContinue
    throw "SHA-256 mismatch for $asset (expected $expected, got $actual); refusing to install"
}
Write-Step 'Checksum verified.'

New-Item -ItemType Directory -Force -Path $installDir | Out-Null
$dest = Join-Path $installDir $binName
Copy-Item -Path $tmpExe -Destination $dest -Force
Remove-Item -Recurse -Force $tmpDir -ErrorAction SilentlyContinue

Write-Host ''
Write-Host "Installed hiveField v$version to $dest"

# Create/refresh the Start Menu shortcut so the app shows up in the Start
# Menu (best-effort, see New-StartMenuShortcut).
New-StartMenuShortcut -ExePath $dest
New-DemoShortcut -ExePath $dest

if ($env:HF_NO_PATH -eq '1') {
    Write-Host 'PATH update skipped (HF_NO_PATH=1). Add the install dir to PATH yourself.'
    return
}

# Add the install dir to the *user* PATH (registry) when missing, so it
# survives across sessions. Current terminals keep their old PATH — a fresh
# one is needed before `hivefield` resolves.
$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if ($userPath -and ($userPath.Split(';') -contains $installDir)) {
    Write-Host "$installDir is already on your user PATH."
} else {
    $newPath = if ($userPath) { "$userPath;$installDir" } else { $installDir }
    [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
    Write-Host "Added $installDir to your user PATH."
    Write-Host 'Open a new terminal for the change to take effect, then run: hivefield'
}
