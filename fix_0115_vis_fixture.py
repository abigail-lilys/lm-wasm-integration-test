from pathlib import Path
from datetime import datetime

path = Path("tests/real_messagebox_creation_execution.rs")
src = path.read_text()

old = '''        context.set(b"__pr".to_vec(), previous_property_1);

        assert!(
            context.delete_object(&base_name),
'''

new = '''        context.set(b"__pr".to_vec(), previous_property_1);

        // PC0 的结果由当前 PC7 隔离测试 fixture 模拟。
        // false 只是测试输入，不代表已经确认游戏的默认值。
        context.set(b"__vis".to_vec(), EvalValue::Bool(false));

        assert!(
            context.delete_object(&base_name),
'''

if src.count(old) != 1:
    raise SystemExit(
        f"PATCH FAILED: expected exactly 1 __pr fixture insertion point, "
        f"found {src.count(old)}. No file changed."
    )

src = src.replace(old, new, 1)

old = '''    assert!(
        runtime.eval_context().contains(b"__pr"),
        "fixture did not initialize __pr"
    );
    assert!(!runtime.eval_context().object_exists(&base_name));
'''

new = '''    assert!(
        runtime.eval_context().contains(b"__pr"),
        "fixture did not initialize __pr"
    );

    assert_eq!(
        runtime.eval_context().get(b"__vis"),
        Some(&EvalValue::Bool(false)),
        "fixture did not initialize __vis as Bool"
    );

    assert!(!runtime.eval_context().object_exists(&base_name));
'''

if src.count(old) != 1:
    raise SystemExit(
        f"PATCH FAILED: expected exactly 1 fixture assertion insertion point, "
        f"found {src.count(old)}. No file changed."
    )

src = src.replace(old, new, 1)

old = '''    let base_property_5 = runtime
        .eval_context()
        .get_object_property(&base_name, 5)
        .unwrap_or_else(|| panic!("PC7 BoxNew created the base object but property 5 is missing"));

    println!("PC7 BASE OBJECT CREATED");
'''

new = '''    let base_property_5 = runtime
        .eval_context()
        .get_object_property(&base_name, 5)
        .unwrap_or_else(|| panic!("PC7 BoxNew created the base object but property 5 is missing"));

    assert_eq!(
        runtime.eval_context().get_object_property(&base_name, 48),
        Some(&EvalValue::Bool(false)),
        "PC7 property 48 did not receive the fixture __vis value"
    );

    println!("PC7 BASE OBJECT CREATED");
'''

if src.count(old) != 1:
    raise SystemExit(
        f"PATCH FAILED: expected exactly 1 PC7 property assertion insertion point, "
        f"found {src.count(old)}. No file changed."
    )

src = src.replace(old, new, 1)

backup = path.with_name(
    path.name + ".before_vis_fixture_" +
    datetime.now().strftime("%Y%m%d_%H%M%S")
)
backup.write_text(path.read_text())
path.write_text(src)

print("PATCH APPLIED")
print(f"Backup: {backup}")
print(f"Modified: {path}")
