use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::{CommandType, LsbScript};

fn dump(root: &PathBuf, file: &str, ranges: &[(usize, usize)]) {
    let path = root.join("testdata/lsb").join(file);
    let bytes = fs::read(&path).unwrap();
    let script = LsbScript::parse(&bytes).unwrap();
    let commands = script.parse_commands().unwrap();

    println!("\n========== {} ==========", file);

    for &(start, end) in ranges {
        println!("\n--- PC {}..{} ---", start, end);

        for pc in start..=end {
            let Some(cmd) = commands.get(pc) else {
                println!("@{} OUT_OF_RANGE", pc);
                continue;
            };

            let ty = cmd.header.command_type;
            println!("\n@{} {:?}", pc, ty);

            let names: &[&str] = match ty {
                CommandType::PropMotion => &[
                    "Name", "ObjName", "ObjProp", "Value", "Time", "MoveType", "Paused",
                ],
                CommandType::Wait => &["Calc", "Time", "StopEvent"],
                CommandType::ObjDel => &["Name"],
                CommandType::Calc | CommandType::Jump => &["Calc"],
                CommandType::ImgNew => &["Name"],
                _ => &[],
            };

            for name in names {
                if let Some(field) = cmd.fields.iter().find(|f| f.name == *name) {
                    println!("  {} = {:#?}", name, field.value);
                }
            }
        }
    }
}

#[test]
fn dump_wait_semantics_context() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    dump(&root, "0006_000002C3.lsb", &[(94, 101)]);

    dump(
        &root,
        "0007_00000397.lsb",
        &[(207, 216), (251, 264), (405, 416)],
    );
}
