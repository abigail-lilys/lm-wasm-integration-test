from pathlib import Path
import re

p = Path("examples/export_lsb_json.rs")
s = p.read_text()

# 1. 从通用 ope_json 中删除 count
pattern = (
    r'(fn ope_json\(o: &OpeData\) -> Value \{.*?'
    r'"name": cp932\(&o\.name\),\n)'
    r'\s*"count": o\.operands\.len\(\),\n'
)

s, n = re.subn(pattern, r'\1', s, count=1, flags=re.S)
if n != 1:
    raise SystemExit(f"Cannot remove generic count: matches={n}")

# 2. 在 Caption 专用函数中添加 count
old = '''                    entry_obj.insert("_io".to_string(), json!([]));

                    if let Some(operands) ='''

new = '''                    entry_obj.insert("_io".to_string(), json!([]));

                    let operand_count = entry_obj
                        .get("operands")
                        .and_then(Value::as_array)
                        .map(|items| items.len())
                        .unwrap_or(0);

                    entry_obj.insert("count".to_string(), json!(operand_count));

                    if let Some(operands) ='''

if s.count(old) != 1:
    raise SystemExit(
        f"Cannot locate Caption entry insertion point: matches={s.count(old)}"
    )

s = s.replace(old, new, 1)

p.write_text(s)
print("PATCH OK")
