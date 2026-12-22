use lm_wasm_probe::lsb::{CommandFieldValue, LiveParser, LsbScript, OpeDataType, ParamValue};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    extracted_filename: String,
    archive_path: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn decoded(bytes: &[u8]) -> String {
    encoding_rs::SHIFT_JIS.decode(bytes).0.into_owned()
}

fn param(p: &lm_wasm_probe::lsb::Param) -> String {
    match &p.value {
        ParamValue::StringBytes(b) => {
            format!("str={:?} hex=[{}]", decoded(b), hex(b))
        }
        ParamValue::Int(n) => format!("int={n}"),
        ParamValue::Float80(b) => format!("float80={}", hex(b)),
        ParamValue::Flag(b) => format!("flag={b}"),
    }
}

fn scan_parser(parser: &LiveParser, field: &str, calls: &mut Vec<String>) {
    for entry in &parser.entries {
        if entry.type_id != OpeDataType::Func as u8 {
            continue;
        }

        let Some(id) = entry.func else {
            continue;
        };

        if !matches!(id, 0x89 | 0x9E | 0x1B | 0x86) {
            continue;
        }

        let args = entry
            .operands
            .iter()
            .enumerate()
            .map(|(i, p)| format!("arg{i}={}", param(p)))
            .collect::<Vec<_>>()
            .join(" ; ");

        calls.push(format!(
            "field={field} func=0x{id:02X} name={:?} argc={} {args}",
            decoded(&entry.name),
            entry.operands.len()
        ));
    }
}

fn field_summary(field: &lm_wasm_probe::lsb::CommandField, calls: &mut Vec<String>) -> String {
    match &field.value {
        CommandFieldValue::LiveParser(parser) => {
            scan_parser(parser, field.name, calls);
            format!(
                "{}=<LiveParser entries={}>",
                field.name,
                parser.entries.len()
            )
        }
        CommandFieldValue::LiveParserArray(parsers) => {
            for (i, parser) in parsers.iter().enumerate() {
                scan_parser(parser, &format!("{}[{i}]", field.name), calls);
            }
            format!("{}=<LiveParserArray len={}>", field.name, parsers.len())
        }
        CommandFieldValue::Bytes(b) => {
            format!("{}=bytes({:?}) hex=[{}]", field.name, decoded(b), hex(b))
        }
        CommandFieldValue::U32(n) => {
            format!("{}={n}", field.name)
        }
        CommandFieldValue::U8(n) => {
            format!("{}={n}", field.name)
        }
        CommandFieldValue::TpWord(_) => {
            format!("{}=<TpWord>", field.name)
        }
    }
}

#[test]
fn audit_real_save_flow_commands() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    assert_eq!(manifest.len(), 118);

    let mut total_hits = 0usize;

    for item in &manifest {
        let path = root.join("testdata/lsb").join(&item.extracted_filename);
        let data = fs::read(&path).unwrap();

        let script =
            LsbScript::parse(&data).unwrap_or_else(|e| panic!("{}: {e}", item.archive_path));

        let commands = script
            .parse_commands()
            .unwrap_or_else(|e| panic!("{}: {e}", item.archive_path));

        for (ordinal, command) in commands.iter().enumerate() {
            let mut calls = Vec::new();
            let mut fields = Vec::new();

            for field in &command.fields {
                fields.push(field_summary(field, &mut calls));
            }

            let kind = command.header.command_type;
            let is_save_command = matches!(
                kind,
                lm_wasm_probe::lsb::CommandType::GameSave
                    | lm_wasm_probe::lsb::CommandType::GameLoad
            );

            if !is_save_command && calls.is_empty() {
                continue;
            }

            total_hits += 1;

            println!();
            println!(
                "PAGE={} version={} command#={} line={} type={} offset=0x{:X}..0x{:X}",
                item.extracted_filename,
                script.version,
                ordinal,
                command.header.line_no,
                kind.name(),
                command.start_offset,
                command.end_offset,
            );

            for field in &fields {
                println!("  FIELD {field}");
            }

            for call in &calls {
                println!("  CALL {call}");
            }
        }
    }

    println!();
    println!("SAVE FLOW COMMAND RECORDS={total_hits}");
}
