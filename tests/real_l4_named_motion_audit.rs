use std::fs;
use std::path::PathBuf;

use encoding_rs::SHIFT_JIS;
use lm_wasm_probe::lsb::{CommandField, CommandFieldValue, CommandType, LiveParser, LsbScript};
use lm_wasm_probe::vm_eval::{evaluate, EvalContext, EvalValue};

const TARGET: &[u8] = &[
    0x8e, 0xe5, 0x90, 0x6c, 0x8c, 0xf6, 0x88, 0xda, 0x93, 0xae, 0x81, 0x69, 0x89, 0x45, 0x81, 0x6a,
];

fn parser<'a>(fields: &'a [CommandField], name: &str) -> Option<&'a LiveParser> {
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

fn eval(fields: &[CommandField], name: &str) -> String {
    let Some(p) = parser(fields, name) else {
        return "<MISSING>".into();
    };
    match evaluate(p, &mut EvalContext::new()) {
        Ok(EvalValue::String(v)) => {
            format!("String({:?}) CP932={}", v, SHIFT_JIS.decode(&v).0)
        }
        Ok(v) => format!("{:?}", v),
        Err(e) => format!("ERR {}", e),
    }
}

fn dump_command(pc: usize, c: &lm_wasm_probe::lsb::Command) {
    println!(
        "  @{} {:?} indent={} line={}",
        pc, c.header.command_type, c.header.indent, c.header.line_no
    );
    for f in &c.fields {
        match &f.value {
            CommandFieldValue::LiveParser(p) => {
                println!("      {} = {:?}", f.name, p.entries);
            }
            other => println!("      {} = {:?}", f.name, other),
        }
    }
}

#[test]
fn audit_protagonist_move_right_lifecycle() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let corpus = root.join("testdata/lsb");

    let mut files: Vec<_> = fs::read_dir(&corpus)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.extension()
                .and_then(|s| s.to_str())
                .map(|s| s.eq_ignore_ascii_case("lsb"))
                .unwrap_or(false)
        })
        .collect();
    files.sort();

    let mut hits = 0usize;

    for path in files {
        let data = fs::read(&path).unwrap();
        let script = LsbScript::parse(&data).unwrap();
        let commands = script.parse_commands().unwrap();

        for (pc, c) in commands.iter().enumerate() {
            if c.header.command_type != CommandType::PropMotion {
                continue;
            }

            let name = eval(&c.fields, "Name");
            let matches = match parser(&c.fields, "Name") {
                Some(p) => matches!(
                    evaluate(p, &mut EvalContext::new()),
                    Ok(EvalValue::String(ref v)) if v == TARGET
                ),
                None => false,
            };

            if !matches {
                continue;
            }

            hits += 1;
            println!("\n========== MATCH {} ==========", hits);
            println!(
                "FILE={} PC={}",
                path.file_name().unwrap().to_string_lossy(),
                pc
            );
            println!("Name={}", name);
            println!("ObjName={}", eval(&c.fields, "ObjName"));
            println!("ObjProp={}", eval(&c.fields, "ObjProp"));
            println!("Value={}", eval(&c.fields, "Value"));
            println!("Time={}", eval(&c.fields, "Time"));
            println!("MoveType={}", eval(&c.fields, "MoveType"));
            println!("Paused={}", eval(&c.fields, "Paused"));

            let start = pc.saturating_sub(5);
            let end = (pc + 45).min(commands.len());
            for i in start..end {
                dump_command(i, &commands[i]);
            }
        }
    }

    println!("\n========== TOTAL MATCHES: {} ==========", hits);
    assert!(hits > 0, "target PropMotion was not found in corpus");
}
