use lm_wasm_probe::lsb::{CommandFieldValue, CommandType, LsbScript};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    archive_index: usize,
    extracted_filename: String,
}

#[test]
fn audit_0115_pr_source() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    let entry = manifest
        .iter()
        .find(|e| e.archive_index == 115)
        .expect("archive_index 115 missing");

    let path = root.join("testdata/lsb").join(&entry.extracted_filename);
    println!("0115 FILE: {}", path.display());

    let data = fs::read(&path).unwrap();
    let script = LsbScript::parse(&data).unwrap();
    let commands = script.parse_commands().unwrap();

    println!("\\n========== PAGE 115 TAIL AUDIT ==========");
    println!("INSTRUCTION_COUNT: {}", commands.len());
    let start = commands.len().saturating_sub(8);
    for (pc, command) in commands.iter().enumerate().skip(start) {
        println!("PC {}: {:?}", pc, command.header.command_type);
    }

    println!("\n========== PC0-PC7 FULL COMMANDS ==========");

    for pc in (0..=7).chain(111..commands.len()) {
        let command = commands
            .get(pc)
            .unwrap_or_else(|| panic!("PC{} missing", pc));

        println!(
            "\n========== PC{} {:?} ==========",
            pc, command.header.command_type
        );

        println!("{:#?}", command.fields);

        let dump = format!("{:#?}", command.fields);
        if dump.contains("__pr") {
            println!("*** FOUND __pr IN PC{} ***", pc);
        }
    }

    println!("\n========== PC7 BOXNEW PROPERTY MAP ==========");

    let command = &commands[7];
    assert_eq!(command.header.command_type, CommandType::BoxNew);

    let bitmap = script
        .command_params
        .get(CommandType::BoxNew as usize)
        .expect("BoxNew bitmap missing");

    let enabled_ids: Vec<usize> = bitmap
        .iter()
        .enumerate()
        .filter_map(|(i, enabled)| enabled.then_some(i + 1))
        .collect();

    let components = command
        .fields
        .iter()
        .find_map(|field| {
            if field.name == "components" {
                if let CommandFieldValue::LiveParserArray(values) = &field.value {
                    return Some(values);
                }
            }
            None
        })
        .expect("PC7 components missing");

    println!("enabled property IDs: {enabled_ids:?}");
    println!("components count: {}", components.len());

    assert_eq!(enabled_ids.len(), components.len());

    for (property_id, parser) in enabled_ids.iter().zip(components.iter()) {
        let dump = format!("{parser:#?}");

        println!("\n----- PROPERTY {property_id:#04x} -----\n{dump}");

        if dump.contains("__pr") {
            println!("*** PROPERTY {property_id:#04x} REFERENCES __pr ***");
        }
    }
}
