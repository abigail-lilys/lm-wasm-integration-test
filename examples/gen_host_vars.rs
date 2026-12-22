// SPDX-License-Identifier: GPL-3.0-or-later
//! 扫描目录下全部 LSB，把表达式里出现过的字符串/变量名（CP932 十六进制）逐行输出，
//! 作为 set_host_var_candidates 的候选表。用法：gen_host_vars testdata/lsb
use lm_wasm_probe::lsb::LsbScript;
use std::collections::BTreeSet;

fn main() {
    let dir = std::env::args().nth(1).expect("usage: gen_host_vars <lsb dir>");
    let mut names: BTreeSet<Vec<u8>> = BTreeSet::new();
    for entry in std::fs::read_dir(&dir).expect("read dir") {
        let data = std::fs::read(entry.expect("entry").path()).expect("read");
        let Ok(script) = LsbScript::parse(&data) else { continue };
        let Ok(commands) = script.parse_commands() else { continue };
        for cmd in &commands {
            collect(&format!("{:?}", cmd.fields), &mut names);
        }
    }
    for name in names {
        println!("{}", name.iter().map(|b| format!("{b:02x}")).collect::<String>());
    }
}

/// 从 Debug 文本里取 `StringBytes([..])` 与 `name: [..]` 两类字节串。
fn collect(text: &str, out: &mut BTreeSet<Vec<u8>>) {
    for marker in ["StringBytes([", "name: ["] {
        for part in text.split(marker).skip(1) {
            let Some(end) = part.find(']') else { continue };
            let bytes: Vec<u8> = part[..end].split(',').filter_map(|n| n.trim().parse().ok()).collect();
            if !bytes.is_empty() && bytes.len() <= 128 && !bytes.starts_with(b"____") {
                out.insert(bytes);
            }
        }
    }
}
