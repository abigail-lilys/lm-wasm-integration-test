use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::{CommandField, CommandFieldValue, CommandType, LiveParser, LsbScript};
use lm_wasm_probe::vm_eval::{evaluate, EvalContext};

fn parser_of<'a>(fields: &'a [CommandField], name: &str) -> Option<&'a LiveParser> {
    fields.iter().find_map(|field| {
        if field.name != name {
            return None;
        }
        match &field.value {
            CommandFieldValue::LiveParser(parser) => Some(parser),
            _ => None,
        }
    })
}

fn eval_field(parser: Option<&LiveParser>) -> String {
    let Some(parser) = parser else {
        return "<MISSING>".to_string();
    };

    let mut context = EvalContext::new();

    match evaluate(parser, &mut context) {
        Ok(value) => format!("OK {:?}", value),
        Err(error) => format!("ERR {}", error),
    }
}

fn bool_class(value: &str) -> String {
    if value == "OK Bool(true)" {
        "TRUE".to_string()
    } else if value == "OK Bool(false)" {
        "FALSE".to_string()
    } else {
        "ERROR".to_string()
    }
}

fn time_class(value: &str) -> String {
    if let Some(raw) = value.strip_prefix("OK Int(") {
        if let Some(raw) = raw.strip_suffix(')') {
            if let Ok(number) = raw.parse::<i64>() {
                return if number == 0 {
                    "ZERO".to_string()
                } else if number > 0 {
                    "POSITIVE".to_string()
                } else {
                    "NEGATIVE".to_string()
                };
            }
        }
    }
    "ERROR".to_string()
}

fn short_command(commands: &[lm_wasm_probe::lsb::Command], index: usize) -> String {
    commands
        .get(index)
        .map(|command| format!("{:?}", command.header.command_type))
        .unwrap_or_else(|| "<END>".to_string())
}

#[test]
fn audit_real_l4_wait_matrix() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let corpus = root.join("testdata/lsb");

    let mut files: Vec<_> = fs::read_dir(&corpus)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .map(|ext| ext.eq_ignore_ascii_case("lsb"))
                    .unwrap_or(false)
        })
        .collect();
    files.sort();

    let mut matrix = BTreeMap::<(String, String, String), usize>::new();
    let mut stop_event_counts = BTreeMap::<String, usize>::new();
    let mut samples = BTreeMap::<(String, String, String), Vec<String>>::new();

    let mut total_wait = 0usize;
    let mut nearby_motion_waits = 0usize;
    let mut calc_errors = 0usize;
    let mut time_errors = 0usize;
    let mut stop_errors = 0usize;

    for path in files {
        let page = path.file_name().unwrap().to_string_lossy().to_string();
        let script = LsbScript::parse(&fs::read(&path).unwrap()).unwrap();
        let commands = script.parse_commands().unwrap();

        for (pc, command) in commands.iter().enumerate() {
            if command.header.command_type != CommandType::Wait {
                continue;
            }

            total_wait += 1;

            let calc = eval_field(parser_of(&command.fields, "Calc"));
            let time = eval_field(parser_of(&command.fields, "Time"));
            let stop = eval_field(parser_of(&command.fields, "StopEvent"));

            let calc_kind = bool_class(&calc);
            let time_kind = time_class(&time);
            let stop_kind = if stop == "OK Bool(true)" {
                "TRUE"
            } else if stop == "OK Bool(false)" {
                "FALSE"
            } else {
                "ERROR"
            };

            if calc_kind == "ERROR" {
                calc_errors += 1;
            }
            if time_kind == "ERROR" {
                time_errors += 1;
            }
            if stop_kind == "ERROR" {
                stop_errors += 1;
            }

            *stop_event_counts.entry(stop_kind.to_string()).or_default() += 1;

            let key = (calc_kind.clone(), time_kind.clone(), stop_kind.to_string());
            *matrix.entry(key.clone()).or_default() += 1;

            // 统计 Wait 前后 8 条指令范围内是否出现 PropMotion。
            let start = pc.saturating_sub(8);
            let end = (pc + 9).min(commands.len());
            let nearby_motion: Vec<usize> = (start..end)
                .filter(|&i| commands[i].header.command_type == CommandType::PropMotion)
                .collect();

            if !nearby_motion.is_empty() {
                nearby_motion_waits += 1;
            }

            let sample_list = samples.entry(key).or_default();
            if sample_list.len() < 8 {
                let before = if pc > 0 {
                    short_command(&commands, pc - 1)
                } else {
                    "<START>".to_string()
                };
                let after = short_command(&commands, pc + 1);

                let motion_desc = if nearby_motion.is_empty() {
                    "none".to_string()
                } else {
                    nearby_motion
                        .iter()
                        .map(|index| index.to_string())
                        .collect::<Vec<_>>()
                        .join(",")
                };

                sample_list.push(format!(
                    "{}@{} prev={} next={} nearby_motion_pc=[{}]\n      Calc={}\n      Time={}\n      StopEvent={}",
                    page,
                    pc,
                    before,
                    after,
                    motion_desc,
                    calc,
                    time,
                    stop,
                ));
            }
        }
    }

    println!("\n========== WAIT MATRIX TOTALS ==========");
    println!("Wait={}", total_wait);
    println!(
        "Wait with nearby PropMotion (±8 commands)={}",
        nearby_motion_waits
    );
    println!("Calc evaluation errors={}", calc_errors);
    println!("Time evaluation errors={}", time_errors);
    println!("StopEvent evaluation errors={}", stop_errors);

    println!("\n========== CALC x TIME x STOPEVENT ==========");
    for ((calc, time, stop), count) in &matrix {
        println!(
            "{:5} x Calc={} Time={} StopEvent={}",
            count, calc, time, stop
        );
    }

    println!("\n========== STOPEVENT COUNTS ==========");
    for (kind, count) in &stop_event_counts {
        println!("{:5} x {}", count, kind);
    }

    println!("\n========== REPRESENTATIVE WAIT SAMPLES ==========");
    for (key, entries) in &samples {
        println!(
            "\n--- Calc={} Time={} StopEvent={} ---",
            key.0, key.1, key.2
        );
        for entry in entries {
            println!("{}", entry);
        }
    }
}
