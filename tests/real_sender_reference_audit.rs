use lm_wasm_probe::lsb::{CommandFieldValue, LsbScript};
use serde::Deserialize;
use std::{fs, path::PathBuf};

#[derive(Deserialize)]
struct Entry {
    archive_index: usize,
    archive_path: String,
    extracted_filename: String,
}

fn scan_lp(
    lp: &lm_wasm_probe::lsb::LiveParser,
    found: &mut Vec<String>,
    page: &str,
    pc: usize,
    field: &str,
) {
    for (i, entry) in lp.entries.iter().enumerate() {
        if entry.name == b"@Sender"
            || entry.operands.iter().any(|p| {
                matches!(
                    &p.value,
                    lm_wasm_probe::lsb::ParamValue::StringBytes(v)
                    if v == b"@Sender"
                )
            })
        {
            found.push(format!(
                "{page} PC={pc} field={field} entry={i} name={} operands={:?}",
                String::from_utf8_lossy(&entry.name),
                entry.operands
            ));
        }
    }
}

#[test]
fn audit_sender_references() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest: Vec<Entry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    let mut found = Vec::new();

    for page in &manifest {
        let data = fs::read(root.join("testdata/lsb").join(&page.extracted_filename)).unwrap();

        let script = LsbScript::parse(&data).unwrap();

        for (pc, command) in script.parse_commands().unwrap().iter().enumerate() {
            for field in &command.fields {
                if let CommandFieldValue::LiveParser(lp) = &field.value {
                    scan_lp(lp, &mut found, &page.archive_path, pc, &field.name);
                }
                if let CommandFieldValue::LiveParserArray(items) = &field.value {
                    for (i, lp) in items.iter().enumerate() {
                        scan_lp(
                            lp,
                            &mut found,
                            &page.archive_path,
                            pc,
                            &format!("{}[{i}]", field.name),
                        );
                    }
                }
            }
        }
    }

    println!("TOTAL @Sender REFERENCES: {}", found.len());
    for item in found {
        println!("{item}");
    }
}
