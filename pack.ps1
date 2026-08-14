# One-click pack: cargo build --release -> UPX -> dist\gamer-yaml-gen.zip
# Usage: powershell -ExecutionPolicy Bypass -File pack.ps1
# NOTE: keep this file pure ASCII (no Chinese comments), otherwise
# Windows PowerShell 5.1 may mis-decode it as ANSI/GBK and swallow newlines.
# Do NOT set $ErrorActionPreference = "Stop": native tools (cargo/upx) write
# progress to stderr, which PS 5.1 would treat as a terminating error.
$ErrorActionPreference = "Continue"

# Locate tools by absolute path (independent of PATH)
$cargoBin = "D:\Scoop\apps\rustup-gnu\current\.cargo\bin"
$cargo = Join-Path $cargoBin "cargo.exe"
if (-not (Test-Path $cargo)) { $cargo = "cargo" }

$upx = "upx"
$upxShim = "D:\Scoop\shims\upx.exe"
if (Test-Path $upxShim) { $upx = $upxShim }

$env:CARGO_HOME = "D:\Scoop\apps\rustup-gnu\current\.cargo"
$env:RUSTUP_HOME = "D:\Scoop\apps\rustup-gnu\current\.rustup"

& $cargo build --release
if ($LASTEXITCODE -ne 0) { Write-Error "build failed"; exit 1 }

& $upx -k --best --lzma target\release\gamer-yaml-gen.exe
if ($LASTEXITCODE -ne 0) { Write-Error "upx failed"; exit 1 }

$dist = Join-Path $PWD "dist"
New-Item -ItemType Directory -Force -Path $dist | Out-Null
Copy-Item target\release\gamer-yaml-gen.exe (Join-Path $dist "gamer-yaml-gen.exe") -Force
Copy-Item README.md (Join-Path $dist "README.md") -Force

$zip = Join-Path $dist "gamer-yaml-gen.zip"
Remove-Item $zip -Force -ErrorAction SilentlyContinue
$sevenZip = "D:\Scoop\shims\7z.exe"
Push-Location $dist
try {
    if (Test-Path $sevenZip) {
        & $sevenZip a -tzip -mx9 $zip gamer-yaml-gen.exe README.md | Out-Null
    } else {
        Compress-Archive -Path "gamer-yaml-gen.exe", "README.md" -DestinationPath $zip -Force
    }
} finally {
    Pop-Location
}
Remove-Item (Join-Path $dist "gamer-yaml-gen.exe"), (Join-Path $dist "README.md") -Force

Get-Item $zip | Select-Object FullName, @{n='SizeMB';e={[math]::Round($_.Length/1MB,2)}}
Write-Output "pack done: $zip"
