#!/data/data/com.termux/files/usr/bin/bash
# 重跑与 CrySirror 的差分测试（需要 Rust >= 1.85）
set -e
cd ~/lm-wasm-integration-test/tools/crys-diff
python3 gen_probes.py && python3 gen_db.py && python3 gen_calc.py && python3 gen_ops.py
( cd ref && cargo build --release )
( cd ../.. && cargo build --release --example diff_probe --example diff_db )
R=./ref/target/release; U=../../target/release/examples
$R/probe < probes.json > ref_out.json;  $R/probe_db < db_seqs.json > ref_db.json
$R/probe < calc_probes.json > calc_ref.json; $R/probe < ops_probes.json > ops_ref.json
$U/diff_probe < probes.json > usr_out.json; $U/diff_db < db_seqs.json > usr_db.json
$U/diff_probe < calc_probes.json > calc_usr.json; $U/diff_probe < ops_probes.json > ops_usr.json
echo "== 普通函数"; python3 compare.py 1 | head -40
echo "== DB"; python3 compare_db.py 2
echo "== 运算符(只应剩 / )"; python3 cmp_ops.py 2
