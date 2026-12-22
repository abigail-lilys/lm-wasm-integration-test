use lm_wasm_probe::lsb::{CommandFieldValue, LsbScript};
use std::fs;

fn main() {
    let path = "testdata/lsb/0057_■関数.lsb";
    let data = fs::read(path).unwrap();
    let script = LsbScript::parse(&data).unwrap();
    let commands = script.parse_commands().unwrap();
    let command = &commands[18];

    println!("COMMAND TYPE: {:?}", command.header.command_type);

    for field in &command.fields {
        println!("FIELD {}: {:#?}", field.name, field.value);

        if let CommandFieldValue::LiveParser(parser) = &field.value {
            for (i, entry) in parser.entries.iter().enumerate() {
                println!("ENTRY[{i}]: {entry:#?}");
            }
        }
    }
}
