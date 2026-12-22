use lm_wasm_probe::lsb::{
    Command, CommandFieldValue, LiveParser, LsbScript, OpeData, Param, ParamValue,
};
use lm_wasm_probe::tpword::{Decorator, Node, TpWord};
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(s, "{:02x}", b);
    }
    s
}

fn cp932(bytes: &[u8]) -> Value {
    json!({
        "cp932_hex": hex(bytes)
    })
}

fn decorator_json(d: &Decorator) -> Value {
    json!({
        "count": d.count,
        "unk2": d.unk2,
        "unk3": d.unk3,
        "unk4": d.unk4,
        "unk5": d.unk5,
        "unk6": d.unk6,
        "unk7": d.unk7,
        "unk8": cp932(&d.unk8),
        "ruby": cp932(&d.ruby),
        "unk10": d.unk10,
        "unk11": d.unk11
    })
}

fn twd_type(name: &str) -> Value {
    cp932(name.as_bytes())
}

fn condition_json(value: &Option<i32>) -> Value {
    match value {
        Some(v) => json!(v),
        None => Value::Null,
    }
}

fn node_json(node: &Node) -> Value {
    match node {
        Node::Char {
            condition,
            link_name,
            link,
            text_speed,
            ch,
            decorator,
        } => {
            let mut char_bytes = ch.to_be_bytes().to_vec();

            if char_bytes.first() == Some(&0) {
                char_bytes.remove(0);
            }

            json!({
                "link_name": link_name.as_ref().map(|v| cp932(v)).unwrap_or(Value::Null),
                "condition": condition_json(condition),
                "decorator": decorator,
                "link": link,
                "ch": cp932(&char_bytes),
                "text_speed": text_speed,
                "type": twd_type("TWdChar")
            })
        }

        Node::Event { condition, event } => json!({
            "event": cp932(event),
            "condition": condition_json(condition),
            "type": twd_type("TWdOpeEvent")
        }),

        Node::Return {
            condition,
            break_type,
        } => json!({
            "break_type": break_type,
            "condition": condition_json(condition),
            "type": twd_type("TWdOpeReturn")
        }),

        Node::Var {
            type_id,
            condition,
            decorator,
            unk3,
            link_name,
            link,
            var_name,
            var_name_params,
        } => json!({
            "condition": condition_json(condition),
            "link_name": link_name.as_ref().map(|v| cp932(v)).unwrap_or(Value::Null),
            "decorator": decorator,
            "var_name": var_name.as_ref().map(|v| cp932(v)).unwrap_or(Value::Null),
            "unk3": unk3,
            "link": link,
            "var_name_params": var_name_params,
            "type": twd_type(if *type_id == 0x0A {
                "TWdOpeHistChar"
            } else {
                "TWdOpeVar"
            })
        }),

        Node::Unknown(value) => json!(value),
    }
}

fn tpword_json(tp: &TpWord) -> Value {
    json!({
        "version": tp.version,
        "decorators": tp.decorators.iter().map(decorator_json).collect::<Vec<_>>(),
        "conditions": tp.conditions.as_ref().map(|items| {
            items.iter().map(|_| Value::Null).collect::<Vec<_>>()
        }),
        "links": tp.links.as_ref().map(|items| {
            items.iter().map(|_| Value::Null).collect::<Vec<_>>()
        }),
        "body": tp.body.iter().map(node_json).collect::<Vec<_>>()
    })
}

fn param_type_name(id: u8) -> &'static str {
    match id {
        0 => "Var",
        1 => "Int",
        2 => "Float",
        3 => "Flag",
        4 => "Str",
        _ => "Unknown",
    }
}

fn ope_type_name(id: u8) -> &'static str {
    match id {
        0 => "None",
        1 => "To",
        2 => "Plus",
        3 => "Minus",
        4 => "Mul",
        5 => "Div",
        6 => "Mod",
        7 => "Or",
        8 => "And",
        9 => "Xor",
        10 => "DimTo",
        11 => "Func",
        12 => "Equal",
        13 => "Big",
        14 => "Small",
        15 => "EBig",
        16 => "ESmall",
        17 => "ShiftL",
        18 => "ShiftR",
        19 => "ComboStr",
        20 => "NEqual",
        _ => "Unknown",
    }
}

