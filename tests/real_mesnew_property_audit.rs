use lm_wasm_probe::lsb::{CommandFieldValue, CommandType, LsbScript};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    archive_index: usize,
    archive_path: String,
    path_cp932_hex: String,
    basename_cp932_hex: String,
    extracted_filename: String,
}

fn decode_hex(s: &str) -> Vec<u8> {
    assert_eq!(s.len() % 2, 0);

    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn audit_real_0115_mesnew_properties() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    let manifest_data = fs::read(root.join("testdata/lsb_manifest.json")).unwrap();

    let manifest: Vec<ManifestEntry> = serde_json::from_slice(&manifest_data).unwrap();

    assert_eq!(manifest.len(), 118);

    let mut target_script = None;
    let mut target_entry = None;

    for (index, entry) in manifest.iter().enumerate() {
        assert_eq!(entry.archive_index, index);

        let _path = decode_hex(&entry.path_cp932_hex);
        let _basename = decode_hex(&entry.basename_cp932_hex);

        if entry.extracted_filename == "0115_メッセージボックス作成.lsb" {
            assert!(target_script.is_none(), "multiple 0115 pages found");

            let script_path = root.join("testdata/lsb").join(&entry.extracted_filename);

            let data = fs::read(&script_path)
                .unwrap_or_else(|e| panic!("failed to read {}: {}", script_path.display(), e));

            target_script = Some(
                LsbScript::parse(&data).unwrap_or_else(|e| panic!("failed to parse 0115: {e}")),
            );

            target_entry = Some(entry);
        }
    }

    let script = target_script.expect("0115 page not found");
    let entry = target_entry.unwrap();

    let commands = script.parse_commands().unwrap();
    let command = commands.get(8).expect("PC8 missing");

    assert_eq!(command.header.command_type, CommandType::MesNew);

    let bitmap = script
        .command_params
        .get(CommandType::MesNew as usize)
        .expect("MesNew bitmap missing");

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
        .expect("components missing");

    println!("PC8 MesNew enabled property IDs: {enabled_ids:?}");
    println!("components count: {}", components.len());

    assert_eq!(enabled_ids.len(), components.len());

    for (property_id, parser) in enabled_ids.iter().zip(components.iter()) {
        println!("\n========== PROPERTY {property_id:#04x} ==========");
        println!("{parser:#?}");
    }

    println!("\n========== TARGET PROPERTIES ==========");

    for target in [5usize, 6usize] {
        if let Some(index) = enabled_ids.iter().position(|id| *id == target) {
            println!("PROPERTY {target:#04x} COMPONENT INDEX {index}");
            println!("{:#?}", components[index]);
        } else {
            println!("PROPERTY {target:#04x} IS NOT ENABLED");
        }
    }

    println!(
        "\nSOURCE: archive_index={} archive_path={} path_cp932_hex={} basename_cp932_hex={}",
        entry.archive_index, entry.archive_path, entry.path_cp932_hex, entry.basename_cp932_hex
    );
}
