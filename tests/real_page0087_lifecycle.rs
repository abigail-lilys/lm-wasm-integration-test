use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::{CommandFieldValue, LiveParser, LsbScript, ParamValue};

const FUNC_GET_PROP: u8 = 0x02;

fn dump_parser(parser: &LiveParser, field: &str) {
    println!("  FIELD: {field}");

    for (i, entry) in parser.entries.iter().enumerate() {
        println!(
            "    entry[{i}] type={} name={:?} func={:?}",
            entry.type_id,
            String::from_utf8_lossy(&entry.name),
            entry.func,
        );

        for (j, param) in entry.operands.iter().enumerate() {
            println!(
                "      param[{j}] type={} value={:?}",
                param.type_id, param.value
            );
        }

        if entry.func == Some(FUNC_GET_PROP) && entry.operands.len() == 2 {
            let property_id = match &entry.operands[1].value {
                ParamValue::Int(id) => Some(*id),
                _ => None,
            };

            println!(
                "      >>> GETPROP target={:?} property={property_id:?}",
                entry.operands[0].value
            );
        }
    }
}

#[test]
fn inspect_page0087_object_lifecycle() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let corpus = root.join("testdata").join("lsb");

    let path = fs::read_dir(&corpus)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.starts_with("0087_"))
                .unwrap_or(false)
        })
        .expect("0087 page not found");

    println!("PAGE: {}", path.display());

    let data = fs::read(&path).unwrap();
    let script = LsbScript::parse(&data).unwrap();
    let commands = script.parse_commands().unwrap();

    println!("TOTAL COMMANDS: {}", commands.len());

    // PC 83/84 附近，向前后各扩展一段，观察创建与读取顺序。
    let start = 65usize;
    let end = 96usize.min(commands.len());

    for (pc, command) in commands.iter().enumerate().take(end).skip(start) {
        println!("\n==================================================");
        println!(
            "PC={pc} TYPE={} LINE={} OFFSET={}..{}",
            command.header.command_type.name(),
            command.header.line_no,
            command.start_offset,
            command.end_offset,
        );

        for field in &command.fields {
            match &field.value {
                CommandFieldValue::LiveParser(parser) => {
                    dump_parser(parser, field.name);
                }

                CommandFieldValue::LiveParserArray(parsers) => {
                    for (i, parser) in parsers.iter().enumerate() {
                        dump_parser(parser, &format!("{}[{i}]", field.name));
                    }
                }

                other => {
                    println!("  FIELD: {} = {:?}", field.name, other);
                }
            }
        }
    }
}
