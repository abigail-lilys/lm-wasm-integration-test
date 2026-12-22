use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::{
    Command, CommandFieldValue, LiveParser, LsbScript, OpeDataType, ParamValue,
};

const TARGETS: &[&str] = &[
    "0005_000002A1.lsb",
    "0006_000002C3.lsb",
    "0007_00000397.lsb",
    "0050_■リセット.lsb",
    "0077_終了選択時.lsb",
];

fn cp932(bytes: &[u8]) -> String {
    encoding_rs::SHIFT_JIS
        .decode_without_bom_handling(bytes)
        .0
        .into_owned()
}

fn dump_parser(label: &str, parser: &LiveParser) {
    println!("  [{label}] entries={}", parser.entries.len());

    for (i, e) in parser.entries.iter().enumerate() {
        let kind = OpeDataType::from_byte(e.type_id);
        println!(
            "    #{i} type={kind:?} raw={} name={:?} func={:?} operands={:?}",
            e.type_id,
            cp932(&e.name),
            e.func,
            e.operands
                .iter()
                .map(|p| {
                    let value = match &p.value {
                        ParamValue::StringBytes(b) => {
                            format!("{:?} hex={:02X?}", cp932(b), b)
                        }
                        ParamValue::Int(v) => format!("{v}"),
                        ParamValue::Float80(b) => format!("Float80({:02X?})", b),
                        ParamValue::Flag(v) => format!("Flag({v})"),
                    };
                    format!("type{}:{value}", p.type_id)
                })
                .collect::<Vec<_>>()
        );
    }

    println!("  [{label}] FULL={parser:#?}");
}

fn dump_command(page: &str, pc: usize, command: &Command) {
    println!(
        "\n--- PAGE={page} PC={pc} type={:?} offset=0x{:X} ---",
        command.header.command_type, command.start_offset
    );

    for field in &command.fields {
        match &field.value {
            CommandFieldValue::LiveParser(parser) => {
                dump_parser(field.name, parser);
            }
            CommandFieldValue::LiveParserArray(parsers) => {
                println!("  {} = parser array len={}", field.name, parsers.len());
            }
            CommandFieldValue::Bytes(b) => {
                println!("  {} = bytes {:?} hex={:02X?}", field.name, cp932(b), b);
            }
            CommandFieldValue::U32(v) => println!("  {} = {v}", field.name),
            CommandFieldValue::U8(v) => println!("  {} = {v}", field.name),
            CommandFieldValue::TpWord(v) => println!("  {} = {v:?}", field.name),
        }
    }
}

#[test]
fn dump_db_delete_table_calc_context() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let dir = root.join("testdata/lsb");

    for filename in TARGETS {
        let path = dir.join(filename);
        if !path.exists() {
            continue;
        }

        let data = fs::read(&path).unwrap();
        let script = LsbScript::parse(&data).unwrap();
        let commands = script.parse_commands().unwrap();

        println!(
            "\n\n========== SCRIPT {filename} commands={} ==========",
            commands.len()
        );

        let mut targets = Vec::new();

        for (pc, command) in commands.iter().enumerate() {
            for field in &command.fields {
                if let CommandFieldValue::LiveParser(parser) = &field.value {
                    for (index, entry) in parser.entries.iter().enumerate() {
                        if entry.func == Some(0x75) {
                            targets.push((pc, field.name, index));
                        }
                    }
                }
            }
        }

        println!("DBDeleteTable occurrences={}", targets.len());

        for (pc, field_name, entry_index) in targets {
            println!(
                "\n\n######## DBDeleteTable PC={pc} field={field_name} entry={entry_index} ########"
            );

            let command = &commands[pc];
            dump_command(filename, pc, command);

            if let Some(CommandFieldValue::LiveParser(parser)) = command
                .fields
                .iter()
                .find(|f| f.name == field_name)
                .map(|f| &f.value)
            {
                println!("\n  ===== SAME CALC EXPRESSION: preceding entries =====");
                for i in 0..entry_index {
                    let e = &parser.entries[i];
                    println!(
                        "  BEFORE #{i}: type={:?} name={:?} func={:?} operands={:?}",
                        OpeDataType::from_byte(e.type_id),
                        cp932(&e.name),
                        e.func,
                        e.operands
                    );
                }
                println!("  ===== TARGET ENTRY =====");
                println!("{:#?}", parser.entries[entry_index]);
                println!("  ===== FOLLOWING ENTRIES =====");
                for i in (entry_index + 1)..parser.entries.len() {
                    println!("  AFTER #{i}: {:#?}", parser.entries[i]);
                }
            }

            println!("\n  ===== NEIGHBOR COMMAND SUMMARIES =====");
            let start = pc.saturating_sub(2);
            let end = (pc + 2).min(commands.len().saturating_sub(1));

            for neighbor_pc in start..=end {
                if neighbor_pc == pc {
                    continue;
                }
                let neighbor = &commands[neighbor_pc];
                println!(
                    "  PC={neighbor_pc} type={:?} offset=0x{:X} fields={:?}",
                    neighbor.header.command_type,
                    neighbor.start_offset,
                    neighbor.fields.iter().map(|f| f.name).collect::<Vec<_>>()
                );

                for field in &neighbor.fields {
                    if let CommandFieldValue::LiveParser(parser) = &field.value {
                        dump_parser(&format!("neighbor PC={neighbor_pc} {}", field.name), parser);
                    }
                }
            }
        }
    }
}
