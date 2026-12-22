use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::Path;

use lm_wasm_probe::lsb::LsbScript;

fn main() {
    let dir = env::args()
        .nth(1)
        .expect("Usage: inspect_all_lsb <lsb_directory>");

    let dir = Path::new(&dir);

    let mut files = Vec::new();

    for entry in fs::read_dir(dir).expect("Cannot read input directory") {
        let entry = entry.expect("Cannot read directory entry");
        let path = entry.path();

        if path.is_file()
            && path
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.eq_ignore_ascii_case("lsb"))
                .unwrap_or(false)
        {
            files.push(path);
        }
    }

    files.sort();

    println!("========== RUST LSB BATCH TEST ==========");
    println!("Directory: {}", dir.display());
    println!("Files found: {}", files.len());

    let mut success = 0usize;
    let mut failed = 0usize;
    let mut total_commands = 0usize;
    let mut total_bytes = 0usize;

    let mut versions = BTreeMap::<u32, usize>::new();
    let mut command_types = BTreeMap::<String, usize>::new();

    for (index, path) in files.iter().enumerate() {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("<unknown>");

        let data = match fs::read(path) {
            Ok(data) => data,
            Err(error) => {
                failed += 1;
                println!(
                    "[FAIL] {}/{} {}: file read error: {}",
                    index + 1,
                    files.len(),
                    name,
                    error
                );
                continue;
            }
        };

        let script = match LsbScript::parse(&data) {
            Ok(script) => script,
            Err(error) => {
                failed += 1;
                println!(
                    "[FAIL] {}/{} {}: LSB header parse: {:?}",
                    index + 1,
                    files.len(),
                    name,
                    error
                );
                continue;
            }
        };

        let commands = match script.parse_commands() {
            Ok(commands) => commands,
            Err(error) => {
                failed += 1;
                println!(
                    "[FAIL] {}/{} {}: command parse: {:?}",
                    index + 1,
                    files.len(),
                    name,
                    error
                );
                continue;
            }
        };

        let consumed = commands
            .last()
            .map(|command| command.end_offset)
            .unwrap_or(0);

        let remaining = script.command_data.len().saturating_sub(consumed);

        if remaining != 0 || commands.len() != script.commands_count as usize {
            failed += 1;
            println!(
                "[FAIL] {}/{} {}: commands={} expected={} consumed={} data={} remaining={}",
                index + 1,
                files.len(),
                name,
                commands.len(),
                script.commands_count,
                consumed,
                script.command_data.len(),
                remaining
            );
            continue;
        }

        success += 1;
        total_commands += commands.len();
        total_bytes += data.len();

        *versions.entry(script.version).or_insert(0) += 1;

        for command in &commands {
            let type_name = format!("{:?}", command.header.command_type);
            *command_types.entry(type_name).or_insert(0) += 1;
        }

        println!(
            "[OK] {}/{} {} version={} commands={} bytes={} remaining={}",
            index + 1,
            files.len(),
            name,
            script.version,
            commands.len(),
            data.len(),
            remaining
        );
    }

    println!("\n========== BATCH SUMMARY ==========");
    println!("Files found: {}", files.len());
    println!("Successful: {}", success);
    println!("Failed: {}", failed);
    println!("Total commands: {}", total_commands);
    println!("Total file bytes: {}", total_bytes);

    println!("\n========== VERSION DISTRIBUTION ==========");
    for (version, count) in &versions {
        println!("Version {}: {} files", version, count);
    }

    println!("\n========== COMMAND TYPE COVERAGE ==========");
    println!("Distinct command types: {}", command_types.len());

    for (name, count) in &command_types {
        println!("{:<18} {}", name, count);
    }

    println!("\n========== RESULT ==========");
    if failed == 0 && success == files.len() {
        println!("ALL FILES PASSED");
    } else {
        println!("BATCH TEST FAILED");
        std::process::exit(1);
    }
}
