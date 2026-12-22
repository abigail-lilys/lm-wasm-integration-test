use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::{CommandFieldValue, CommandType, LsbScript};

fn parser_of<'a>(
    fields: &'a [lm_wasm_probe::lsb::CommandField],
    name: &str,
) -> Option<&'a lm_wasm_probe::lsb::LiveParser> {
    fields.iter().find_map(|f| {
        if f.name != name {
            return None;
        }
        match &f.value {
            CommandFieldValue::LiveParser(p) => Some(p),
            _ => None,
        }
    })
}

fn parser_shape(p: &lm_wasm_probe::lsb::LiveParser) -> String {
    let entries = p
        .entries
        .iter()
        .map(|e| {
            format!(
                "{}:{}:{:?}",
                e.type_id,
                String::from_utf8_lossy(&e.name),
                e.func
            )
        })
        .collect::<Vec<_>>();
    format!("len={} [{}]", entries.len(), entries.join(", "))
}

#[test]
fn audit_real_l4_motion_and_wait_fields() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let corpus = root.join("testdata/lsb");

    let mut files: Vec<_> = fs::read_dir(&corpus)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case("lsb"))
                    .unwrap_or(false)
        })
        .collect();
    files.sort();

    let mut motion_total = 0usize;
    let mut wait_total = 0usize;
    let mut motion_shapes = BTreeMap::<(String, String), usize>::new();
    let mut wait_shapes = BTreeMap::<(String, String), usize>::new();
    let mut motion_samples = BTreeMap::<String, usize>::new();
    let mut wait_samples = 0usize;

    for path in files {
        let page = path.file_name().unwrap().to_string_lossy().to_string();
        let script = LsbScript::parse(&fs::read(&path).unwrap()).unwrap();
        let commands = script.parse_commands().unwrap();

        for (pc, command) in commands.iter().enumerate() {
            match command.header.command_type {
                CommandType::PropMotion => {
                    motion_total += 1;

                    for field in [
                        "Name", "ObjName", "ObjProp", "Value", "Time", "MoveType", "Paused",
                    ] {
                        if let Some(p) = parser_of(&command.fields, field) {
                            *motion_shapes
                                .entry((field.to_string(), parser_shape(p)))
                                .or_default() += 1;

                            let n = motion_samples.entry(field.to_string()).or_default();
                            if *n < 3 {
                                *n += 1;
                                println!(
                                    "\n[MOTION] page={} pc={} field={} {}",
                                    page,
                                    pc,
                                    field,
                                    parser_shape(p)
                                );
                                println!("{:#?}", p.entries);
                            }
                        }
                    }
                }
                CommandType::Wait => {
                    wait_total += 1;

                    for field in ["Calc", "Time", "StopEvent"] {
                        if let Some(p) = parser_of(&command.fields, field) {
                            *wait_shapes
                                .entry((field.to_string(), parser_shape(p)))
                                .or_default() += 1;

                            if wait_samples < 8 {
                                println!(
                                    "\n[WAIT] page={} pc={} field={} {}",
                                    page,
                                    pc,
                                    field,
                                    parser_shape(p)
                                );
                                println!("{:#?}", p.entries);
                            }
                        }
                    }

                    if wait_samples < 8 {
                        wait_samples += 1;
                    }
                }
                _ => {}
            }
        }
    }

    println!("\n========== TOTALS ==========");
    println!("PropMotion={motion_total}");
    println!("Wait={wait_total}");

    println!("\n========== PROP MOTION FIELD SHAPES ==========");
    for ((field, shape), count) in motion_shapes {
        println!("{field}: count={count} {shape}");
    }

    println!("\n========== WAIT FIELD SHAPES ==========");
    for ((field, shape), count) in wait_shapes {
        println!("{field}: count={count} {shape}");
    }
}
