use lm_wasm_probe::lsb::{CommandFieldValue, LsbScript};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    archive_index: usize,
    archive_path: String,
    extracted_filename: String,
}

fn parser_has_target(parser: &lm_wasm_probe::lsb::LiveParser, target: &[u8]) -> bool {
    parser.entries.iter().any(|entry| {
        entry.name == target
            || entry.operands.iter().any(|operand| {
                matches!(
                    &operand.value,
                    lm_wasm_probe::lsb::ParamValue::StringBytes(bytes)
                        if bytes.windows(target.len()).any(|w| w == target)
                )
            })
    })
}

fn command_has_target(command: &lm_wasm_probe::lsb::Command, target: &[u8]) -> bool {
    command.fields.iter().any(|field| match &field.value {
        CommandFieldValue::Bytes(bytes) => bytes.windows(target.len()).any(|w| w == target),
        CommandFieldValue::LiveParser(parser) => parser_has_target(parser, target),
        CommandFieldValue::LiveParserArray(parsers) => {
            parsers.iter().any(|p| parser_has_target(p, target))
        }
        _ => false,
    })
}

#[test]
fn audit_statusfontname_command_contexts() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    let target = b"StatusFontName";
    let mut total = 0usize;

    for page in &manifest {
        let path = root.join("testdata/lsb").join(&page.extracted_filename);
        let data = fs::read(&path).unwrap();
        let script = LsbScript::parse(&data).unwrap();
        let commands = script.parse_commands().unwrap();

        for (pc, command) in commands.iter().enumerate() {
            if !command_has_target(command, target) {
                continue;
            }

            total += 1;
            println!();
            println!("========== HIT {total} ==========");
            println!("ARCHIVE INDEX: {}", page.archive_index);
            println!("PAGE: {}", page.archive_path);
            println!("FILE: {}", page.extracted_filename);
            println!("PC: {pc}");
            println!("COMMAND: {:?}", command.header.command_type);
            println!("========== COMPLETE COMMAND ==========");
            println!("{:#?}", command.fields);

            let start = pc.saturating_sub(2);
            let end = (pc + 3).min(commands.len());

            println!("========== NEIGHBOR COMMANDS {start}..{end} ==========");
            for neighbor_pc in start..end {
                if neighbor_pc == pc {
                    continue;
                }
                let neighbor = &commands[neighbor_pc];
                println!(
                    "--- PC {neighbor_pc}: {:?} ---",
                    neighbor.header.command_type
                );
                println!("{:#?}", neighbor.fields);
            }
        }
    }

    println!();
    println!("========== SUMMARY ==========");
    println!("MATCHING COMMANDS: {total}");
}
