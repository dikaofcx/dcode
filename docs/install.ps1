# dcode installer — Windows 10/11 (x86_64, arm64).
#
#   irm https://dikaofcx.github.io/dcode/install.ps1 | iex
#
# Env:
#   $env:DCODE_VERSION = "v0.2.19"   pin a release
#   $env:DCODE_DIR     = "C:\tools"  install destination
$ErrorActionPreference = "Stop"

if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
    throw "This installer only installs Windows MSVC binaries; use install.sh on Linux/macOS or the Termux source installer on Android."
}

$Repo = if ($env:DCODE_REPO) { $env:DCODE_REPO } else { "dikaofcx/dcode" }
$Dest = if ($env:DCODE_DIR) { $env:DCODE_DIR } else { Join-Path $env:LOCALAPPDATA "dcode\bin" }

$reportedArch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
$arch = switch ($reportedArch) {
    "AMD64" { "x86_64" }
    "ARM64" { "aarch64" }
    default { throw "unsupported architecture: $env:PROCESSOR_ARCHITECTURE" }
}
$triple = "$arch-pc-windows-msvc"

$relUrl = if ($env:DCODE_VERSION) {
    "https://api.github.com/repos/$Repo/releases/tags/$($env:DCODE_VERSION)"
} else {
    "https://api.github.com/repos/$Repo/releases/latest"
}

Write-Host "dcode: resolving release for $triple"
$release = Invoke-RestMethod -Uri $relUrl -Headers @{ "User-Agent" = "dcode-installer" }
$tag = $release.tag_name
if (-not $tag) { throw "no release found (set `$env:DCODE_VERSION if none is published yet)" }
$version = $tag.TrimStart("v")

$asset = "dcode-$version-$triple.tar.gz"
$base = "https://github.com/$Repo/releases/download/$tag"
$tmp = Join-Path $env:TEMP ("dcode-install-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmp | Out-Null

try {
    Write-Host "dcode: downloading $asset"
    $archive = Join-Path $tmp $asset
    $sumFile = "$archive.sha256"
    Invoke-WebRequest -Uri "$base/$asset" -OutFile $archive -Headers @{ "User-Agent" = "dcode-installer" }
    Invoke-WebRequest -Uri "$base/$asset.sha256" -OutFile $sumFile -Headers @{ "User-Agent" = "dcode-installer" }

    $expected = ((Get-Content $sumFile -Raw) -split '\s+')[0].ToLower()
    $actual = (Get-FileHash -Path $archive -Algorithm SHA256).Hash.ToLower()
    if ($expected -ne $actual) { throw "checksum mismatch — refusing to install" }

    $out = Join-Path $tmp "out"
    New-Item -ItemType Directory -Force -Path $out | Out-Null
    tar -xzf $archive -C $out
    if ($LASTEXITCODE -ne 0) { throw "failed to extract $asset (tar.exe missing? Windows 10 1803+ required)" }

    $exe = Get-ChildItem -Path $out -Recurse -Filter "dcode.exe" | Select-Object -First 1
    if (-not $exe) { throw "dcode.exe not found in archive" }

    New-Item -ItemType Directory -Force -Path $Dest | Out-Null
    Copy-Item $exe.FullName (Join-Path $Dest "dcode.exe") -Force
    $daemon = Get-ChildItem -Path $out -Recurse -Filter "dcode-daemon.exe" | Select-Object -First 1
    if ($daemon) { Copy-Item $daemon.FullName (Join-Path $Dest "dcode-daemon.exe") -Force }

    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if ($userPath -notlike "*$Dest*") {
        [Environment]::SetEnvironmentVariable("Path", "$userPath;$Dest", "User")
        Write-Host "dcode: added $Dest to your user PATH (restart the terminal)"
    }
    $env:Path = "$Dest;$env:Path"

    Write-Host "dcode: installed $tag to $Dest"
    & (Join-Path $Dest "dcode.exe") --version
    Write-Host "next: cd into a project and run  dcode"
}
finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
