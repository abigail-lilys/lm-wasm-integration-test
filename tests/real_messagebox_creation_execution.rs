use lm_wasm_probe::lsb::{CommandType, LsbScript};
use lm_wasm_probe::vm_eval::EvalValue;
use lm_wasm_probe::vm_ir::VmPc;
use lm_wasm_probe::vm_project::{ProjectStepOutcome, VmProject, VmProjectRuntime};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    archive_index: usize,
    archive_path: String,
    path_cp932_hex: String,
    basename_cp932_hex: String,
    extracted_filename: String,
}

fn decode_hex(input: &str) -> Vec<u8> {
    assert_eq!(input.len() % 2, 0);

    (0..input.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&input[i..i + 2], 16).unwrap())
        .collect()
}

fn load_real_0115_project() -> (VmProject, Vec<u8>) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest_data = fs::read(root.join("testdata/lsb_manifest.json")).unwrap();
    let manifest: Vec<ManifestEntry> = serde_json::from_slice(&manifest_data).unwrap();

    assert_eq!(manifest.len(), 118);

    let mut scripts = Vec::with_capacity(manifest.len());
    let mut target_path = None;

    for (index, entry) in manifest.iter().enumerate() {
        assert_eq!(entry.archive_index, index);

        let path = decode_hex(&entry.path_cp932_hex);
        let basename = decode_hex(&entry.basename_cp932_hex);

        if entry.extracted_filename == "0115_メッセージボックス作成.lsb" {
            assert!(target_path.is_none(), "multiple 0115 pages found");
            target_path = Some(path.clone());
        }

        let data = fs::read(root.join("testdata/lsb").join(&entry.extracted_filename))
            .unwrap_or_else(|e| panic!("failed to read {}: {}", entry.archive_path, e));

        let script = LsbScript::parse(&data)
            .unwrap_or_else(|e| panic!("failed to parse {}: {}", entry.archive_path, e));

        scripts.push((path, basename, script));
    }

    let project = VmProject::from_scripts_with_basenames(scripts).unwrap();
    (project, target_path.expect("0115 page not found"))
}

fn messagebox_name() -> Vec<u8> {
    vec![
        131, 129, 131, 98, 131, 90, 129, 91, 131, 87, 131, 123, 131, 98, 131, 78, 131, 88,
    ]
}

fn messagebox_base_name() -> Vec<u8> {
    let mut name = messagebox_name();
    name.extend_from_slice(&[147, 121, 145, 228]);
    name
}

fn assert_executed(outcome: ProjectStepOutcome, expected_pc: usize, expected_type: CommandType) {
    match outcome {
        ProjectStepOutcome::Executed {
            pc, command_type, ..
        } => {
            assert_eq!(pc, VmPc(expected_pc));
            assert_eq!(command_type, expected_type);
        }
        other => {
            panic!(
                "0115 PC {expected_pc} {:?} did not execute: {:?}",
                expected_type, other
            );
        }
    }
}

#[test]
fn executes_real_0115_boxnew_then_mesnew_creation() {
    let (project, page_path) = load_real_0115_project();

    let main_name = messagebox_name();
    let base_name = messagebox_base_name();

    // Start at PC7, not PC8:
    // PC7 creates メッセージボックス土台.
    // PC8 creates メッセージボックス and reads base properties.
    let mut runtime = VmProjectRuntime::new_at(project, &page_path, 7)
        .expect("failed to start runtime at 0115 PC 7");
    runtime.eval_context_mut().set(
        b"StatusFontName".to_vec(),
        lm_wasm_probe::vm_eval::EvalValue::String(Vec::new()),
    );

    // Simulate the result of 0115 PC1 VarNew:
    // __pr = GetProp("メッセージボックス土台", 1)
    //
    // PC6 deletes the old base object before PC7 creates its replacement.
    // Keep the value already read by PC1, but remove the old object itself.
    {
        let context = runtime.eval_context_mut();

        context.register_object(base_name.clone());
        context.set_object_property(&base_name, 1, EvalValue::String(base_name.clone()));

        let previous_property_1 = context
            .get_object_property(&base_name, 1)
            .cloned()
            .expect("fixture old base property 1 missing");

        context.set(b"__pr".to_vec(), previous_property_1);

        // PC0 的结果由当前 PC7 隔离测试 fixture 模拟。
        // false 只是测试输入，不代表已经确认游戏的默认值。
        context.set(b"__vis".to_vec(), EvalValue::Bool(false));

        assert!(
            context.delete_object(&base_name),
            "fixture failed to delete the old base object"
        );
    }

    assert!(
        runtime.eval_context().contains(b"__pr"),
        "fixture did not initialize __pr"
    );

    assert_eq!(
        runtime.eval_context().get(b"__vis"),
        Some(&EvalValue::Bool(false)),
        "fixture did not initialize __vis as Bool"
    );

    assert!(!runtime.eval_context().object_exists(&base_name));
    assert!(!runtime.eval_context().object_exists(&main_name));

    // Execute PC7 BoxNew.
    let boxnew_outcome = runtime.step();
    assert_executed(boxnew_outcome, 7, CommandType::BoxNew);

    assert!(
        runtime.eval_context().object_exists(&base_name),
        "PC7 BoxNew did not register メッセージボックス土台"
    );

    let base_property_5 = runtime
        .eval_context()
        .get_object_property(&base_name, 5)
        .unwrap_or_else(|| panic!("PC7 BoxNew created the base object but property 5 is missing"));

    assert_eq!(
        runtime.eval_context().get_object_property(&base_name, 47),
        Some(&EvalValue::Bool(false)),
        "PC7 property 47 did not receive the fixture __vis value"
    );

    println!("PC7 BASE OBJECT CREATED");
    println!("base property 5 = {base_property_5:?}");

    // Execute PC8 MesNew with the real base object already present.
    let mesnew_outcome = runtime.step();
    assert_executed(mesnew_outcome, 8, CommandType::MesNew);

    assert!(
        runtime.eval_context().object_exists(&main_name),
        "PC8 MesNew did not register メッセージボックス"
    );

    match runtime.eval_context().get_object_property(&main_name, 0) {
        Some(EvalValue::String(value)) => {
            assert_eq!(value, &main_name);
        }
        other => {
            panic!("main object's property 0 is not its name: {other:?}");
        }
    }

    let main_property_6 = runtime
        .eval_context()
        .get_object_property(&main_name, 6)
        .unwrap_or_else(|| panic!("MesNew completed but main property 6 is missing"));

    println!("PC8 MAIN OBJECT CREATED");
    println!("main property 6 = {main_property_6:?}");
    println!("REAL 0115 BOXNEW -> MESNEW CREATION PASSED");
}
