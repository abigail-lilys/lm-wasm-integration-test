use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::{Command, CommandFieldValue, LiveParser, LsbScript, ParamValue};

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

fn contains_target(bytes: &[u8]) -> bool {
    TARGETS.iter().any(|(_, needle)| contains(bytes, needle))
}

fn parser_contains(parser: &LiveParser) -> bool {
    parser.entries.iter().any(|entry| {
        entry.operands.iter().any(|param| {
            matches!(
                &param.value,
                ParamValue::StringBytes(bytes) if contains_target(bytes)
            )
        })
    })
}

fn field<'a>(command: &'a Command, name: &str) -> Option<&'a CommandFieldValue> {
    command
        .fields
        .iter()
        .find(|f| f.name == name)
        .map(|f| &f.value)
}

fn bytes_field<'a>(command: &'a Command, name: &str) -> Option<&'a [u8]> {
    match field(command, name)? {
        CommandFieldValue::Bytes(v) => Some(v),
        _ => None,
    }
}

fn parser_field<'a>(command: &'a Command, name: &str) -> Option<&'a LiveParser> {
    match field(command, name)? {
        CommandFieldValue::LiveParser(v) => Some(v),
        _ => None,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn print_parser(label: &str, parser: Option<&LiveParser>) {
    match parser {
        Some(p) => println!("  {label} = {p:#?}"),
        None => println!("  {label} = <missing>"),
    }
}

fn is_0087_page(page: &str) -> bool {
    page.contains("0087_")
}

fn is_0115_page(page: &str) -> bool {
    page.contains("0115_メッセージボックス作成")
}

fn print_call(page: &str, pc: usize, command: &Command) {
    let target = bytes_field(command, "Page").unwrap_or_default();

    println!(
        "\nCALL source={page} PC={pc} target_utf8_lossy={:?}",
        String::from_utf8_lossy(target)
    );
    println!("  Page.hex={}", hex(target));

    for name in ["Label", "Result"] {
        match field(command, name) {
            Some(value) => println!("  {name}={value:#?}"),
            None => println!("  {name}=<missing>"),
        }
    }

    print_parser("Calc", parser_field(command, "Calc"));

    if let Some(CommandFieldValue::LiveParserArray(params)) = field(command, "Params") {
        println!("  Params count={}", params.len());
        for (i, parser) in params.iter().enumerate() {
            print_parser(&format!("Params[{i}]"), Some(parser));
        }
    }
}

#[test]
fn inspect_messagebox_lifecycle() {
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

    let mut pages: Vec<(String, Vec<Command>)> = Vec::new();

    for path in files {
        let page = path.file_name().unwrap().to_string_lossy().to_string();
        let data = fs::read(&path).unwrap();
        let script = LsbScript::parse(&data).unwrap();
        let commands = script.parse_commands().unwrap();
        pages.push((page, commands));
    }

    // 先找直接调用 0087 的页面。
    let mut direct_callers = HashSet::new();

    for (page, commands) in &pages {
        for command in commands {
            if command.header.command_type.name() != "Call" {
                continue;
            }

            let target = bytes_field(command, "Page").unwrap_or_default();

            if contains(target, b"0087_") {
                direct_callers.insert(page.clone());
            }
        }
    }

    println!("========== DIRECT CALLERS OF 0087 ==========");
    if direct_callers.is_empty() {
        println!("No direct caller found by ASCII filename match.");
    }

    for (page, commands) in &pages {
        for (pc, command) in commands.iter().enumerate() {
            if command.header.command_type.name() != "Call" {
                continue;
            }

            let target = bytes_field(command, "Page").unwrap_or_default();

            if contains(target, b"0087_") {
                print_call(page, pc, command);
            }
        }
    }

    // 输出 0087 自身 PC0、PC97，以及直接调用者页面中的 Call。
    println!("\n========== 0087 AND CALLER PAGE CALLS ==========");

    for (page, commands) in &pages {
        for (pc, command) in commands.iter().enumerate() {
            if command.header.command_type.name() != "Call" {
                continue;
            }

            let selected =
                (is_0087_page(page) && (pc == 0 || pc == 97)) || direct_callers.contains(page);

            if selected {
                print_call(page, pc, command);
            }
        }
    }

    // 输出所有指向目标消息框对象的 SetProp。
    println!("\n========== MESSAGEBOX SETPROP ==========");

    for (page, commands) in &pages {
        for (pc, command) in commands.iter().enumerate() {
            if command.header.command_type.name() != "SetProp" {
                continue;
            }

            let obj_name = parser_field(command, "ObjName");

            if !obj_name.map(parser_contains).unwrap_or(false) {
                continue;
            }

            println!(
                "\nSETPROP page={page} PC={pc} \
                 offset={}..{}",
                command.start_offset, command.end_offset
            );

            print_parser("ObjName", obj_name);
            print_parser("ObjProp", parser_field(command, "ObjProp"));
            print_parser("Value", parser_field(command, "Value"));
        }
    }

    // 0115：只输出对象创建、删除命令。
    println!("\n========== 0115 CREATION / DELETE ==========");

    for (page, commands) in &pages {
        if !is_0115_page(page) {
            continue;
        }

        for (pc, command) in commands.iter().enumerate() {
            let kind = command.header.command_type.name();

            if kind == "ObjDel" {
                println!("\nOBJDEL page={page} PC={pc}");
                print_parser("Name", parser_field(command, "Name"));
                continue;
            }

            if !matches!(kind, "BoxNew" | "ImgNew" | "MesNew" | "PrevMenuNew") {
                continue;
            }

            println!("\nCREATE page={page} PC={pc} type={kind}");

            match field(command, "components") {
                Some(CommandFieldValue::LiveParserArray(values)) => {
                    println!("  components count={}", values.len());
                    if let Some(first) = values.first() {
                        print_parser("components[0]", Some(first));
                    }
                }
                other => println!("  components={other:#?}"),
            }
        }
    }

    println!("\n========== AUDIT SUMMARY ==========");
    println!("Direct callers of 0087: {}", direct_callers.len());
    for page in direct_callers {
        println!("  {page}");
    }
    println!("Parsed pages: {}", pages.len());
}
