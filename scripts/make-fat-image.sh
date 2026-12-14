#!/usr/bin/env bash
# 生成用于 QEMU 测试的 64 MiB 磁盘：MBR + FAT32 分区 + 几个示例文件。
set -euo pipefail

IMG=${1:-fat.img}
SIZE_MB=${SIZE_MB:-64}

rm -f "$IMG"
dd if=/dev/zero of="$IMG" bs=1M count="$SIZE_MB" status=none

# 1 MiB 对齐的 FAT32 分区
printf 'label: dos\nstart=2048, type=c, bootable\n' | sfdisk -q "$IMG"
mkfs.vfat -F 32 -n ALANOS --offset 2048 "$IMG" >/dev/null

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

printf 'Hello from FAT32!\r\n' >"$TMP/hello.txt"
mkdir -p "$TMP/docs"
printf 'FAT32 directory works.\r\n' >"$TMP/docs/note.txt"
printf 'long file name\r\n' >"$TMP/Long File Name.txt"
: >"$TMP/empty.bin"

mmd -i "$IMG@@1M" ::/docs
mcopy -i "$IMG@@1M" "$TMP/hello.txt" ::/HELLO.TXT
mcopy -i "$IMG@@1M" "$TMP/docs/note.txt" ::/docs/NOTE.TXT
mcopy -i "$IMG@@1M" "$TMP/Long File Name.txt" ::/
mcopy -i "$IMG@@1M" "$TMP/empty.bin" ::/

echo "created $IMG"
