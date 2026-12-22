use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::{CommandFieldValue, LiveParser, LsbScript, Param, ParamValue};

const TARGETS: &[u8] = &[0x02, 0x42, 0x85];
const DETAIL_LIMIT: usize = 30;

fn bytes_text(bytes: &[u8]) -> String {
    format!(
        "\"{}\" [hex:{}]",
        String::from_utf8_lossy(bytes).escape_default(),
        bytes
            .iter()
            .map(|b| format!(" {b:02X}"))
            .collect::<String>()
    )
}

fn show_param(p: &Param) -> String {
    let value = match &p.value {
        ParamValue::StringBytes(b) => bytes_text(b),
        ParamValue::Int(n) => format!("Int({n})"),
        ParamValue::Float80(b) => format!(
            "Float80({})",
            b.iter().map(|x| format!("{x:02X}")).collect::<String>()
        ),
        ParamValue::Flag(n) => format!("Flag({n})"),
    };
    format!("type_id={} {}", p.type_id, value)
}

fn inspect_parser(
    parser: &LiveParser,
    file: &str,
    pc: usize,
    command: &str,
    field: &str,
    array_index: Option<usize>,
    counts: &mut BTreeMap<u8, usize>,
    arg_counts: &mut BTreeMap<(u8, usize), usize>,
    printed: &mut BTreeMap<u8, usize>,
) {
    for (expr_index, entry) in parser.entries.iter().enumerate() {
        if entry.type_id != 11 {
            continue;
        }

        let Some(id) = entry.func else {
            continue;
        };
        if !TARGETS.contains(&id) {
            continue;
        }

        *counts.entry(id).or_default() += 1;
        *arg_counts.entry((id, entry.operands.len())).or_default() += 1;

        let n = printed.entry(id).or_default();
        if *n >= DETAIL_LIMIT {
            continue;
        }
        *n += 1;

        let suffix = array_index.map(|i| format!("[{i}]")).unwrap_or_default();

        println!();
        println!("========== FUNCTION 0x{id:02X} SAMPLE #{} ==========", *n);
        println!("FILE       : {file}");
        println!("PC         : {pc}");
        println!("COMMAND    : {command}");
        println!("FIELD      : {field}{suffix}");
        println!("EXPR INDEX : {expr_index}");
        println!("ENTRY NAME : {}", bytes_text(&entry.name));
        println!("ARG COUNT  : {}", entry.operands.len());

        for (i, arg) in entry.operands.iter().enumerate() {
            println!("ARG[{i}]     : {}", show_param(arg));
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let corpus = root.join("testdata").join("lsb");

    let mut files: Vec<PathBuf> = fs::read_dir(&corpus)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lsb")))
        .collect();
    files.sort();

    let mut counts = BTreeMap::<u8, usize>::new();
    let mut arg_counts = BTreeMap::<(u8, usize), usize>::new();
    let mut printed = BTreeMap::<u8, usize>::new();

    for path in &files {
        let data = fs::read(path)?;
        let script = LsbScript::parse(&data)?;
        let commands = script.parse_commands()?;
        let file = path.file_name().and_then(|s| s.to_str()).unwrap_or("?");

        for (pc, command) in commands.iter().enumerate() {
            let header = format!("{:?}", command.header);

            for field in &command.fields {
                match &field.value {
                    CommandFieldValue::LiveParser(parser) => inspect_parser(
                        parser,
                        file,
                        pc,
                        &header,
                        field.name,
                        None,
                        &mut counts,
                        &mut arg_counts,
                        &mut printed,
                    ),
                    CommandFieldValue::LiveParserArray(parsers) => {
                        for (i, parser) in parsers.iter().enumerate() {
                            inspect_parser(
                                parser,
                                file,
                                pc,
                                &header,
                                field.name,
                                Some(i),
                                &mut counts,
                                &mut arg_counts,
                                &mut printed,
                            );
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    println!();
    println!("========== SUMMARY ==========");
    for id in TARGETS {
        println!(
            "FUNCTION 0x{id:02X}: {} calls",
            counts.get(id).copied().unwrap_or(0)
        );
        for ((func, argc), count) in &arg_counts {
            if func == id {
                println!("  ARG COUNT {argc}: {count}");
            }
        }
        println!(
            "  DETAILED SAMPLES PRINTED: {}",
            printed.get(id).copied().unwrap_or(0)
        );
    }

    Ok(())
}
