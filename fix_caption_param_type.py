from pathlib import Path

p = Path("examples/export_lsb_json.rs")
s = p.read_text()

old = '''                            if let Some(operand_obj) = operand.as_object_mut() {
                                operand_obj.insert("_io".to_string(), json!([]));
                            }'''

new = '''                            if let Some(operand_obj) = operand.as_object_mut() {
                                operand_obj.insert("_io".to_string(), json!([]));

                                // Python Caption Param uses the enum name
                                // as a CP932 string object, not a numeric ID.
                                if let Some(type_id) = operand_obj
                                    .get("type")
                                    .and_then(Value::as_u64)
                                {
                                    let type_name = match type_id {
                                        0 => "Var",
                                        1 => "Int",
                                        2 => "Float",
                                        3 => "Flag",
                                        4 => "Str",
                                        _ => "Unknown",
                                    };

                                    operand_obj.insert(
                                        "type".to_string(),
                                        cp932(type_name.as_bytes()),
                                    );
                                    operand_obj.remove("type_name");
                                }
                            }'''

if s.count(old) != 1:
    raise SystemExit(
        f"Expected one Caption operand block, found {s.count(old)}"
    )

s = s.replace(old, new, 1)
p.write_text(s)
print("PATCH OK: Caption Param.type")
