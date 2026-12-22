use lm_wasm_probe::lsb::{CommandType, LsbScript};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    archive_index: usize,
    archive_path: String,
    extracted_filename: String,
}

#[test]
fn audit_doevent_distribution() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    let mut total_commands = 0usize;
    let mut total_doevent = 0usize;
    let mut page_counts = BTreeMap::<String, usize>::new();

    for page in &manifest {
        let path = root.join("testdata/lsb").join(&page.extracted_filename);
        let script = LsbScript::parse(&fs::read(path).unwrap()).unwrap();
        let commands = script.parse_commands().unwrap();

        total_commands += commands.len();

        for (pc, command) in commands.iter().enumerate() {
            if command.header.command_type != CommandType::DoEvent {
                continue;
            }

            total_doevent += 1;
            *page_counts.entry(page.archive_path.clone()).or_default() += 1;

            println!();
            println!("========== DOEVENT #{total_doevent} ==========");
            println!("ARCHIVE INDEX: {}", page.archive_index);
            println!("PAGE: {}", page.archive_path);
            println!("FILE: {}", page.extracted_filename);
            println!("PC: {pc}");
            println!("HEADER: {:#?}", command.header);
            println!("FIELDS: {:#?}", command.fields);

            let start = pc.saturating_sub(2);
            let end = (pc + 3).min(commands.len());

            for neighbor_pc in start..end {
                if neighbor_pc == pc {
                    continue;
                }
                println!(
                    "--- PC {neighbor_pc}: {:?} ---",
                    commands[neighbor_pc].header.command_type
                );
                println!("{:#?}", commands[neighbor_pc].fields);
            }
        }
    }

    println!();
    println!("========== SUMMARY ==========");
    println!("TOTAL COMMANDS: {total_commands}");
    println!("TOTAL DOEVENT: {total_doevent}");
    println!("PAGES WITH DOEVENT: {}", page_counts.len());

    for (page, count) in page_counts {
        println!("{count:>4}  {page}");
    }
}
