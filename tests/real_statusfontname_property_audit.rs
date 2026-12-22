use lm_wasm_probe::lsb::{CommandFieldValue, CommandType, LsbScript};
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
fn audit_0115_mesnew_property_16() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    let entry = manifest
        .iter()
        .find(|e| e.archive_index == 115)
        .expect("page 115 missing");

    let path = root.join("testdata/lsb").join(&entry.extracted_filename);
    let data = fs::read(&path).unwrap();
    let script = LsbScript::parse(&data).unwrap();
    let commands = script.parse_commands().unwrap();

    println!("PAGE: {}", entry.archive_path);

    let command = &commands[8];
    assert_eq!(command.header.command_type, CommandType::MesNew);

    let bitmap = script
        .command_params
        .get(CommandType::MesNew as usize)
        .expect("MesNew bitmap missing");

    let enabled: Vec<usize> = bitmap
        .iter()
        .enumerate()
        .filter_map(|(i, value)| value.then_some(i + 1))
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
        .expect("MesNew components missing");

    assert_eq!(enabled.len(), components.len());

    let index = enabled
        .iter()
        .position(|id| *id == 16)
        .expect("property 16 not enabled");

    println!("PROPERTY ID: 16");
    println!("COMPONENT INDEX: {index}");
    println!("========== PROPERTY 16 RAW PARSER ==========");
    println!("{:#?}", components[index]);

    println!("========== ALL PC8 COMPONENT STRING VALUES ==========");
    for (property_id, parser) in enabled.iter().zip(components.iter()) {
        println!("PROPERTY {property_id:#04x}: {parser:#?}");
    }
}
