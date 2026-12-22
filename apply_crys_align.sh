#!/data/data/com.termux/files/usr/bin/bash
# 用法：bash apply_crys_align.sh   （把 lm-crys-align.patch 和 lm-crys-align-extras.tar.gz 放在 ~/storage/downloads 或当前目录）
set -e
PROJ=~/lm-wasm-integration-test
SRC=""
for d in . ~/storage/downloads ~/Download ~/downloads; do
  [ -f "$d/lm-crys-align.patch" ] && SRC="$d" && break
done
[ -z "$SRC" ] && { echo "找不到 lm-crys-align.patch"; exit 1; }
cd "$PROJ"
cp -a src "src.bak.before-crys-align.$(date +%s)"
patch -p1 --dry-run < "$SRC/lm-crys-align.patch"
patch -p1 < "$SRC/lm-crys-align.patch"
tar -xzf "$SRC/lm-crys-align-extras.tar.gz" -C "$PROJ"
cargo test --release --lib 2>&1 | tail -5
