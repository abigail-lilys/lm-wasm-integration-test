from pathlib import Path
import shutil
from datetime import datetime

root = Path.cwd()
vm_path = root / "src/vm_project.rs"
test_path = root / "tests/real_messagebox_creation_execution.rs"

stamp = datetime.now().strftime("%Y%m%d_%H%M%S")

for path in (vm_path, test_path):
    backup = path.with_name(path.name + f".before_forward_refs_{stamp}")
    shutil.copy2(path, backup)
    print(f"BACKUP: {backup}")

# ------------------------------------------------------------
# 1) Replace execute_component_creation()
# ------------------------------------------------------------

src = vm_path.read_text()

start_marker = "    fn execute_component_creation(\n"
end_marker = "    fn execute_set_prop("

start = src.find(start_marker)
if start < 0:
    raise SystemExit("ERROR: execute_component_creation() start not found")

end = src.find(end_marker, start)
if end < 0:
    raise SystemExit("ERROR: execute_set_prop() boundary not found")

new_function = r'''    fn execute_component_creation(
        &mut self,
        page_index: usize,
        command_type: usize,
        fields: &[crate::lsb::CommandField],
    ) -> Result<(), String> {
        let bitmap = self
            .project
            .pages
            .get(page_index)
            .and_then(|page| page.command_params.get(command_type))
            .ok_or_else(|| {
                format!("component bitmap missing: page={page_index}, command_type={command_type}")
            })?
            .clone();

        // PR_NAME == property 1.
        if !bitmap.first().copied().unwrap_or(false) {
            return Ok(());
        }

        let components = fields
            .iter()
            .find_map(|field| {
                if field.name == "components" {
                    if let CommandFieldValue::LiveParserArray(values) = &field.value {
                        return Some(values.clone());
                    }
                }
                None
            })
            .ok_or_else(|| "component command has no components array".to_string())?;

        let expected_count = bitmap.iter().filter(|enabled| **enabled).count();

        if components.len() != expected_count {
            return Err(format!(
                "component property count mismatch: bitmap={expected_count}, components={}",
                components.len()
            ));
        }

        // Property 1 must be evaluated first because it identifies the
        // object whose remaining properties are being initialized.
        let name_parser = components
            .first()
            .ok_or_else(|| "component array is empty".to_string())?;

        let name_value = evaluate(name_parser, &mut self.eval_context)
            .map_err(|e| format!("component PR_NAME evaluation failed: {e}"))?;

        let object_name = match name_value {
            EvalValue::String(name) => name,
            other => {
                return Err(format!(
                    "component PR_NAME must evaluate to String, got {other:?}"
                ));
            }
        };

        self.eval_context.register_object(object_name.clone());
        self.eval_context
            .set_object_property(&object_name, 1, EvalValue::String(object_name.clone()));

        // Build the pending property list in the original bitmap order.
        //
        // A property may refer to a later property of this same object.
        // Such a property is deferred and retried after other properties
        // have had a chance to initialize their values.
        let mut pending: Vec<(u8, crate::lsb::LiveParser)> = Vec::new();
        let mut component_index = 0usize;

        for (bit_index, enabled) in bitmap.iter().enumerate() {
            if !enabled {
                continue;
            }

            let property_id = u8::try_from(bit_index + 1)
                .map_err(|_| format!("invalid component property ID: {}", bit_index + 1))?;

            let parser = components
                .get(component_index)
                .ok_or_else(|| "component array ended unexpectedly".to_string())?;

            if property_id != 1 {
                pending.push((property_id, parser.clone()));
            }

            component_index += 1;
        }

        if component_index != components.len() {
            return Err(format!(
                "component array consumption mismatch: consumed={component_index}, actual={}",
                components.len()
            ));
        }

        // Dependency-aware evaluation:
        //
        // Pass 1 evaluates properties in bitmap order.
        // If a property references a not-yet-initialized property, retain
        // it and retry after the other properties have been evaluated.
        //
        // Every successful value is committed immediately. This preserves
        // the existing behavior for ordinary backward references.
        //
        // If a complete pass makes no progress, return the original
        // evaluation error instead of silently inventing a default value.
        while !pending.is_empty() {
            let mut next_pending: Vec<(u8, crate::lsb::LiveParser, String)> = Vec::new();
            let mut made_progress = false;

            for (property_id, parser) in pending {
                match evaluate(&parser, &mut self.eval_context) {
                    Ok(value) => {
                        self.eval_context.set_object_property(
                            &object_name,
                            property_id,
                            value,
                        );
                        made_progress = true;
                    }
                    Err(error) => {
                        next_pending.push((property_id, parser, error.to_string()));
                    }
                }
            }

            if next_pending.is_empty() {
                break;
            }

            if !made_progress {
                let (property_id, _, error) = &next_pending[0];

                return Err(format!(
                    "component property {property_id:#04x} evaluation failed after dependency retries: {error}"
                ));
            }

            pending = next_pending
                .into_iter()
                .map(|(property_id, parser, _error)| (property_id, parser))
                .collect();
        }

        Ok(())
    }

'''

src = src[:start] + new_function + src[end:]
vm_path.write_text(src)
print("PATCHED: execute_component_creation()")

# ------------------------------------------------------------
# 2) Seed the real 0115 test fixture with the PC1 __pr result.
# ------------------------------------------------------------

test_src = test_path.read_text()

old = '''    assert!(!runtime.eval_context().object_exists(&base_name));
    assert!(!runtime.eval_context().object_exists(&main_name));
'''

new = '''    // Simulate the result of 0115 PC1 VarNew:
    // __pr = GetProp("メッセージボックス土台", 1)
    //
    // PC6 deletes the old base object before PC7 creates its replacement.
    // Keep the value already read by PC1, but remove the old object itself.
    {
        let context = runtime.eval_context_mut();

        context.register_object(base_name.clone());
        context.set_object_property(
            &base_name,
            1,
            EvalValue::String(base_name.clone()),
        );

        let previous_property_1 = context
            .get_object_property(&base_name, 1)
            .cloned()
            .expect("fixture old base property 1 missing");

        context.set(b"__pr".to_vec(), previous_property_1);

        assert!(
            context.delete_object(&base_name),
            "fixture failed to delete the old base object"
        );
    }

    assert!(
        runtime.eval_context().contains(b"__pr"),
        "fixture did not initialize __pr"
    );
    assert!(!runtime.eval_context().object_exists(&base_name));
    assert!(!runtime.eval_context().object_exists(&main_name));
'''

count = test_src.count(old)
if count != 1:
    raise SystemExit(
        f"ERROR: expected exactly one test fixture block, found {count}; test file not patched"
    )

test_src = test_src.replace(old, new, 1)
test_path.write_text(test_src)
print("PATCHED: real_messagebox_creation_execution.rs")

print("ALL PATCHES APPLIED")
