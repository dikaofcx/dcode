$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $env:LOCALAPPDATA) {
    throw 'LOCALAPPDATA is not set; run this installer from a normal Windows user session.'
}

Push-Location $repoRoot
try {
    & cargo build --locked --release --workspace
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build failed with exit code $LASTEXITCODE"
    }

    $installDir = Join-Path $env:LOCALAPPDATA 'Programs\dcode'
    New-Item -ItemType Directory -Force -Path $installDir | Out-Null
    foreach ($binary in @('dcode.exe', 'dcode-daemon.exe')) {
        $source = Join-Path $repoRoot (Join-Path 'target\release' $binary)
        if (-not (Test-Path -LiteralPath $source -PathType Leaf)) {
            throw "Expected native release binary was not produced: $source"
        }
        Copy-Item -LiteralPath $source -Destination (Join-Path $installDir $binary) -Force
    }

    $currentUserPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    $pathEntries = @()
    if ($currentUserPath) {
        $pathEntries = @($currentUserPath -split ';' | Where-Object { $_.Trim() })
    }
    $normalizedInstallDir = $installDir.TrimEnd('\')
    $alreadyOnPath = $pathEntries | Where-Object {
        $_.Trim().TrimEnd('\') -ieq $normalizedInstallDir
    }
    if (-not $alreadyOnPath) {
        $newUserPath = (@($pathEntries) + $installDir) -join ';'
        [Environment]::SetEnvironmentVariable('Path', $newUserPath, 'User')
        if (-not (($env:Path -split ';') | Where-Object {
            $_.Trim().TrimEnd('\') -ieq $normalizedInstallDir
        })) {
            $env:Path = "$installDir;$env:Path"
        }
        Write-Host "Added $installDir to the current user's PATH. Open a new terminal to use it there."
    }

    Write-Host "Installed dcode.exe and dcode-daemon.exe to $installDir"
}
finally {
    Pop-Location
}
