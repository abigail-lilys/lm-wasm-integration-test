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
fn audit_statusfontname_varnew_source() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    println!("TOTAL PAGES: {}", manifest.len());

    let target = b"StatusFontName";
    let mut found = 0usize;
    let mut total_varnew = 0usize;

    for entry in &manifest {
        let path = root.join("testdata/lsb").join(&entry.extracted_filename);

        let data =
            fs::read(&path).unwrap_or_else(|e| panic!("read {} failed: {}", path.display(), e));

        let script = LsbScript::parse(&data)
            .unwrap_or_else(|e| panic!("parse {} failed: {}", path.display(), e));

        let commands = script
            .parse_commands()
            .unwrap_or_else(|e| panic!("parse commands {} failed: {}", path.display(), e));

        for (pc, command) in commands.iter().enumerate() {
            if command.header.command_type != CommandType::VarNew {
                continue;
            }

            total_varnew += 1;

            let mut name: Option<&[u8]> = None;
            let mut type_id: Option<u8> = None;
            let mut scope: Option<u8> = None;
            let mut init = None;

            for field in &command.fields {
                match (field.name, &field.value) {
                    ("Name", CommandFieldValue::Bytes(value)) => {
                        name = Some(value);
                    }
                    ("Type", CommandFieldValue::U8(value)) => {
                        type_id = Some(*value);
                    }
                    ("Scope", CommandFieldValue::U8(value)) => {
                        scope = Some(*value);
                    }
                    ("InitVal", CommandFieldValue::LiveParser(value)) => {
                        init = Some(value);
                    }
                    _ => {}
                }
            }

            if name == Some(target.as_slice()) {
                found += 1;

                println!();
                println!("========== STATUSFONTNAME DECLARATION #{found} ==========");
                println!("ARCHIVE INDEX: {}", entry.archive_index);
                println!("PAGE: {}", entry.archive_path);
                println!("FILE: {}", entry.extracted_filename);
                println!("PC: {}", pc);
                println!("COMMAND: {:?}", command.header.command_type);
                println!("NAME BYTES: {name:?}");
                println!("TYPE: {type_id:?}");
                println!("SCOPE: {scope:?}");

                match init {
                    Some(parser) => {
                        println!("INIT ENTRY COUNT: {}", parser.entries.len());
                        println!("========== INITVAL ==========");
                        println!("{parser:#?}");
                    }
                    None => println!("INITVAL: MISSING"),
                }

                println!("========== COMPLETE COMMAND FIELDS ==========");
                println!("{:#?}", command.fields);
            }
        }
    }

    println!();
    println!("========== AUDIT SUMMARY ==========");
    println!("TOTAL PAGES: {}", manifest.len());
    println!("TOTAL VARNEW COMMANDS: {total_varnew}");
    println!("STATUSFONTNAME DECLARATIONS: {found}");

    if found == 0 {
        println!("RESULT: No exact VarNew declaration found in the 118 parsed pages.");
    }
}
