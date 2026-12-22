use lm_wasm_probe::lsb::{CommandFieldValue, CommandType, LsbScript};
use std::{collections::BTreeMap, fs, path::PathBuf};

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join("lsb");

    let mut files: Vec<_> = fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("lsb"))
        .collect();
    files.sort();

    let mut targets = BTreeMap::<u32, usize>::new();
    let mut pages = BTreeMap::<Vec<u8>, usize>::new();
    let mut missing = 0usize;
    let mut total = 0usize;

    for path in files {
        let data = fs::read(path).unwrap();
        let script = LsbScript::parse(&data).unwrap();
        let commands = script.parse_commands().unwrap();

        for command in commands {
            if command.header.command_type != CommandType::Jump {
                continue;
            }

            total += 1;
            let mut found_label = false;

            for field in &command.fields {
                match (field.name, &field.value) {
                    ("Label", CommandFieldValue::U32(value)) => {
                        *targets.entry(*value).or_default() += 1;
                        found_label = true;
                    }
                    ("Page", CommandFieldValue::Bytes(value)) => {
                        *pages.entry(value.clone()).or_default() += 1;
                    }
                    _ => {}
                }
            }

            if !found_label {
                missing += 1;
            }
        }
    }

    println!("Jump commands: {}", total);
    println!("Missing U32 Label: {}", missing);
    println!("Distinct Label values: {}", targets.len());

    println!("\n========== FIRST 80 TARGET VALUES ==========");
    for (value, count) in targets.iter().take(80) {
        println!("{:>10} : {}", value, count);
    }

    println!("\n========== TARGET RANGE ==========");
    if let (Some(min), Some(max)) = (targets.keys().next(), targets.keys().next_back()) {
        println!("min={} max={}", min, max);
    }

    println!("\nDistinct Page values: {}", pages.len());
    for (page, count) in pages.iter().take(20) {
        println!("{:?} : {}", String::from_utf8_lossy(page), count);
    }
}
