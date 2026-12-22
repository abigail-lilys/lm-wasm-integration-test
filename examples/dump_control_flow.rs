use lm_wasm_probe::lsb::{CommandType, LsbScript};
use std::{fs, path::PathBuf};

fn is_control_flow(t: &CommandType) -> bool {
    matches!(
        t,
        CommandType::Label
            | CommandType::Jump
            | CommandType::If
            | CommandType::Elseif
            | CommandType::Else
            | CommandType::While
            | CommandType::WhileInit
            | CommandType::WhileLoop
            | CommandType::Break
            | CommandType::Continue
            | CommandType::Call
            | CommandType::CallHist
    )
}

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join("lsb");

    let mut files: Vec<PathBuf> = fs::read_dir(&root)
        .expect("read testdata/lsb")
        .map(|e| e.expect("directory entry").path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("lsb"))
        .collect();

    files.sort();

    let mut seen: Vec<(String, usize)> = Vec::new();
    let mut total = 0usize;

    println!("========== CONTROL FLOW COMMAND SAMPLES ==========");

    for path in files {
        let data = fs::read(&path).expect("read LSB");
        let script = LsbScript::parse(&data).expect("parse LSB");
        let commands = script.parse_commands().expect("parse commands");

        let filename = path.file_name().and_then(|s| s.to_str()).unwrap_or("?");

        for (index, command) in commands.iter().enumerate() {
            let ty = &command.header.command_type;

            if !is_control_flow(ty) {
                continue;
            }

            total += 1;

            let type_name = format!("{:?}", ty);
            let entry = seen.iter_mut().find(|(name, _)| name == &type_name);

            let count = match entry {
                Some((_, count)) => {
                    *count += 1;
                    *count
                }
                None => {
                    seen.push((type_name.clone(), 1));
                    1
                }
            };

            // 每种命令最多输出 12 个样本，避免日志过长。
            if count > 12 {
                continue;
            }

            println!();
            println!("==================================================");
            println!(
                "FILE={} COMMAND={} TYPE={} SAMPLE={}",
                filename, index, type_name, count
            );
            println!(
                "HEADER: indent={} line={} mute={} not_update={}",
                command.header.indent,
                command.header.line_no,
                command.header.mute,
                command.header.not_update
            );
            println!("OFFSET: {}..{}", command.start_offset, command.end_offset);
            println!("FIELDS:");
            println!("{:#?}", command.fields);
        }
    }

    println!();
    println!("========== TYPE COUNTS ==========");
    for (name, count) in &seen {
        println!("{:<16} {}", name, count);
    }
    println!("Total control-flow commands: {}", total);
}
