use lm_wasm_probe::lsb::{CommandFieldValue, LiveParser, LsbScript, ParamValue};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    archive_index: usize,
    archive_path: String,
    extracted_filename: String,
}

fn contains_target(bytes: &[u8], target: &[u8]) -> bool {
    bytes.windows(target.len()).any(|window| window == target)
}

fn scan_parser(parser: &LiveParser, target: &[u8], location: &str, hits: &mut usize) {
    for (entry_index, entry) in parser.entries.iter().enumerate() {
        let entry_name = format!("{location}.entry[{entry_index}]");

        if contains_target(&entry.name, target) {
            *hits += 1;
            println!("HIT #{hits}: {entry_name}.name");
            println!("  BYTES: {:?}", entry.name);
        }

        for (operand_index, operand) in entry.operands.iter().enumerate() {
            if let ParamValue::StringBytes(bytes) = &operand.value {
                if contains_target(bytes, target) {
                    *hits += 1;
                    println!("HIT #{hits}: {entry_name}.operand[{operand_index}]");
                    println!("  PARAM TYPE: {}", operand.type_id);
                    println!("  BYTES: {bytes:?}");
                }
            }
        }
    }
}

#[test]
fn audit_all_statusfontname_references() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    let target = b"StatusFontName";

    let mut total_commands = 0usize;
    let mut total_fields = 0usize;
    let mut hits = 0usize;

    println!("TOTAL PAGES: {}", manifest.len());

    for page in &manifest {
        let path = root.join("testdata/lsb").join(&page.extracted_filename);
        let data =
            fs::read(&path).unwrap_or_else(|e| panic!("read {} failed: {e}", path.display()));

        let script = LsbScript::parse(&data)
            .unwrap_or_else(|e| panic!("parse {} failed: {e}", path.display()));

        let commands = script
            .parse_commands()
            .unwrap_or_else(|e| panic!("parse commands {} failed: {e}", path.display()));

        for (pc, command) in commands.iter().enumerate() {
            total_commands += 1;

            let command_location = format!(
                "page={} file={} pc={} command={:?}",
                page.archive_path, page.extracted_filename, pc, command.header.command_type
            );

            for (field_index, field) in command.fields.iter().enumerate() {
                total_fields += 1;

                let location = format!("{command_location}.field[{field_index}]({})", field.name);

                match &field.value {
                    CommandFieldValue::Bytes(bytes) => {
                        if contains_target(bytes, target) {
                            hits += 1;
                            println!("HIT #{hits}: {location}.Bytes");
                            println!("  BYTES: {bytes:?}");
                        }
                    }

                    CommandFieldValue::LiveParser(parser) => {
                        scan_parser(parser, target, &location, &mut hits);
                    }

                    CommandFieldValue::LiveParserArray(parsers) => {
                        for (index, parser) in parsers.iter().enumerate() {
                            let array_location = format!("{location}.array[{index}]");
                            scan_parser(parser, target, &array_location, &mut hits);
                        }
                    }

                    CommandFieldValue::U32(_)
                    | CommandFieldValue::U8(_)
                    | CommandFieldValue::TpWord(_) => {}
                }
            }
        }
    }

    println!();
    println!("========== AUDIT SUMMARY ==========");
    println!("TOTAL PAGES: {}", manifest.len());
    println!("TOTAL COMMANDS: {total_commands}");
    println!("TOTAL FIELDS: {total_fields}");
    println!("STATUSFONTNAME REFERENCES: {hits}");

    if hits == 0 {
        println!("RESULT: No exact byte-string reference found.");
    }
}
