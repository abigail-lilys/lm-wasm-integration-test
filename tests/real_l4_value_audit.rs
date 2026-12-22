use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::{CommandField, CommandFieldValue, CommandType, LsbScript};
use lm_wasm_probe::vm_eval::{evaluate, EvalContext};

fn parser_of<'a>(
    fields: &'a [CommandField],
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

fn record(counts: &mut BTreeMap<String, usize>, key: String) {
    *counts.entry(key).or_default() += 1;
}

fn audit_field(
    counts: &mut BTreeMap<String, usize>,
    parser: Option<&lm_wasm_probe::lsb::LiveParser>,
) {
    let Some(parser) = parser else {
        record(counts, "<MISSING>".to_string());
        return;
    };

    // 每个字段独立上下文，符合 LiveEvaluator 每次 evaluate
    // 都重置 ____* 临时变量的实际行为。
    let mut context = EvalContext::new();

    match evaluate(parser, &mut context) {
        Ok(value) => record(counts, format!("OK {:?}", value)),
        Err(error) => record(counts, format!("ERR {}", error)),
    }
}

#[test]
fn audit_real_l4_evaluated_values() {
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

    let motion_fields = [
        "Name", "ObjName", "ObjProp", "Value", "Time", "MoveType", "Paused",
    ];
    let wait_fields = ["Calc", "Time", "StopEvent"];

    let mut motion_counts = BTreeMap::<String, BTreeMap<String, usize>>::new();
    let mut wait_counts = BTreeMap::<String, BTreeMap<String, usize>>::new();

    let mut motion_total = 0usize;
    let mut wait_total = 0usize;

    for path in files {
        let script = LsbScript::parse(&fs::read(&path).unwrap()).unwrap();
        let commands = script.parse_commands().unwrap();

        for command in &commands {
            match command.header.command_type {
                CommandType::PropMotion => {
                    motion_total += 1;
                    for field in motion_fields {
                        audit_field(
                            motion_counts.entry(field.to_string()).or_default(),
                            parser_of(&command.fields, field),
                        );
                    }
                }
                CommandType::Wait => {
                    wait_total += 1;
                    for field in wait_fields {
                        audit_field(
                            wait_counts.entry(field.to_string()).or_default(),
                            parser_of(&command.fields, field),
                        );
                    }
                }
                _ => {}
            }
        }
    }

    println!("\n========== TOTALS ==========");
    println!("PropMotion={motion_total}");
    println!("Wait={wait_total}");

    println!("\n========== MOTION EVALUATED VALUES ==========");
    for (field, counts) in &motion_counts {
        println!("\n[{field}]");
        for (value, count) in counts {
            println!("{count:4} x {value}");
        }
    }

    println!("\n========== WAIT EVALUATED VALUES ==========");
    for (field, counts) in &wait_counts {
        println!("\n[{field}]");
        for (value, count) in counts {
            println!("{count:4} x {value}");
        }
    }
}
