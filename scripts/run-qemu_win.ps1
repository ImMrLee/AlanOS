# AlanOS launcher for Windows (PowerShell)
# Usage:
#   powershell -ExecutionPolicy Bypass -File .\scripts\run-qemu_win.ps1
#   powershell -ExecutionPolicy Bypass -File .\scripts\run-qemu_win.ps1 -Accel tcg
#   powershell -ExecutionPolicy Bypass -File .\scripts\run-qemu_win.ps1 -BuildProfile dev

param(
    [ValidateSet("whpx", "tcg")]
    [string]$Accel = "whpx",
    [string]$BuildProfile = "release",
    [string]$Display = "gtk"
)

$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw "找不到 cargo，请先安装 rustup 并重新打开终端"
}

Write-Host "[user] building userland..."
Push-Location user
cargo build --release
Pop-Location

Write-Host "[kernel] building ($BuildProfile)..."
$outDir = if ($BuildProfile -eq "dev") { "debug" } else { $BuildProfile }
cargo build --profile $BuildProfile

$efi = "target\x86_64-unknown-uefi\$outDir\alanos.efi"
if (-not (Test-Path $efi)) { throw "找不到 $efi" }

New-Item -ItemType Directory -Force -Path "esp\EFI\BOOT" | Out-Null
Copy-Item $efi "esp\EFI\BOOT\BOOTX64.EFI" -Force

$qemu = (Get-Command qemu-system-x86_64.exe -ErrorAction SilentlyContinue).Source
if (-not $qemu) {
    $candidate = "C:\Program Files\qemu\qemu-system-x86_64.exe"
    if (Test-Path $candidate) { $qemu = $candidate } else { throw "找不到 qemu-system-x86_64.exe" }
}

$share = Join-Path (Split-Path -Parent $qemu) "share"

function Find-Firmware([string]$Pattern) {
    if (-not (Test-Path $share)) { return $null }
    Get-ChildItem -Path $share -Recurse -File -Filter $Pattern -ErrorAction SilentlyContinue |
        Select-Object -First 1 -ExpandProperty FullName
}

$code = Find-Firmware "edk2-x86_64-code.fd"
if (-not $code) { $code = Find-Firmware "*x86_64*code*.fd" }
if (-not $code) { $code = Find-Firmware "OVMF*CODE*.fd" }
if (-not $code) { throw "在 $share 下找不到 x86_64 OVMF code 文件" }

$varsSrc = Find-Firmware "edk2-i386-vars.fd"
if (-not $varsSrc) { $varsSrc = Find-Firmware "*vars*.fd" }
if (-not $varsSrc) { $varsSrc = Find-Firmware "OVMF*VARS*.fd" }
if (-not $varsSrc) { throw "在 $share 下找不到 OVMF vars 文件" }

Copy-Item $varsSrc "OVMF_VARS.fd" -Force

Write-Host "[fw]  $code"
Write-Host "[qemu] accel=$Accel display=$Display"
& $qemu `
    -machine "q35,accel=$Accel" `
    -cpu max -smp 2 -m 1G `
    -drive "if=pflash,format=raw,readonly=on,file=$code" `
    -drive "if=pflash,format=raw,file=OVMF_VARS.fd" `
    -drive "format=raw,file=fat:rw:esp" `
    -net none `
    -display $Display `
    -debugcon stdio `
    -serial file:serial.log `
    -no-reboot
