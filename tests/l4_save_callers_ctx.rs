use lm_wasm_probe::lsb::{CommandFieldValue, LiveParser, LsbScript, ParamValue};
use std::{fs, path::PathBuf};

fn sj(b: &[u8]) -> String {
    encoding_rs::SHIFT_JIS.decode(b).0.into_owned()
}

fn expr(p: &LiveParser) -> String {
    p.entries
        .iter()
        .map(|e| {
            let args: Vec<String> = e
                .operands
                .iter()
                .map(|o| match &o.value {
                    ParamValue::StringBytes(b) => format!("{:?}", sj(b)),
                    ParamValue::Int(n) => n.to_string(),
                    ParamValue::Flag(b) => format!("flag{b}"),
                    ParamValue::Float80(_) => "f80".into(),
                })
                .collect();
            format!(
                "[t{} f{:?} {} ({})]",
                e.type_id,
                e.func,
                sj(&e.name),
                args.join(",")
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn dump(root: &PathBuf, file: &str, a: usize, b: usize) {
    let data = fs::read(root.join("testdata/lsb").join(file)).unwrap();
    let cmds = LsbScript::parse(&data).unwrap().parse_commands().unwrap();
    println!("== {file} PC {a}..{b}");
    for pc in a..=b {
        let Some(c) = cmds.get(pc) else { break };
        let mut s = format!("@{pc} {}", c.header.command_type.name());
        for f in &c.fields {
            match &f.value {
                CommandFieldValue::LiveParser(p) if !p.entries.is_empty() => {
                    s += &format!(" {}={}", f.name, expr(p))
                }
                CommandFieldValue::Bytes(v) if !v.is_empty() => {
                    s += &format!(" {}={:?}", f.name, sj(v))
                }
                CommandFieldValue::U32(n) => s += &format!(" {}={n}", f.name),
                CommandFieldValue::U8(n) => s += &format!(" {}={n}", f.name),
                _ => {}
            }
        }
        println!("{s}");
    }
}

#[test]
fn dump_save_caller_contexts() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    dump(&root, "0061_オプションサウンドスライダー変化時.lsb", 0, 14);
    dump(&root, "0083_■開始.lsb", 0, 400);
}
