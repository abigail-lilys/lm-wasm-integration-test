use lm_wasm_probe::lsb::{CommandFieldValue, CommandType, LsbScript};
use serde::Deserialize;
use std::fs;

#[derive(Deserialize)]
struct Entry {
    archive_index: usize,
    #[serde(alias = "archive_path")]
    path: String,
    #[serde(alias = "extracted_filename")]
    file: String,
}

#[test]
fn audit_real_loop_distribution() {
    let manifest: Vec<Entry> =
        serde_json::from_slice(&fs::read("testdata/lsb_manifest.json").unwrap()).unwrap();

    let targets = [
        CommandType::If,
        CommandType::Elseif,
        CommandType::Else,
        CommandType::WhileInit,
        CommandType::While,
        CommandType::WhileLoop,
        CommandType::Break,
        CommandType::Continue,
    ];

    let mut counts = [0usize; 8];

    for entry in &manifest {
        let path = format!("testdata/lsb/{}", entry.file);
        let data = fs::read(&path).unwrap();
        let script = LsbScript::parse(&data).unwrap();
        let commands = script.parse_commands().unwrap();

        for (pc, command) in commands.iter().enumerate() {
            let Some(index) = targets
                .iter()
                .position(|t| *t == command.header.command_type)
            else {
                continue;
            };

            counts[index] += 1;

            println!(
                "archive={} page={} pc={} type={:?} fields={:?}",
                entry.archive_index,
                entry.path,
                pc,
                command.header.command_type,
                command
                    .fields
                    .iter()
                    .map(|f| {
                        let value = match &f.value {
                            CommandFieldValue::U32(v) => format!("U32({v})"),
                            CommandFieldValue::U8(v) => format!("U8({v})"),
                            CommandFieldValue::Bytes(v) => format!("Bytes({:?})", v),
                            CommandFieldValue::LiveParser(v) => {
                                format!("LP(entries={})", v.entries.len())
                            }
                            CommandFieldValue::LiveParserArray(v) => {
                                format!("LPArray(len={})", v.len())
                            }
                            CommandFieldValue::TpWord(_) => "TpWord".to_string(),
                        };
                        (f.name, value)
                    })
                    .collect::<Vec<_>>()
            );
        }
    }

    println!("========== SUMMARY ==========");
    for (command, count) in targets.iter().zip(counts) {
        println!("{:?}: {}", command, count);
    }
}
