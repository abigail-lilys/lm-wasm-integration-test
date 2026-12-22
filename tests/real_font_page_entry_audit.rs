use lm_wasm_probe::lsb::LsbScript;
use serde::Deserialize;
use std::{fs, path::PathBuf};

#[derive(Deserialize)]
struct Entry {
    archive_index: usize,
    archive_path: String,
    extracted_filename: String,
}

#[test]
fn audit_font_page_entry() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    let manifest: Vec<Entry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    let page = manifest
        .iter()
        .find(|p| p.archive_index == 65)
        .expect("archive index 65 missing");

    println!("PAGE: {}", page.archive_path);
    println!("FILE: {}", page.extracted_filename);

    let data = fs::read(root.join("testdata/lsb").join(&page.extracted_filename)).unwrap();

    let script = LsbScript::parse(&data).unwrap();
    let commands = script.parse_commands().unwrap();

    println!("COMMAND COUNT: {}", commands.len());

    for (pc, command) in commands.iter().enumerate().take(20) {
        println!("\n========== PC {pc} ==========");
        println!("TYPE: {:?}", command.header.command_type);
        println!("{:#?}", command.fields);
    }
}
