use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::{CommandFieldValue, LiveParser, LsbScript, ParamValue};

const FUNC_GET_PROP: u8 = 0x02;

const TARGET_IDS: &[i64] = &[0, 50, 79, 80, 81, 90, 91, 97, 138, 141, 161];

const MAX_SAMPLES_PER_ID: usize = 3;

fn get_property_id(parser: &LiveParser) -> Option<i64> {
    for entry in &parser.entries {
        if entry.func != Some(FUNC_GET_PROP) || entry.operands.len() != 2 {
            continue;
        }
        if let ParamValue::Int(id) = entry.operands[1].value {
            if TARGET_IDS.contains(&(id as i64)) {
                return Some(id as i64);
            }
        }
    }
    None
}

fn scan_parser(
    parser: &LiveParser,
    page: &str,
    command_index: usize,
    command_type: &str,
    line_no: u32,
    field_name: &str,
    counts: &mut BTreeMap<i64, usize>,
    _samples: &mut BTreeSet<(String, usize, String, u32, String)>,
) {
    let Some(id) = get_property_id(parser) else {
        return;
    };
    let count = counts.entry(id).or_default();
    if *count >= MAX_SAMPLES_PER_ID {
        return;
    }
    *count += 1;

    println!("\n==================================================");
    println!(
        "property={id} page={page} command=#{command_index} type={command_type} line={line_no} field={field_name}"
    );
    println!("========== COMPLETE LIVEPARSER ==========");
    for (index, entry) in parser.entries.iter().enumerate() {
        println!(
            "entry[{index:>3}] type_id={} name={:?} func={:?} operands={:#?}",
            entry.type_id,
            String::from_utf8_lossy(&entry.name),
            entry.func,
            entry.operands,
        );
    }
}

#[test]
fn dump_getprop_expression_contexts() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let corpus = root.join("testdata").join("lsb");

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

    let mut counts = BTreeMap::<i64, usize>::new();
    let mut samples = BTreeSet::new();

    for path in files {
        let page = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("<unknown>")
            .to_string();

        let data = fs::read(&path).unwrap();
        let script = LsbScript::parse(&data).unwrap();
        let commands = script.parse_commands().unwrap();

        for (command_index, command) in commands.iter().enumerate() {
            for field in &command.fields {
                match &field.value {
                    CommandFieldValue::LiveParser(parser) => {
                        scan_parser(
                            parser,
                            &page,
                            command_index,
                            command.header.command_type.name(),
                            command.header.line_no,
                            field.name,
                            &mut counts,
                            &mut samples,
                        );
                    }
                    CommandFieldValue::LiveParserArray(parsers) => {
                        for (array_index, parser) in parsers.iter().enumerate() {
                            scan_parser(
                                parser,
                                &page,
                                command_index,
                                command.header.command_type.name(),
                                command.header.line_no,
                                &format!("{}[{array_index}]", field.name),
                                &mut counts,
                                &mut samples,
                            );
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    println!("\n========== CONTEXT SAMPLE COUNTS ==========");
    for id in TARGET_IDS {
        println!(
            "property={id:>3} samples={}",
            counts.get(id).copied().unwrap_or(0)
        );
    }
}
