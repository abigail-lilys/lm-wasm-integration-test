use lm_wasm_probe::lsb::{CommandFieldValue, LsbScript};
use serde::Deserialize;
use std::{fs, path::PathBuf};

#[derive(Deserialize)]
struct Entry {
    archive_index: usize,
    archive_path: String,
    extracted_filename: String,
}

#[test]
fn audit_all_page_fields() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest: Vec<Entry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    let mut count = 0usize;

    for page in &manifest {
        let data = fs::read(root.join("testdata/lsb").join(&page.extracted_filename)).unwrap();

        let script = LsbScript::parse(&data).unwrap();
        let commands = script.parse_commands().unwrap();

        for (pc, command) in commands.iter().enumerate() {
            for field in &command.fields {
                if field.name != "Page" {
                    continue;
                }

                count += 1;
                println!(
                    "PAGE FIELD #{count}: index={} page={} pc={} type={:?}",
                    page.archive_index, page.archive_path, pc, command.header.command_type
                );

                match &field.value {
                    CommandFieldValue::Bytes(v) => {
                        println!("  BYTES={:?}", v);
                        println!("  UTF8={}", String::from_utf8_lossy(v));
                    }
                    other => println!("  VALUE={other:#?}"),
                }
            }
        }
    }

    println!("TOTAL PAGE FIELDS: {count}");
}
