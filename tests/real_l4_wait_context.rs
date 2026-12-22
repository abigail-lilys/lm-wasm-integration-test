use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::LsbScript;

fn dump_range(root: &PathBuf, file: &str, start: usize, end: usize) {
    let path = root.join("testdata/lsb").join(file);
    let bytes = fs::read(&path).unwrap_or_else(|e| panic!("cannot read {}: {}", path.display(), e));

    let script = LsbScript::parse(&bytes).expect("LSB parse failed");
    let commands = script.parse_commands().expect("command parse failed");

    println!(
        "\n========== {} PC {}..{} (total={}) ==========",
        file,
        start,
        end,
        commands.len()
    );

    for pc in start..=end {
        let Some(command) = commands.get(pc) else {
            println!("\n--- PC {} OUT OF RANGE ---", pc);
            continue;
        };

        println!("\n--- PC {} {:?} ---", pc, command.header.command_type);

        for field in &command.fields {
            println!("FIELD {}: {:#?}", field.name, field.value);
        }
    }
}

#[test]
fn dump_real_wait_instruction_contexts() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let file = "0007_00000397.lsb";

    dump_range(&root, file, 90, 103);
    dump_range(&root, file, 205, 216);
    dump_range(&root, file, 248, 265);
    dump_range(&root, file, 405, 416);
}
