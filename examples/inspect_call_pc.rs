use lm_wasm_probe::lsb::LsbScript;
use serde_json::Value;
use std::fs;
use std::path::PathBuf;

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest: Value =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    let entries = manifest.as_array().unwrap();

    let entry = entries
        .iter()
        .find(|entry| entry["extracted_filename"].as_str() == Some("0092_イベント.lsb"))
        .expect("target extracted file not found in manifest");

    let filename = entry["extracted_filename"].as_str().unwrap();
    let archive_path = entry["archive_path"].as_str().unwrap();

    println!("ARCHIVE: {archive_path}");
    println!("FILE: {filename}");

    let data = fs::read(root.join("testdata/lsb").join(filename)).unwrap();
    let script = LsbScript::parse(&data).unwrap();
    let commands = script.parse_commands().unwrap();

    println!("COMMANDS: {}", commands.len());

    for pc in 380..=385 {
        let command = &commands[pc];

        println!("\n========== PC {pc} ==========");
        println!("TYPE: {:?}", command.header.command_type);
        println!("HEADER: {:?}", command.header);

        for field in &command.fields {
            println!("FIELD {}: {:#?}", field.name, field.value);
        }
    }
}
