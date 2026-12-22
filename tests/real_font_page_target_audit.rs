use lm_wasm_probe::lsb::{CommandFieldValue, CommandType, LiveParser, LsbScript, ParamValue};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    archive_index: usize,
    archive_path: String,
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

fn matches_target(bytes: &[u8], target: &[u8], no_ext: &[u8]) -> bool {
    bytes == target || bytes == no_ext
}

fn scan_parser(
    parser: &LiveParser,
    target: &[u8],
    no_ext: &[u8],
    location: &str,
    hits: &mut usize,
) {
    for (ei, entry) in parser.entries.iter().enumerate() {
        let base = format!("{location}.entry[{ei}]");

        if matches_target(&entry.name, target, no_ext) {
            *hits += 1;
            println!("EXACT ENTRY NAME HIT #{hits}: {base}.name");
            println!("  TYPE={} FUNC={:?}", entry.type_id, entry.func);
            println!("  HEX={}", hex(&entry.name));
        }

        for (oi, operand) in entry.operands.iter().enumerate() {
            if let ParamValue::StringBytes(bytes) = &operand.value {
                if matches_target(bytes, target, no_ext) {
                    *hits += 1;
                    println!("EXACT OPERAND HIT #{hits}: {base}.operand[{oi}]");
                    println!("  ENTRY TYPE={} FUNC={:?}", entry.type_id, entry.func);
                    println!("  PARAM TYPE={}", operand.type_id);
                    println!("  HEX={}", hex(bytes));
                }
            }
        }
    }
}

#[test]
fn audit_font_page_target_strings() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    let target_entry = manifest.iter().find(|e| e.archive_index == 65).unwrap();

    let target = decode_hex(&target_entry.basename_cp932_hex);
    let no_ext = target.strip_suffix(b".lsb").unwrap_or(&target);

    println!("TARGET PAGE: {}", target_entry.archive_path);
    println!("TARGET BASENAME HEX: {}", hex(&target));
    println!("TARGET WITHOUT EXT HEX: {}", hex(no_ext));

    let mut total_exact = 0usize;
    let mut total_target_fields = 0usize;
    let mut total_raw_contains = 0usize;

    for page in &manifest {
        let path = root.join("testdata/lsb").join(&page.extracted_filename);
        let data = fs::read(&path).unwrap();
        let script = LsbScript::parse(&data).unwrap();
        let commands = script.parse_commands().unwrap();

        for (pc, command) in commands.iter().enumerate() {
            for (fi, field) in command.fields.iter().enumerate() {
                let loc = format!(
                    "page={} index={} pc={} command={:?} field[{}]={}",
                    page.archive_path,
                    page.archive_index,
                    pc,
                    command.header.command_type,
                    fi,
                    field.name
                );

                let is_target_field = matches!(
                    (command.header.command_type, field.name),
                    (CommandType::Call, "Page") | (CommandType::Jump, "Page")
                );

                match &field.value {
                    CommandFieldValue::Bytes(bytes) => {
                        if bytes.windows(no_ext.len()).any(|w| w == no_ext) {
                            total_raw_contains += 1;
                            println!("\nRAW FIELD CONTAINS TARGET:");
                            println!("  {loc}");
                            println!("  HEX={}", hex(bytes));
                        }

                        if matches_target(bytes, &target, no_ext) {
                            total_exact += 1;
                            if is_target_field {
                                total_target_fields += 1;
                            }

                            println!("\nEXACT BYTES HIT:");
                            println!("  {loc}");
                            println!("  TARGET FIELD={is_target_field}");
                            println!("  HEX={}", hex(bytes));
                        }
                    }

                    CommandFieldValue::LiveParser(parser) => {
                        let before = total_exact;
                        scan_parser(parser, &target, no_ext, &loc, &mut total_exact);
                        if total_exact > before {
                            println!("  COMMAND FIELD IS TARGET FIELD={is_target_field}");
                        }
                    }

                    CommandFieldValue::LiveParserArray(parsers) => {
                        for (ai, parser) in parsers.iter().enumerate() {
                            let before = total_exact;
                            scan_parser(
                                parser,
                                &target,
                                no_ext,
                                &format!("{loc}.array[{ai}]"),
                                &mut total_exact,
                            );
                            if total_exact > before {
                                println!("  COMMAND FIELD IS TARGET FIELD={is_target_field}");
                            }
                        }
                    }

                    CommandFieldValue::U32(_)
                    | CommandFieldValue::U8(_)
                    | CommandFieldValue::TpWord(_) => {}
                }
            }
        }
    }

    println!("\n========== SUMMARY ==========");
    println!("EXACT STRING HITS: {total_exact}");
    println!("EXACT CALL/JUMP PAGE FIELD HITS: {total_target_fields}");
    println!("RAW BYTE FIELDS CONTAINING BASENAME: {total_raw_contains}");
}
