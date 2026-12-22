#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# 构建 wasm 并生成 pkg/（web）与 pkg-node/（nodejs）。
# wasm-opt 产物必须通过 Node 加载冒烟才会采用，否则回落到未优化版本。
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=target/pkg-build
BG=lm_wasm_probe_bg.wasm
cargo build --target wasm32-unknown-unknown --release
RAW=target/wasm32-unknown-unknown/release/lm_wasm_probe.wasm
rm -rf "$OUT" && mkdir -p "$OUT"
wasm-bindgen --target web    --out-dir "$OUT/pkg"      "$RAW"
wasm-bindgen --target nodejs --out-dir "$OUT/pkg-node" "$RAW"

smoke() {
  node -e "const m=require('$PWD/$1/lm_wasm_probe.js');const v=new m.LmVm();v.set_random_seed(1,2);v.page_count();"
}

cp "$OUT/pkg-node/$BG" "$OUT/raw.wasm"
smoke "$OUT/pkg-node" || { echo "FATAL: 裸 wasm-bindgen 输出在 node 里也加载失败"; exit 1; }

FEATS="--enable-mutable-globals --enable-sign-ext --enable-nontrapping-float-to-int --enable-bulk-memory --enable-multivalue --enable-reference-types"
if wasm-opt $FEATS -Oz "$OUT/raw.wasm" -o "$OUT/opt.wasm" \
   && cp "$OUT/opt.wasm" "$OUT/pkg-node/$BG" && smoke "$OUT/pkg-node"; then
  FINAL="$OUT/opt.wasm"; echo "wasm-opt OK"
else
  FINAL="$OUT/raw.wasm"; echo "WARN: wasm-opt 产物不可用，发布未优化版本"
fi

for d in pkg pkg-node; do
  rm -rf "./$d" && mkdir -p "./$d" && cp "$OUT/$d"/* "./$d/" && cp "$FINAL" "./$d/$BG"
done
ls -l pkg/$BG pkg-node/$BG
