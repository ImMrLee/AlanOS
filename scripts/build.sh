#!/usr/bin/env bash
# 按正确顺序构建：先用户态所有 bin，再让内核 include_bytes! 嵌入它们。
set -euo pipefail

cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

(cd user && cargo build --release)
cargo build --release

echo
echo "built: target/x86_64-unknown-uefi/release/alanos.efi"
