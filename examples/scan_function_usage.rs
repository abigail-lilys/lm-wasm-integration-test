use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::{CommandFieldValue, LiveParser, LsbScript, Param, ParamValue};

const FUNC_ARRAY_TO_STRING: u8 = 0x1C;

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{:02X}", b))
        .collect::<Vec<_>>()
        .join(" ")
}

fn show_bytes(bytes: &[u8]) -> String {
    format!(
        "\"{}\" [hex: {}]",
        String::from_utf8_lossy(bytes).escape_default(),
        hex(bytes)
    )
}

fn show_param(param: &Param) -> String {
    let value = match &param.value {
        ParamValue::StringBytes(bytes) => show_bytes(bytes),
        ParamValue::Int(n) => format!("Int({n})"),
        ParamValue::Float80(bytes) => format!("Float80({})", hex(bytes)),
        ParamValue::Flag(n) => format!("Flag({n})"),
    };

    format!("type_id={} {}", param.type_id, value)
}

fn scan_parser(
    parser: &LiveParser,
    file_name: &str,
    pc: usize,
    command_header: &str,
    field_name: &str,
    array_index: Option<usize>,
    function_counts: &mut BTreeMap<u8, usize>,
    parser_count: &mut usize,
    entry_count: &mut usize,
    array_to_string_count: &mut usize,
) {
    *parser_count += 1;

    for (expression_index, entry) in parser.entries.iter().enumerate() {
        *entry_count += 1;

        if entry.type_id != 11 {
            continue;
        }

        let Some(function_id) = entry.func else {
            continue;
        };

        *function_counts.entry(function_id).or_insert(0) += 1;

        if function_id != FUNC_ARRAY_TO_STRING {
            continue;
        }

        *array_to_string_count += 1;

        let array_suffix = array_index.map(|i| format!("[{i}]")).unwrap_or_default();

        println!();
        println!(
            "========== ArrayToString #{} ==========",
            array_to_string_count
        );
        println!("FILE       : {file_name}");
        println!("PC         : {pc}");
        println!("COMMAND    : {command_header}");
        println!("FIELD      : {field_name}{array_suffix}");
        println!("EXPR INDEX : {expression_index}");
        println!("ENTRY NAME : {}", show_bytes(&entry.name));
        println!("TYPE ID    : {}", entry.type_id);
        println!("FUNCTION   : 0x{function_id:02X}");
        println!("ARG COUNT  : {}", entry.operands.len());

        for (arg_index, param) in entry.operands.iter().enumerate() {
            println!("ARG[{arg_index}]    : {}", show_param(param));
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let corpus = root.join("testdata").join("lsb");

    let mut files: Vec<PathBuf> = fs::read_dir(&corpus)?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| {
            path.extension()
                .and_then(|s| s.to_str())
                .map(|s| s.eq_ignore_ascii_case("lsb"))
                .unwrap_or(false)
        })
        .collect();

    files.sort();

    let mut function_counts = BTreeMap::<u8, usize>::new();
    let mut parser_count = 0usize;
    let mut entry_count = 0usize;
    let mut array_to_string_count = 0usize;
    let mut command_count = 0usize;

    println!("========== REAL LSB FUNCTION SCAN ==========");
    println!("CORPUS: {}", corpus.display());
    println!("FILES : {}", files.len());

    for path in &files {
        let data = fs::read(path)?;
        let script = LsbScript::parse(&data)?;
        let commands = script.parse_commands()?;
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("<non-utf8 filename>");

        for (pc, command) in commands.iter().enumerate() {
            command_count += 1;
            let command_header = format!("{:?}", command.header);

            for field in &command.fields {
                match &field.value {
                    CommandFieldValue::LiveParser(parser) => {
                        scan_parser(
                            parser,
                            file_name,
                            pc,
                            &command_header,
                            field.name,
                            None,
                            &mut function_counts,
                            &mut parser_count,
                            &mut entry_count,
                            &mut array_to_string_count,
                        );
                    }
                    CommandFieldValue::LiveParserArray(parsers) => {
                        for (array_index, parser) in parsers.iter().enumerate() {
                            scan_parser(
                                parser,
                                file_name,
                                pc,
                                &command_header,
                                field.name,
                                Some(array_index),
                                &mut function_counts,
                                &mut parser_count,
                                &mut entry_count,
                                &mut array_to_string_count,
                            );
                        }
                    }
                    CommandFieldValue::Bytes(_)
                    | CommandFieldValue::U32(_)
                    | CommandFieldValue::U8(_)
                    | CommandFieldValue::TpWord(_) => {}
                }
            }
        }
    }

    println!();
    println!("========== SCAN SUMMARY ==========");
    println!("FILES                  : {}", files.len());
    println!("COMMANDS               : {command_count}");
    println!("LIVE PARSERS           : {parser_count}");
    println!("EXPRESSION ENTRIES     : {entry_count}");
    println!("DISTINCT FUNCTION IDS  : {}", function_counts.len());
    println!("ARRAY_TO_STRING (0x1C) : {array_to_string_count}");

    println!();
    println!("========== FUNCTION ID HISTOGRAM ==========");
    for (function_id, count) in &function_counts {
        println!("0x{function_id:02X} : {count}");
    }

    if array_to_string_count == 0 {
        println!();
        println!("RESULT: No ArrayToString (0x1C) entries found in scanned LiveParser fields.");
    }

    Ok(())
}
