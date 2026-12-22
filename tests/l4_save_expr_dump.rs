use lm_wasm_probe::lsb::{CommandFieldValue, LsbScript, OpeDataType, ParamValue};
use serde::Deserialize;
use std::{fs, path::PathBuf};

#[derive(Deserialize)]
struct ManifestEntry {
    extracted_filename: String,
    archive_path: String,
}

fn dec(b: &[u8]) -> String {
    encoding_rs::SHIFT_JIS.decode(b).0.into_owned()
}

fn param(p: &lm_wasm_probe::lsb::Param) -> String {
    match &p.value {
        ParamValue::StringBytes(b) => format!("type={} bytes={:?} text={:?}", p.type_id, b, dec(b)),
        ParamValue::Int(n) => format!("type={} int={n}", p.type_id),
        ParamValue::Float80(b) => format!("type={} float80={:02X?}", p.type_id, b),
        ParamValue::Flag(b) => format!("type={} flag={b}", p.type_id),
    }
}

#[test]
fn dump_save_page_expression_dataflow() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    let wanted = [
        "0049_■セーブ.lsb",
        "0071_セーブ.lsb",
        "0051_■ロード.lsb",
        "0074_ロード.lsb",
    ];

    for item in manifest
        .iter()
        .filter(|x| wanted.contains(&x.extracted_filename.as_str()))
    {
        let path = root.join("testdata/lsb").join(&item.extracted_filename);
        let data = fs::read(path).unwrap();
        let script =
            LsbScript::parse(&data).unwrap_or_else(|e| panic!("{}: {e}", item.archive_path));
        let commands = script.parse_commands().unwrap();

        println!("\n========== PAGE {} ==========", item.extracted_filename);

        for (ordinal, command) in commands.iter().enumerate() {
            let kind = command.header.command_type;

            for field in &command.fields {
                let CommandFieldValue::LiveParser(parser) = &field.value else {
                    continue;
                };

                if field.name != "Calc" {
                    continue;
                }

                println!(
                    "\nCMD #{ordinal} line={} type={}",
                    command.header.line_no,
                    kind.name()
                );

                for (i, entry) in parser.entries.iter().enumerate() {
                    let op = OpeDataType::from_byte(entry.type_id)
                        .map(|v| format!("{v:?}"))
                        .unwrap_or_else(|| format!("UNKNOWN({})", entry.type_id));

                    println!(
                        "  [{i:02}] op={op} name={:?} func={:?} argc={}",
                        dec(&entry.name),
                        entry.func,
                        entry.operands.len()
                    );

                    for (j, p) in entry.operands.iter().enumerate() {
                        println!("       arg{j}: {}", param(p));
                    }
                }
            }

            if matches!(
                kind,
                lm_wasm_probe::lsb::CommandType::GameSave
                    | lm_wasm_probe::lsb::CommandType::GameLoad
            ) {
                println!(
                    "\nCMD #{ordinal} line={} type={} [SAVE/LOAD FIELDS]",
                    command.header.line_no,
                    kind.name()
                );

                for field in &command.fields {
                    match &field.value {
                        CommandFieldValue::Bytes(b) => println!("  {} = {:?}", field.name, dec(b)),
                        CommandFieldValue::U32(n) => println!("  {} = {}", field.name, n),
                        CommandFieldValue::U8(n) => println!("  {} = {}", field.name, n),
                        CommandFieldValue::LiveParser(p) => {
                            println!("  {} = LiveParser({} entries)", field.name, p.entries.len())
                        }
                        CommandFieldValue::LiveParserArray(p) => {
                            println!("  {} = LiveParserArray({})", field.name, p.len())
                        }
                        CommandFieldValue::TpWord(_) => println!("  {} = TpWord", field.name),
                    }
                }
            }
        }
    }
}
