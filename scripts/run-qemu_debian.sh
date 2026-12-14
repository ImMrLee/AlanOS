#!/usr/bin/env bash
# AlanOS launcher for Debian / Ubuntu
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export PATH="$HOME/.cargo/bin:$PATH"

PROFILE="${1:-release}"
case "$PROFILE" in
  dev) OUT=debug ;;
  release) OUT=release ;;
  *) OUT="$PROFILE" ;;
esac

echo "[user] building userland..."
( cd user && cargo build --release )

echo "[kernel] building ($PROFILE)..."
cargo build --profile "$PROFILE"

mkdir -p esp/EFI/BOOT
cp "target/x86_64-unknown-uefi/$OUT/alanos.efi" esp/EFI/BOOT/BOOTX64.EFI

FW_ARGS=()
find_firmware() {
    local pair code vars combined
    for pair in \
        "/usr/share/OVMF/OVMF_CODE_4M.fd:/usr/share/OVMF/OVMF_VARS_4M.fd" \
        "/usr/share/OVMF/OVMF_CODE.fd:/usr/share/OVMF/OVMF_VARS.fd" \
        "/usr/share/edk2/ovmf/OVMF_CODE.fd:/usr/share/edk2/ovmf/OVMF_VARS.fd" \
        "/usr/share/edk2/x64/OVMF_CODE.4m.fd:/usr/share/edk2/x64/OVMF_VARS.4m.fd" \
        "/usr/share/qemu/ovmf-x86_64-code.bin:/usr/share/qemu/ovmf-x86_64-vars.bin"
    do
        code="${pair%%:*}"
        vars="${pair##*:}"
        if [ -f "$code" ] && [ -f "$vars" ]; then
            cp -f "$vars" OVMF_VARS.fd
            FW_ARGS=(
                -drive "if=pflash,format=raw,readonly=on,file=$code"
                -drive "if=pflash,format=raw,file=OVMF_VARS.fd"
            )
            echo "[fw] $code"
            return 0
        fi
    done
    for combined in \
        /usr/share/OVMF/OVMF.fd \
        /usr/share/ovmf/OVMF.fd \
        /usr/share/edk2/x64/OVMF.4m.fd \
        /usr/share/qemu/ovmf-x86_64.bin
    do
        if [ -f "$combined" ]; then
            FW_ARGS=(-bios "$combined")
            echo "[fw] $combined"
            return 0
        fi
    done
    echo "找不到 OVMF 固件，请先安装：sudo apt install ovmf" >&2
    return 1
}
find_firmware

ACCEL="${ACCEL:-kvm}"
if [ "$ACCEL" = "kvm" ] && [ ! -r /dev/kvm ]; then
    echo "[warn] /dev/kvm 不可读，改用 TCG（会很慢）" >&2
    ACCEL=tcg
fi

if [ "$ACCEL" = "kvm" ]; then
    CPU=(-cpu host)
else
    CPU=(-cpu max)
fi

DISK_ARGS=()
if [ -n "${FAT_IMG:-}" ]; then
  if [ ! -f "$FAT_IMG" ]; then
    echo "[disk] not found: $FAT_IMG" >&2
    exit 1
  fi
  echo "[disk] $FAT_IMG"
  DISK_ARGS+=(-drive "id=vd0,file=$FAT_IMG,if=none,format=raw")
  DISK_ARGS+=(-device "virtio-blk-pci,drive=vd0,disable-legacy=on")
fi

exec qemu-system-x86_64 \
  -machine "q35,accel=$ACCEL" \
  "${CPU[@]}" -smp 2 -m 1G \
  "${FW_ARGS[@]}" \
  -drive "format=raw,file=fat:rw:esp" \
  "${DISK_ARGS[@]}" \
  -net none \
  -display "${DISPLAY_MODE:-gtk}" \
  -debugcon stdio \
  -serial file:serial.log \
  -no-reboot
