#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export PATH="$HOME/.cargo/bin:$PATH"

echo "[user] building userland..."
( cd user && cargo build --release )

PROFILE="${1:-release}"
FEATURE_ARGS=()
if [ "${FAST_BOOT:-0}" = "1" ]; then
  FEATURE_ARGS+=(--features fast-boot)
fi
cargo build --profile "$PROFILE" "${FEATURE_ARGS[@]}"

mkdir -p esp/EFI/BOOT
cp "target/x86_64-unknown-uefi/$PROFILE/alanos.efi" esp/EFI/BOOT/BOOTX64.EFI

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
  -machine q35,accel=kvm \
  -cpu host -smp 2 -m 1G \
  -bios /usr/share/edk2/x64/OVMF.4m.fd \
  -drive "format=raw,file=fat:rw:esp" \
  "${DISK_ARGS[@]}" \
  -net none \
  -display "${DISPLAY_MODE:-gtk}" \
  -debugcon stdio \
  -serial file:serial.log \
  -no-reboot