fn param_json(p: &Param) -> Value {
    let value = match &p.value {
        ParamValue::StringBytes(bytes) => cp932(bytes),
        ParamValue::Int(n) => json!(n),
        ParamValue::Float80(raw) => json!({
            "float80_hex": hex(raw)
        }),
        ParamValue::Flag(n) => json!(n),
    };

    json!({
        "type": p.type_id,
        "type_name": param_type_name(p.type_id),
        "value": value
    })
}

fn ope_json(o: &OpeData) -> Value {
    let operands: Vec<Value> = o.operands.iter().map(param_json).collect();

    json!({
        "type": o.type_id,
        "type_name": ope_type_name(o.type_id),
        "name": cp932(&o.name),
        "func": o.func,
        "func_name": null,
        "operands": operands
    })
}

fn live_parser_json(lp: &LiveParser) -> Value {
    let entries: Vec<Value> = lp.entries.iter().map(ope_json).collect();
    json!({ "entries": entries })
}

fn add_construct_io_to_caption(value: &mut Value) {
    if let Some(object) = value.as_object_mut() {
        object.insert("_io".to_string(), json!([]));

        if let Some(entries) = object.get_mut("entries").and_then(Value::as_array_mut) {
            for entry in entries {
                if let Some(entry_obj) = entry.as_object_mut() {
                    entry_obj.insert("_io".to_string(), json!([]));

                    let operand_count = entry_obj
                        .get("operands")
                        .and_then(Value::as_array)
                        .map(|items| items.len())
                        .unwrap_or(0);

                    entry_obj.insert("count".to_string(), json!(operand_count));

                    // Python Caption OpeData serializes its type as a
                    // CP932 enum-name object instead of a numeric ID.
                    if let Some(type_id) = entry_obj.get("type").and_then(Value::as_u64) {
                        let type_name = ope_type_name(type_id as u8);

                        entry_obj.insert("type".to_string(), cp932(type_name.as_bytes()));
                        entry_obj.remove("type_name");
                    }

                    if let Some(operands) =
                        entry_obj.get_mut("operands").and_then(Value::as_array_mut)
                    {
                        for operand in operands {
                            if let Some(operand_obj) = operand.as_object_mut() {
                                operand_obj.insert("_io".to_string(), json!([]));

                                // Python Caption Param uses the enum name
                                // as a CP932 string object, not a numeric ID.
                                if let Some(type_id) =
                                    operand_obj.get("type").and_then(Value::as_u64)
                                {
                                    let type_name = match type_id {
                                        0 => "Var",
                                        1 => "Int",
                                        2 => "Float",
                                        3 => "Flag",
                                        4 => "Str",
                                        _ => "Unknown",
                                    };

                                    operand_obj
                                        .insert("type".to_string(), cp932(type_name.as_bytes()));
                                    operand_obj.remove("type_name");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn field_value_json(name: &str, value: &CommandFieldValue) -> Value {
    match value {
        CommandFieldValue::LiveParser(lp) => live_parser_json(lp),

        CommandFieldValue::Bytes(bytes) => cp932(bytes),

        CommandFieldValue::TpWord(tpword) => tpword_json(tpword),

        CommandFieldValue::U32(n) => json!(n),

        // VarNew.Type is serialized by Python as an enum object.
        CommandFieldValue::U8(n) if name == "Type" => {
            let enum_name = match *n {
                0 => "Var",
                1 => "Int",
                2 => "Float",
                3 => "Flag",
                4 => "Str",
                _ => "Unknown",
            };

            json!({
                "value": *n,
                "name": enum_name
            })
        }

        CommandFieldValue::U8(n) => json!(n),

        CommandFieldValue::LiveParserArray(items) => {
            Value::Array(items.iter().map(live_parser_json).collect())
        }
    }
}

fn command_json(c: &Command) -> Value {
    let mut fields = Vec::<Value>::new();
    let mut i = 0;

    while i < c.fields.len() {
        let f = &c.fields[i];

        // Python LabelReference is represented as:
        // { "Page": { "Page": ..., "Label": ... } }
        // Rust stores Page and Label as adjacent fields.
        if f.name == "Page"
            && i + 1 < c.fields.len()
            && c.fields[i + 1].name == "Label"
            // GameSave serializes Page and Label as separate fields.
            && format!("{:?}", c.header.command_type) != "GameSave"
        {
            let page = field_value_json(f.name, &f.value);
            let label = field_value_json(c.fields[i + 1].name, &c.fields[i + 1].value);

            let page_reference = if format!("{:?}", c.header.command_type) == "PCReset" {
                json!({
                    "_io": [],
                    "Page": page,
                    "Label": label
                })
            } else {
                json!({
                    "Page": page,
                    "Label": label
                })
            };

            fields.push(json!({
                "name": "Page",
                "value": page_reference
            }));

            i += 2;
            continue;
        }

        let mut value = field_value_json(f.name, &f.value);

        if format!("{:?}", c.header.command_type) == "GameSave" && f.name == "Caption" {
            add_construct_io_to_caption(&mut value);
        }

        fields.push(json!({
            "name": f.name,
            "value": value
        }));

        i += 1;
    }

    // Match Python's Flip field serialization order.
    // This only reorders exported JSON; binary parsing is unchanged.
    if format!("{:?}", c.header.command_type) == "Flip" {
        const FLIP_ORDER: &[&str] = &[
            "Wipe",
            "Time",
            "Reverse",
            "Act",
            "Targets",
            "Delete",
            "Source",
            "DifferenceOnly",
            "StopEvent",
            "Param",
        ];

        fields.sort_by_key(|field| {
            let name = field.get("name").and_then(Value::as_str).unwrap_or("");

            FLIP_ORDER
                .iter()
                .position(|candidate| *candidate == name)
                .unwrap_or(FLIP_ORDER.len())
        });
    }

    json!({
        "type": c.header.type_id,
        "type_name": format!("{:?}", c.header.command_type),
        "indent": c.header.indent,
        "mute": c.header.mute,
        "not_update": c.header.not_update,
        "line_no": c.header.line_no,
        "start_offset": c.start_offset,
        "end_offset": c.end_offset,
        "fields": fields
    })
}

fn export_one(input: &Path, output: &Path) -> Result<usize, String> {
    let data = fs::read(input).map_err(|e| format!("read {}: {e}", input.display()))?;

    let script =
        LsbScript::parse(&data).map_err(|e| format!("LSB parse {}: {e}", input.display()))?;

    let commands = script
        .parse_commands()
        .map_err(|e| format!("command parse {}: {e}", input.display()))?;

    let command_values: Vec<Value> = commands.iter().map(command_json).collect();

    let root = json!({
        "file": input.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown"),
        "file_size": data.len(),
        "version": script.version,
        "flags": script.flags,
        "command_count": script.commands_count,
        "command_params": script.command_params,
        "commands": command_values
    });

    let encoded = serde_json::to_vec_pretty(&root).map_err(|e| format!("JSON encode: {e}"))?;

    fs::write(output, encoded).map_err(|e| format!("write {}: {e}", output.display()))?;

    Ok(commands.len())
}

fn main() {
    let args: Vec<String> = env::args().collect();

    if args.len() != 3 {
        eprintln!("Usage: cargo run --offline --example export_lsb_json -- INPUT_DIR OUTPUT_DIR");
        std::process::exit(2);
    }

    let input_dir = PathBuf::from(&args[1]);
    let output_dir = PathBuf::from(&args[2]);

    if let Err(e) = fs::create_dir_all(&output_dir) {
        eprintln!("Cannot create output directory: {e}");
        std::process::exit(1);
    }

    let mut files: Vec<PathBuf> = match fs::read_dir(&input_dir) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|s| s.to_str())
                        .map(|s| s.eq_ignore_ascii_case("lsb"))
                        .unwrap_or(false)
            })
            .collect(),
        Err(e) => {
            eprintln!("Cannot read input directory: {e}");
            std::process::exit(1);
        }
    };

    files.sort();

    let mut success = 0usize;
    let mut failed = 0usize;
    let mut total_commands = 0usize;

    println!("LSB files: {}", files.len());

    for (index, input) in files.iter().enumerate() {
        let stem = input
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown");

        let output = output_dir.join(format!("{stem}.json"));

        match export_one(input, &output) {
            Ok(count) => {
                success += 1;
                total_commands += count;
                println!(
                    "[OK] {:03}/{} {}: {} commands",
                    index + 1,
                    files.len(),
                    input.file_name().unwrap_or_default().to_string_lossy(),
                    count
                );
            }
            Err(e) => {
                failed += 1;
                eprintln!("[FAIL] {}: {}", input.display(), e);
            }
        }
    }

    println!("\n========== RUST EXPORT SUMMARY ==========");
    println!("Files: {}", files.len());
    println!("Success: {}", success);
    println!("Failed: {}", failed);
    println!("Total commands: {}", total_commands);
    println!("Output: {}", output_dir.display());

    if failed != 0 {
        std::process::exit(1);
    }
}
