param(
    [Parameter(Mandatory)]
    [string] $InstallerPath
)

$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') {
    throw 'This test installs and uninstalls Weijin on a disposable GitHub Actions runner.'
}

$installDir = Join-Path $env:RUNNER_TEMP 'weijin-windows-smoke'
$exe = Join-Path $installDir 'bili-recall.exe'
$appData = Join-Path $env:APPDATA 'com.bennjay.bili-recall'
$database = Join-Path $appData 'bili-recall.db'
$marker = Join-Path $appData 'reinstall-smoke.txt'

function Invoke-Installer([string] $Path, [string] $Arguments) {
    $process = Start-Process -FilePath $Path -ArgumentList $Arguments -PassThru
    try {
        if (-not $process.WaitForExit(120000)) {
            throw "Installer timed out: $Path"
        }
        if ($process.ExitCode -ne 0) {
            throw "Installer exited with code $($process.ExitCode): $Path"
        }
    } finally {
        if (-not $process.HasExited) { Stop-Process -Id $process.Id -Force }
        $process.Dispose()
    }
}

function Assert-AppStarts {
    $process = Start-Process -FilePath $exe -PassThru
    try {
        $deadline = [DateTime]::UtcNow.AddSeconds(45)
        do {
            $process.Refresh()
            if ($process.HasExited) { throw "Weijin exited with code $($process.ExitCode)" }
            if ($process.MainWindowHandle -ne [IntPtr]::Zero -and (Test-Path -LiteralPath $database -PathType Leaf)) {
                return
            }
            Start-Sleep -Milliseconds 350
        } while ([DateTime]::UtcNow -lt $deadline)
        throw 'The Weijin window or SQLite database did not appear.'
    } finally {
        if (-not $process.HasExited) {
            if (-not $process.CloseMainWindow() -or -not $process.WaitForExit(10000)) {
                Stop-Process -Id $process.Id -Force
            }
        }
        $process.Dispose()
    }
}

function Assert-Database {
    @'
import sqlite3
import sys
from pathlib import Path

with sqlite3.connect(Path(sys.argv[1]).as_uri() + "?mode=ro", uri=True) as db:
    assert db.execute("PRAGMA quick_check").fetchone() == ("ok",)
    assert not db.execute("PRAGMA foreign_key_check").fetchall()
    assert db.execute("SELECT version FROM _sqlx_migrations WHERE version = 10 AND success = 1").fetchone()
'@ | python - $database
    if ($LASTEXITCODE -ne 0) { throw 'SQLite initialization or integrity check failed.' }
}

$installer = (Resolve-Path -LiteralPath $InstallerPath).Path
if ((Test-Path -LiteralPath $installDir) -or (Test-Path -LiteralPath $appData)) {
    throw 'A disposable runner with a fresh Weijin profile is required.'
}
Invoke-Installer $installer "/S /D=$installDir"
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw 'Windows app executable is missing.' }

$reader = [System.IO.BinaryReader]::new([System.IO.File]::OpenRead($exe))
try {
    $reader.BaseStream.Position = 0x3C
    $reader.BaseStream.Position = $reader.ReadUInt32()
    if ($reader.ReadUInt32() -ne 0x00004550 -or $reader.ReadUInt16() -ne 0x8664) {
        throw 'The installed executable is not a Windows x64 PE file.'
    }
} finally {
    $reader.Dispose()
}
Assert-AppStarts
Assert-Database
Set-Content -LiteralPath $marker -Value 'weijin-keep-app-data'
$beforeReinstall = (Get-FileHash -LiteralPath $database -Algorithm SHA256).Hash

Invoke-Installer $installer "/S /D=$installDir"
if (-not (Test-Path -LiteralPath $marker) -or
    (Get-FileHash -LiteralPath $database -Algorithm SHA256).Hash -ne $beforeReinstall) {
    throw 'Reinstall changed or removed user data.'
}
Assert-AppStarts
Assert-Database
# Run a temporary copy synchronously so NSIS can remove the installed uninstaller.
$uninstaller = Join-Path $env:RUNNER_TEMP 'weijin-smoke-uninstall.exe'
Copy-Item -LiteralPath (Join-Path $installDir 'uninstall.exe') -Destination $uninstaller
Invoke-Installer $uninstaller "/S _?=$installDir"
Remove-Item -LiteralPath $uninstaller
if (Test-Path -LiteralPath $exe) { throw 'Uninstall left the executable in place.' }
if (-not (Test-Path -LiteralPath $marker)) { throw 'Uninstall removed the user profile.' }

Write-Host 'Windows x64 install, launch, database, reinstall and uninstall passed.'
