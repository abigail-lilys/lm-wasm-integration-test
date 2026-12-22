use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::{CommandType, LsbScript};

fn dump_range(root: &PathBuf, file: &str, start: usize, end: usize) {
    let path = root.join("testdata/lsb").join(file);
    let bytes = fs::read(&path).unwrap_or_else(|e| panic!("cannot read {}: {}", path.display(), e));
    let script = LsbScript::parse(&bytes).unwrap();
    let commands = script.parse_commands().unwrap();

    println!("\n========== {} PC {}..{} ==========", file, start, end);

    for pc in start..=end {
        let Some(command) = commands.get(pc) else {
            println!("@{} <OUT OF RANGE>", pc);
            continue;
        };

        println!("\n--- PC {} {:?} ---", pc, command.header.command_type);
        println!("{:#?}", command.fields);

        if command.header.command_type == CommandType::Wait {
            for name in ["Calc", "Time", "StopEvent"] {
                let found = command.fields.iter().find(|f| f.name == name);
                println!("FIELD {}: {:#?}", name, found);
            }
        }
    }
}

#[test]
fn dump_real_wait_expression_trees() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    dump_range(&root, "0005_000002A1.lsb", 404, 425);
    dump_range(&root, "0006_000002C3.lsb", 95, 100);
    dump_range(&root, "0007_00000397.lsb", 208, 213);
    dump_range(&root, "0007_00000397.lsb", 251, 262);
    dump_range(&root, "0007_00000397.lsb", 405, 416);
    dump_range(&root, "0004_0000012E.lsb", 450, 455);
}
