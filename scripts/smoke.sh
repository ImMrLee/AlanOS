#!/usr/bin/env bash
# 启动冒烟：先构建 user + kernel，再用 QEMU 启动到 ring 3 并检查内核日志。
set -euo pipefail

cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

BOOT_WAIT=${BOOT_WAIT:-20}
TIMEOUT=${TIMEOUT:-150}
QEMU=${QEMU:-qemu-system-x86_64}

./scripts/build.sh
mkdir -p esp/EFI/BOOT
cp target/x86_64-unknown-uefi/release/alanos.efi esp/EFI/BOOT/BOOTX64.EFI

if [ -w /dev/kvm ]; then
    ACCEL=kvm
    CPU=host
else
    ACCEL=tcg
    CPU=max
fi

QEMU_ARGS=()
VARS=""
if [ -n "${OVMF:-}" ]; then
    QEMU_ARGS+=(-bios "$OVMF")
elif [ -f /usr/share/edk2/x64/OVMF.4m.fd ]; then
    QEMU_ARGS+=(-bios /usr/share/edk2/x64/OVMF.4m.fd)
elif [ -f /usr/share/OVMF/OVMF_CODE_4M.fd ] && [ -f /usr/share/OVMF/OVMF_VARS_4M.fd ]; then
    VARS=$(mktemp)
    cp /usr/share/OVMF/OVMF_VARS_4M.fd "$VARS"
    QEMU_ARGS+=(-drive "if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd")
    QEMU_ARGS+=(-drive "if=pflash,format=raw,file=$VARS")
elif [ -f /usr/share/ovmf/OVMF.fd ]; then
    QEMU_ARGS+=(-bios /usr/share/ovmf/OVMF.fd)
else
    echo "smoke: OVMF firmware not found (set OVMF=/path/to/OVMF.fd)" >&2
    exit 1
fi

DISK_ARGS=()
if [ -n "${FAT_IMG:-}" ]; then
    DISK_ARGS+=(-drive "id=vd0,file=$FAT_IMG,if=none,format=raw")
    DISK_ARGS+=(-device "virtio-blk-pci,drive=vd0,disable-legacy=on")
fi

LOG=$(mktemp)
cleanup() {
    rm -f "$LOG" "$VARS"
}
trap cleanup EXIT

set +e
(
    sleep "$BOOT_WAIT"
    echo quit
) | timeout "$TIMEOUT" "$QEMU" \
    -machine "q35,accel=$ACCEL" -cpu "$CPU" -smp 2 -m 1G \
    "${QEMU_ARGS[@]}" \
    -drive "format=raw,file=fat:rw:esp" \
    "${DISK_ARGS[@]}" \
    -net none -display none -serial none -monitor stdio -no-reboot \
    -debugcon "file:$LOG" >/dev/null 2>&1
rc=$?
set -e

if grep -q "KERNEL EXC\|panicked at" "$LOG"; then
    echo "smoke: kernel exception" >&2
    tail -n 30 "$LOG" >&2
    exit 1
fi

if ! grep -q "stage2: entering ring 3" "$LOG"; then
    echo "smoke: did not reach ring 3 (qemu rc=$rc)" >&2
    tail -n 30 "$LOG" >&2
    exit 1
fi

if [ -n "${FAT_IMG:-}" ] && ! grep -q "fat32: mounted at /disk" "$LOG"; then
    echo "smoke: FAT32 disk was not mounted" >&2
    tail -n 30 "$LOG" >&2
    exit 1
fi

echo "smoke: ok (reached ring 3, qemu rc=$rc)"
