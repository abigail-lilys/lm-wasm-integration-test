use lm_wasm_probe::lsb::{CommandFieldValue, LsbScript};
use serde::Deserialize;
use std::{fs, path::PathBuf};

#[derive(Debug, Deserialize)]
struct M {
    extracted_filename: String,
}

fn sj(b: &[u8]) -> String {
    encoding_rs::SHIFT_JIS.decode(b).0.into_owned()
}

/// 列出所有指向「セーブ/ロード」页面的 Call/Jump 等命令，供寻找游戏内存档入口。
#[test]
fn audit_save_load_page_callers() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let m: Vec<M> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();
    for item in &m {
        let data = fs::read(root.join("testdata/lsb").join(&item.extracted_filename)).unwrap();
        let script = LsbScript::parse(&data).unwrap();
        let cmds = script.parse_commands().unwrap();
        for (i, c) in cmds.iter().enumerate() {
            for f in &c.fields {
                if let CommandFieldValue::Bytes(b) = &f.value {
                    let s = sj(b);
                    if s.contains("セーブ") || s.contains("ロード") {
                        println!(
                            "CALLER {} #{} line={} type={} field={} = {:?}",
                            item.extracted_filename,
                            i,
                            c.header.line_no,
                            c.header.command_type.name(),
                            f.name,
                            s
                        );
                    }
                }
            }
        }
    }
}
