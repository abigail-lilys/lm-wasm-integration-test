use lm_wasm_probe::lsb::{CommandFieldValue, CommandType, LsbScript};
use lm_wasm_probe::vm_ir::VmPc;
use lm_wasm_probe::vm_project::VmProject;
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

fn decode_hex(input: &str) -> Vec<u8> {
    assert_eq!(input.len() % 2, 0);

    (0..input.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&input[i..i + 2], 16).unwrap())
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

#[test]
fn audit_all_calls_into_page_115() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    let mut scripts = Vec::new();

    for entry in &manifest {
        let full_path = decode_hex(&entry.path_cp932_hex);
        let basename = decode_hex(&entry.basename_cp932_hex);
        let data = fs::read(root.join("testdata/lsb").join(&entry.extracted_filename)).unwrap();

        let script = LsbScript::parse(&data).unwrap();
        scripts.push((full_path, basename, script));
    }

    let project = VmProject::from_scripts_with_basenames(scripts).unwrap();

    let target_index = 115usize;
    let target_entry = manifest
        .iter()
        .find(|e| e.archive_index == target_index)
        .unwrap();

    println!("TARGET PAGE: {}", target_entry.archive_path);
    println!("TARGET PATH HEX: {}", target_entry.path_cp932_hex);
    println!("TARGET BASENAME HEX: {}", target_entry.basename_cp932_hex);

    let mut incoming_count = 0usize;

    println!();
    println!("========== ALL INCOMING CALLS ==========");

    for source_index in 0..project.page_count() {
        let source_page = project.page(source_index).unwrap();

        for pc_index in 0..source_page.program.instruction_count() {
            let pc = VmPc(pc_index);
            let instruction = source_page.program.instruction(pc).unwrap();

            if instruction.header.command_type != CommandType::Call {
                continue;
            }

            let mut target_path: Option<Vec<u8>> = None;
            let mut label: Option<u32> = None;

            for field in &instruction.fields {
                match (field.name, &field.value) {
                    ("Page", CommandFieldValue::Bytes(value)) => {
                        target_path = Some(value.clone());
                    }
                    ("Label", CommandFieldValue::U32(value)) => {
                        label = Some(*value);
                    }
                    _ => {}
                }
            }

            let target_path = target_path.unwrap_or_default();

            let resolved = project.resolve_jump_target(source_index, &target_path);

            if resolved != Ok(target_index) {
                continue;
            }

            incoming_count += 1;

            println!();
            println!("--- INCOMING CALL #{} ---", incoming_count);
            println!("SOURCE PAGE INDEX: {}", source_index);
            println!("SOURCE PAGE PATH: {}", manifest[source_index].archive_path);
            println!("SOURCE PC: {}", pc_index);
            println!("TARGET PATH HEX: {}", hex(&target_path));
            println!("TARGET LABEL: {:?}", label);
            println!("CALL FIELDS:");
            println!("{:#?}", instruction.fields);

            println!("NEARBY COMMANDS (up to 12 before, 3 after):");

            let start = pc_index.saturating_sub(12);
            let end = (pc_index + 4).min(source_page.program.instruction_count());

            for nearby_pc in start..end {
                let nearby = source_page.program.instruction(VmPc(nearby_pc)).unwrap();

                let marker = if nearby_pc == pc_index { " >>>" } else { "" };

                println!(
                    "  PC {:>5}: {:?}{}",
                    nearby_pc, nearby.header.command_type, marker
                );

                if nearby_pc == pc_index {
                    println!("    CALL FIELDS: {:#?}", nearby.fields);
                }
            }
        }
    }

    println!();
    println!("TOTAL INCOMING CALLS TO PAGE 115: {}", incoming_count);
}
