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

exec qemu-system-x86_64 \
  -machine q35,accel=kvm \
  -cpu host -smp 2 -m 1G \
  -bios /usr/share/edk2/x64/OVMF.4m.fd \
  -drive "format=raw,file=fat:rw:esp" \
  -net none \
  -display gtk \
  -debugcon stdio \
  -serial file:serial.log \
  -no-reboot
