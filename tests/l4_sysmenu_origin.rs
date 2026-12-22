use lm_wasm_probe::lsb::{CommandFieldValue, LsbScript, ParamValue};
use serde::Deserialize;
use std::{fs, path::PathBuf};
#[derive(Deserialize)]
struct M {
    extracted_filename: String,
}
fn sj(b: &[u8]) -> String {
    encoding_rs::SHIFT_JIS.decode(b).0.into_owned()
}

#[test]
fn find_system_menu_creators() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let m: Vec<M> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();
    for item in &m {
        let data = fs::read(root.join("testdata/lsb").join(&item.extracted_filename)).unwrap();
        let cmds = LsbScript::parse(&data).unwrap().parse_commands().unwrap();
        for (i, c) in cmds.iter().enumerate() {
            let mut hit = false;
            let mut txt = String::new();
            for f in &c.fields {
                match &f.value {
                    CommandFieldValue::Bytes(b) => {
                        let s = sj(b);
                        if s.contains("システムメニュー") && true {
                            hit = true;
                            txt += &format!(" {}={:?}", f.name, s);
                        }
                    }
                    CommandFieldValue::LiveParser(p) => {
                        for e in &p.entries {
                            for o in &e.operands {
                                if let ParamValue::StringBytes(b) = &o.value {
                                    let s = sj(b);
                                    if s.contains("システムメニュー") {
                                        hit = true;
                                        txt += &format!(" {}:{:?}", f.name, s);
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            if hit && matches!(c.header.command_type.name(), "Call" | "Jump") {
                println!(
                    "SYSMENU {} #{} {}{}",
                    item.extracted_filename,
                    i,
                    c.header.command_type.name(),
                    txt
                );
            }
        }
    }
}
