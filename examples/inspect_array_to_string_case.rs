use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::{CommandFieldValue, LsbScript};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let corpus = root.join("testdata").join("lsb");

    let path = fs::read_dir(&corpus)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| {
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            name.contains("0092_") && name.contains("イベント")
        })
        .expect("0092_イベント.lsb not found");

    println!("FILE: {}", path.display());

    let data = fs::read(&path)?;
    let script = LsbScript::parse(&data)?;
    let commands = script.parse_commands()?;

    let pc = 889usize;
    let command = commands.get(pc).expect("PC 889 not found");

    println!("PC: {pc}");
    println!("COMMAND HEADER: {:#?}", command.header);

    for field in &command.fields {
        println!("\nFIELD: {}", field.name);

        match &field.value {
            CommandFieldValue::LiveParser(parser) => {
                for (i, entry) in parser.entries.iter().enumerate() {
                    println!("EXPR INDEX {i}: {entry:#?}");
                }
            }
            CommandFieldValue::LiveParserArray(parsers) => {
                for (array_index, parser) in parsers.iter().enumerate() {
                    println!("PARSER ARRAY [{array_index}]");
                    for (i, entry) in parser.entries.iter().enumerate() {
                        println!("EXPR INDEX {i}: {entry:#?}");
                    }
                }
            }
            other => println!("{other:#?}"),
        }
    }

    Ok(())
}
