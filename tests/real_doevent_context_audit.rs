use lm_wasm_probe::lsb::{CommandType, LsbScript};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    archive_index: usize,
    archive_path: String,
    extracted_filename: String,
}

#[test]
fn audit_doevent_context() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    for page in &manifest {
        let path = root.join("testdata/lsb").join(&page.extracted_filename);
        let script = LsbScript::parse(&fs::read(path).unwrap()).unwrap();
        let commands = script.parse_commands().unwrap();

        for (pc, command) in commands.iter().enumerate() {
            if command.header.command_type != CommandType::DoEvent {
                continue;
            }

            println!("\n========== DOEVENT CONTEXT ==========");
            println!("ARCHIVE INDEX: {}", page.archive_index);
            println!("PAGE: {}", page.archive_path);
            println!("FILE: {}", page.extracted_filename);
            println!("PC: {pc}");

            let start = pc.saturating_sub(5);
            let end = (pc + 6).min(commands.len());

            for index in start..end {
                let current = &commands[index];
                println!("\n----- PC {index} -----");
                println!("TYPE: {:?}", current.header.command_type);
                println!("FIELDS: {:#?}", current.fields);
            }
        }
    }
}
