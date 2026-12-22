use lm_wasm_probe::lsb::{CommandFieldValue, LsbScript, ParamValue};
use serde::Deserialize;
use std::{collections::BTreeMap, fs, path::PathBuf};
#[derive(Deserialize)]
struct M {
    extracted_filename: String,
}

/// 列出所有读取 @KeyPush/@KeyDown 的位置及键值，找系统菜单的触发键。
#[test]
fn audit_keypush_keys() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let m: Vec<M> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();
    let mut by_key: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    for item in &m {
        let data = fs::read(root.join("testdata/lsb").join(&item.extracted_filename)).unwrap();
        let cmds = LsbScript::parse(&data).unwrap().parse_commands().unwrap();
        for (i, c) in cmds.iter().enumerate() {
            for f in &c.fields {
                if let CommandFieldValue::LiveParser(p) = &f.value {
                    for e in &p.entries {
                        if e.type_id == 10 && e.operands.len() == 2 {
                            if let (ParamValue::StringBytes(n), ParamValue::Int(k)) =
                                (&e.operands[0].value, &e.operands[1].value)
                            {
                                if n == b"@KeyPush" || n == b"@KeyDown" {
                                    by_key
                                        .entry(*k as i64)
                                        .or_default()
                                        .push(format!("{}#{}", item.extracted_filename, i));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    for (k, v) in &by_key {
        println!(
            "KEYUSE {k}: {}",
            v.iter().take(6).cloned().collect::<Vec<_>>().join(" ")
        );
    }
}
