use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::{CommandType, LsbScript};

fn inspect(file: &str, ranges: &[(usize, usize)]) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("testdata/lsb")
        .join(file);

    let data = fs::read(&path).unwrap();
    let script = LsbScript::parse(&data).unwrap();
    let commands = script.parse_commands().unwrap();

    println!("\n========== {} ==========", file);

    for (pc, command) in commands.iter().enumerate() {
        if !ranges.iter().any(|(a, b)| *a <= pc && pc <= *b) {
            continue;
        }

        println!(
            "\nPC={} LINE={} TYPE={:?}",
            pc, command.header.line_no, command.header.command_type
        );

        match command.header.command_type {
            CommandType::PropMotion
            | CommandType::Wait
            | CommandType::Calc
            | CommandType::If
            | CommandType::Timer
            | CommandType::Jump
            | CommandType::Label => {
                for field in &command.fields {
                    println!("  {} = {:?}", field.name, field.value);
                }
            }
            _ => {
                println!("  fields={}", command.fields.len());
            }
        }
    }
}

#[test]
fn inspect_real_motion_neighbors() {
    inspect("0005_000002A1.lsb", &[(396, 474), (2260, 2330)]);

    inspect("0004_0000012E.lsb", &[(8, 40), (62, 105)]);
}
