use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::{CommandFieldValue, LsbScript, ParamValue};

const TARGETS: &[(&str, &[u8])] = &[
    (
        "メッセージボックス",
        &[
            131, 129, 131, 98, 131, 90, 129, 91, 131, 87, 131, 123, 131, 98, 131, 78, 131, 88,
        ],
    ),
    (
        "メッセージボックスコントロール",
        &[
            131, 129, 131, 98, 131, 90, 129, 91, 131, 87, 131, 123, 131, 98, 131, 78, 131, 88, 131,
            82, 131, 147, 131, 103, 131, 141, 129, 91, 131, 139,
        ],
    ),
    (
        "メッセージボックス右クリック",
        &[
            131, 129, 131, 98, 131, 90, 129, 91, 131, 87, 131, 123, 131, 98, 131, 78, 131, 88, 137,
            69, 131, 78, 131, 138, 131, 98, 131, 78,
        ],
    ),
];

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn inspect_bytes(
    bytes: &[u8],
    page: &str,
    pc: usize,
    command_type: &str,
    field: &str,
    source: &str,
) {
    for (name, needle) in TARGETS {
        if contains(bytes, needle) {
            println!(
                "MATCH name={name} page={page} PC={pc} type={command_type} field={field} source={source}"
            );
        }
    }
}

fn inspect_parser(
    parser: &lm_wasm_probe::lsb::LiveParser,
    page: &str,
    pc: usize,
    command_type: &str,
    field: &str,
) {
    for (ei, entry) in parser.entries.iter().enumerate() {
        for (pi, param) in entry.operands.iter().enumerate() {
            if let ParamValue::StringBytes(bytes) = &param.value {
                inspect_bytes(
                    bytes,
                    page,
                    pc,
                    command_type,
                    field,
                    &format!("entry[{ei}].param[{pi}]"),
                );
            }
        }
    }
}

#[test]
fn find_messagebox_object_references() {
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

    for path in files {
        let page = path.file_name().unwrap().to_string_lossy().to_string();
        let data = fs::read(&path).unwrap();
        let script = LsbScript::parse(&data).unwrap();
        let commands = script.parse_commands().unwrap();

        for (pc, command) in commands.iter().enumerate() {
            let kind = command.header.command_type.name();

            for field in &command.fields {
                match &field.value {
                    CommandFieldValue::Bytes(bytes) => {
                        inspect_bytes(bytes, &page, pc, kind, field.name, "field-bytes");
                    }
                    CommandFieldValue::LiveParser(parser) => {
                        inspect_parser(parser, &page, pc, kind, field.name);
                    }
                    CommandFieldValue::LiveParserArray(parsers) => {
                        for (i, parser) in parsers.iter().enumerate() {
                            inspect_parser(
                                parser,
                                &page,
                                pc,
                                kind,
                                &format!("{}[{i}]", field.name),
                            );
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}
