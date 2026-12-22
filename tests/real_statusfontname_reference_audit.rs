use lm_wasm_probe::lsb::LsbScript;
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
fn audit_all_statusfontname_references() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    let target = "StatusFontName";
    let mut hits = 0usize;
    let mut command_count = 0usize;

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
            command_count += 1;

            let dump = format!("{:#?}", command.fields);

            if dump.contains(target) {
                hits += 1;

                println!();
                println!("========== REFERENCE #{hits} ==========");
                println!("ARCHIVE INDEX: {}", entry.archive_index);
                println!("PAGE: {}", entry.archive_path);
                println!("FILE: {}", entry.extracted_filename);
                println!("PC: {pc}");
                println!("COMMAND: {:?}", command.header.command_type);
                println!("========== COMPLETE FIELDS ==========");
                println!("{dump}");
            }
        }
    }

    println!();
    println!("========== AUDIT SUMMARY ==========");
    println!("TOTAL PAGES: {}", manifest.len());
    println!("TOTAL COMMANDS: {command_count}");
    println!("STATUSFONTNAME REFERENCES: {hits}");
}
