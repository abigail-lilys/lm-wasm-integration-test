use std::env;
use std::fs;

use lm_wasm_probe::lsb::LsbScript;

fn main() {
    let path = env::args()
        .nth(1)
        .expect("usage: inspect_commands <file.lsb>");

    let data = fs::read(&path).expect("failed to read LSB");
    println!("========== LSB COMMAND TEST ==========");
    println!("File: {}", path);
    println!("File size: {}", data.len());

    let script = LsbScript::parse(&data).expect("LSB header parse failed");

    println!("Version: {}", script.version);
    println!("Flags: {}", script.flags);
    println!("Command parameter rows: {}", script.command_count);
    println!("Parameter row bytes: {}", script.param_stream_size);
    println!("Commands count: {}", script.commands_count);
    println!("Command data size: {}", script.command_data.len());

    match script.parse_commands() {
        Ok(commands) => {
            println!();
            println!("========== PARSE SUCCESS ==========");
            println!("Parsed commands: {}", commands.len());

            let consumed = commands.last().map(|c| c.end_offset).unwrap_or(0);

            println!("Consumed bytes: {}", consumed);
            println!("Remaining bytes: {}", script.command_data.len() - consumed);

            println!();
            println!("========== FIRST 20 COMMANDS ==========");

            for (i, command) in commands.iter().take(20).enumerate() {
                println!(
                    "#{:04} type={:?} indent={} line={} offset={:#X}..{:#X} fields={}",
                    i,
                    command.header.command_type,
                    command.header.indent,
                    command.header.line_no,
                    command.start_offset,
                    command.end_offset,
                    command.fields.len(),
                );

                for field in &command.fields {
                    println!("      field: {}", field.name);
                }
            }

            println!();
            println!("========== COMMAND TYPE COUNTS ==========");

            let mut counts = [0usize; 64];

            for command in &commands {
                counts[command.header.type_id as usize] += 1;
            }

            for (id, count) in counts.iter().enumerate() {
                if *count != 0 {
                    println!("0x{:02X}: {}", id, count);
                }
            }
        }

        Err(error) => {
            println!();
            println!("========== PARSE FAILED ==========");
            println!("{}", error);
            std::process::exit(1);
        }
    }
}
