use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::{CommandField, CommandFieldValue, CommandType, LiveParser, LsbScript};
use lm_wasm_probe::prop_table::PROP_NAMES;
use lm_wasm_probe::vm_eval::{evaluate, EvalContext};

fn parser_of<'a>(fields: &'a [CommandField], name: &str) -> Option<&'a LiveParser> {
    fields.iter().find_map(|f| {
        if f.name != name {
            return None;
        }
        match &f.value {
            CommandFieldValue::LiveParser(p) => Some(p),
            _ => None,
        }
    })
}

fn raw_expr(fields: &[CommandField], name: &str) -> String {
    match parser_of(fields, name) {
        Some(p) => format!("{:?}", p.entries),
        None => "<MISSING>".to_string(),
    }
}

fn eval_expr(fields: &[CommandField], name: &str) -> String {
    let Some(parser) = parser_of(fields, name) else {
        return "<MISSING>".to_string();
    };

    let mut context = EvalContext::new();

    match evaluate(parser, &mut context) {
        Ok(value) => format!("OK {:?}", value),
        Err(error) => format!("ERR {}", error),
    }
}

fn prop_info(fields: &[CommandField]) -> (String, Option<usize>) {
    let value = eval_expr(fields, "ObjProp");

    let id = value
        .strip_prefix("OK Int(")
        .and_then(|s| s.strip_suffix(')'))
        .and_then(|s| s.parse::<usize>().ok());

    let name = id
        .and_then(|i| PROP_NAMES.get(i).copied().flatten())
        .unwrap_or("<dynamic-or-unknown>");

    (
        format!("{}:{}", id.map_or("?".to_string(), |i| i.to_string()), name),
        id,
    )
}

fn is_dynamic(value: &str) -> bool {
    value.starts_with("ERR ")
}

#[test]
fn audit_real_l4_motion_correlated_samples() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let corpus = root.join("testdata/lsb");

    let mut files: Vec<_> = fs::read_dir(&corpus)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case("lsb"))
                    .unwrap_or(false)
        })
        .collect();

    files.sort();

    let mut total = 0usize;
    let mut coordinate = 0usize;
    let mut dynamic_time = 0usize;
    let mut dynamic_value = 0usize;
    let mut paused_null = 0usize;

    println!("FILE\tPC\tLINE\tPROP\tMOVETYPE\tTIME\tPAUSED\tVALUE");
    println!("RAW EXPRESSIONS FOLLOW EACH RECORD");

    for path in files {
        let data = fs::read(&path).unwrap();
        let script = LsbScript::parse(&data).unwrap();
        let commands = script.parse_commands().unwrap();

        let filename = path.file_name().unwrap().to_string_lossy();

        for (pc, command) in commands.iter().enumerate() {
            if command.header.command_type != CommandType::PropMotion {
                continue;
            }

            total += 1;

            let (prop, prop_id) = prop_info(&command.fields);
            let time = eval_expr(&command.fields, "Time");
            let value = eval_expr(&command.fields, "Value");
            let paused = eval_expr(&command.fields, "Paused");
            let movetype = eval_expr(&command.fields, "MoveType");

            let is_coordinate = matches!(prop_id, Some(3 | 4));
            let is_paused_null = paused == "OK Null";

            if is_coordinate {
                coordinate += 1;
            }
            if is_dynamic(&time) {
                dynamic_time += 1;
            }
            if is_dynamic(&value) {
                dynamic_value += 1;
            }
            if is_paused_null {
                paused_null += 1;
            }

            // 全部坐标运动 + 动态字段 + Paused 缺省样本。
            // 其他属性也保留一行概要，便于统计 MoveType。
            let selected =
                is_coordinate || is_dynamic(&time) || is_dynamic(&value) || is_paused_null;

            if !selected {
                continue;
            }

            println!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                filename, pc, command.header.line_no, prop, movetype, time, paused, value
            );

            println!("  NAME={}", raw_expr(&command.fields, "Name"));
            println!("  OBJNAME={}", raw_expr(&command.fields, "ObjName"));
            println!("  VALUE_EXPR={}", raw_expr(&command.fields, "Value"));
            println!("  TIME_EXPR={}", raw_expr(&command.fields, "Time"));
            println!("  MOVETYPE_EXPR={}", raw_expr(&command.fields, "MoveType"));
            println!("  PAUSED_EXPR={}", raw_expr(&command.fields, "Paused"));
        }
    }

    println!("\n========== CORRELATED TOTALS ==========");
    println!("PropMotion={}", total);
    println!("Coordinate(PR_LEFT/PR_TOP)={}", coordinate);
    println!("DynamicTime(empty-context)={}", dynamic_time);
    println!("DynamicValue(empty-context)={}", dynamic_value);
    println!("PausedNull={}", paused_null);
}
