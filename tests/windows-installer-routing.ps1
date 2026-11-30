$ErrorActionPreference = 'Stop'
$installer = Join-Path $PSScriptRoot '..\docs\install.ps1'
$source = Get-Content $installer -Raw
if ($source -notmatch '\[PlatformID\]::Win32NT' -or $source -notmatch '\$triple\s*=\s*"\$arch-pc-windows-msvc"') {
    throw 'Windows installer must reject non-Windows hosts and target only Windows MSVC archives.'
}

# Run a transformed copy with network, user PATH changes and the final executable
# invocation stubbed. The tested architecture and asset-selection code is unchanged.
$source = [regex]::Replace(
    $source,
    '(?s)if \(\[Environment\]::OSVersion\.Platform -ne \[PlatformID\]::Win32NT\) \{\s*throw .*?\r?\n\}',
    ''
)
$source = $source.Replace(
    '    [Environment]::SetEnvironmentVariable("Path", "$userPath;$Dest", "User")',
    '    # Test stub: do not modify the runner user PATH.'
)
$source = $source.Replace(
    '& (Join-Path $Dest "dcode.exe") --version',
    'Write-Host "mock Dcode version"'
)
if ($source -match '\[Environment\]::OSVersion\.Platform -ne') {
    throw 'Could not isolate the Windows host guard for the route simulation.'
}

function global:Invoke-RestMethod {
    param([string]$Uri, [hashtable]$Headers)
    [pscustomobject]@{ tag_name = 'v0.3.4' }
}
function global:Invoke-WebRequest {
    param([string]$Uri, [string]$OutFile, [hashtable]$Headers)
    $global:SeenInstallerUrls += $Uri
    if ($Uri.EndsWith('.sha256')) {
        $archivePath = $OutFile.Substring(0, $OutFile.Length - '.sha256'.Length)
        $hash = (Get-FileHash -Path $archivePath -Algorithm SHA256).Hash
        Set-Content -Path $OutFile -Value "$hash  $(Split-Path -Leaf $archivePath)" -NoNewline
    } else {
        Set-Content -Path $OutFile -Value 'mock archive bytes' -NoNewline
    }
}
function global:tar {
    $index = [array]::IndexOf($args, '-C')
    if ($index -lt 0 -or $index + 1 -ge $args.Count) { throw 'tar mock did not receive -C destination' }
    $out = $args[$index + 1]
    New-Item -ItemType Directory -Force -Path $out | Out-Null
    Set-Content -Path (Join-Path $out 'dcode.exe') -Value 'mock executable'
    Set-Content -Path (Join-Path $out 'dcode-daemon.exe') -Value 'mock executable'
    $global:LASTEXITCODE = 0
}

$oldArchitecture = $env:PROCESSOR_ARCHITECTURE
$oldWowArchitecture = $env:PROCESSOR_ARCHITEW6432
$oldPath = $env:Path
$oldDest = $env:DCODE_DIR
$tempRoot = Join-Path ([IO.Path]::GetTempPath()) ("dcode-installer-route-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tempRoot | Out-Null
$scriptPath = Join-Path $tempRoot 'install.ps1'
Set-Content -Path $scriptPath -Value $source -NoNewline

try {
    foreach ($route in @(
        @{ Reported = 'AMD64'; Wow = ''; Target = 'x86_64-pc-windows-msvc' },
        @{ Reported = 'AMD64'; Wow = 'ARM64'; Target = 'aarch64-pc-windows-msvc' }
    )) {
        $env:PROCESSOR_ARCHITECTURE = $route.Reported
        $env:PROCESSOR_ARCHITEW6432 = $route.Wow
        $env:DCODE_VERSION = 'v0.3.4'
        $env:DCODE_DIR = Join-Path $tempRoot ("dest-" + $route.Target)
        $global:SeenInstallerUrls = @()
        & $scriptPath
        $expected = "dcode-0.3.4-$($route.Target).tar.gz"
        if (-not ($global:SeenInstallerUrls | Where-Object { $_.EndsWith($expected) })) {
            throw "Installer did not select expected Windows MSVC asset $expected. URLs: $($global:SeenInstallerUrls -join ', ')"
        }
        if ($global:SeenInstallerUrls | Where-Object { $_ -match 'unknown-linux|apple-darwin|android' }) {
            throw 'Windows installer attempted a non-Windows release asset.'
        }
        if (-not (Test-Path (Join-Path $env:DCODE_DIR 'dcode.exe'))) {
            throw "Installer did not copy the mock executable for $($route.Target)."
        }
    }
    Write-Output 'Windows installer routing passed: x86_64 and WOW64 ARM64 select only MSVC assets.'
}
finally {
    $env:PROCESSOR_ARCHITECTURE = $oldArchitecture
    $env:PROCESSOR_ARCHITEW6432 = $oldWowArchitecture
    $env:Path = $oldPath
    $env:DCODE_DIR = $oldDest
    Remove-Item -Recurse -Force $tempRoot -ErrorAction SilentlyContinue
    Remove-Item Env:DCODE_VERSION -ErrorAction SilentlyContinue
}
