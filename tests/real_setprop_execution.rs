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

fn load_real_project() -> (VmProject, Vec<u8>) {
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

        if entry.extracted_filename == "0087_■選択実行.lsb" {
            assert!(target_path.is_none(), "multiple 0087 pages found");
            target_path = Some(path.clone());
        }

        let data = fs::read(root.join("testdata/lsb").join(&entry.extracted_filename))
            .unwrap_or_else(|e| panic!("failed to read {}: {}", entry.archive_path, e));

        let script = LsbScript::parse(&data)
            .unwrap_or_else(|e| panic!("failed to parse {}: {}", entry.archive_path, e));

        scripts.push((path, basename, script));
    }

    let project = VmProject::from_scripts_with_basenames(scripts).unwrap();

    (project, target_path.expect("0087 page not found"))
}

fn expect_executed(outcome: ProjectStepOutcome, expected_pc: usize) {
    match outcome {
        ProjectStepOutcome::Executed {
            pc, command_type, ..
        } => {
            assert_eq!(pc, VmPc(expected_pc));
            assert_eq!(
                command_type,
                CommandType::SetProp,
                "unexpected command at PC {}",
                expected_pc
            );
        }
        other => {
            panic!("SetProp at PC {} did not execute: {:?}", expected_pc, other);
        }
    }
}

// CP932 names extracted from the real game's SetProp instructions.
fn messagebox_name() -> Vec<u8> {
    vec![
        131, 129, 131, 98, 131, 90, 129, 91, 131, 87, 131, 123, 131, 98, 131, 78, 131, 88,
    ]
}

fn messagebox_control_name() -> Vec<u8> {
    vec![
        131, 129, 131, 98, 131, 90, 129, 91, 131, 87, 131, 123, 131, 98, 131, 78, 131, 88, 131, 82,
        131, 147, 131, 103, 131, 141, 129, 91, 131, 139,
    ]
}

#[test]
fn executes_real_0087_setprop_and_restore_commands() {
    let (project, page_path) = load_real_project();

    // --------------------------------------------------
    // Part 1:
    // Execute real 0087 PC 85, 86, 87.
    //
    // new_at() starts after the preceding object creation
    // instructions, so these two objects are explicit fixtures.
    // The SetProp instructions themselves are parsed from the
    // actual game LSB and executed by the real VM.
    // --------------------------------------------------

    let main_name = messagebox_name();
    let control_name = messagebox_control_name();

    let mut runtime = VmProjectRuntime::new_at(project.clone(), &page_path, 85)
        .expect("failed to start runtime at 0087 PC 85");

    runtime
        .eval_context_mut()
        .register_object(main_name.clone());

    runtime
        .eval_context_mut()
        .register_object(control_name.clone());

    assert!(runtime.eval_context().object_exists(&main_name));
    assert!(runtime.eval_context().object_exists(&control_name));

    // PC 85: main messagebox property 80 = Int(1)
    expect_executed(runtime.step(), 85);

    assert_eq!(
        runtime.eval_context().get_object_property(&main_name, 80),
        Some(&EvalValue::Int(1)),
        "PC 85 did not set main messagebox property 80"
    );

    // PC 86: main messagebox property 81 = Flag(true)
    expect_executed(runtime.step(), 86);

    assert_eq!(
        runtime.eval_context().get_object_property(&main_name, 81),
        Some(&EvalValue::Bool(true)),
        "PC 86 did not set main messagebox property 81"
    );

    // PC 87: control property 80 = Int(1)
    expect_executed(runtime.step(), 87);

    assert_eq!(
        runtime
            .eval_context()
            .get_object_property(&control_name, 80),
        Some(&EvalValue::Int(1)),
        "PC 87 did not set control property 80"
    );

    // Ensure the main and control objects were not confused.
    assert_eq!(
        runtime.eval_context().get_object_property(&main_name, 80),
        Some(&EvalValue::Int(1))
    );

    assert_eq!(
        runtime
            .eval_context()
            .get_object_property(&control_name, 80),
        Some(&EvalValue::Int(1))
    );

    // --------------------------------------------------
    // Part 2:
    // Execute real 0087 PC 101 and 102 restore commands.
    //
    // The saved values are explicit test inputs because new_at()
    // does not execute PC 83/84, which originally initialize them.
    // --------------------------------------------------

    let mut restore_runtime = VmProjectRuntime::new_at(project, &page_path, 101)
        .expect("failed to start runtime at 0087 PC 101");

    restore_runtime
        .eval_context_mut()
        .register_object(main_name.clone());

    restore_runtime
        .eval_context_mut()
        .register_object(control_name.clone());

    let saved_main = EvalValue::Int(37);
    let saved_control = EvalValue::Int(52);

    restore_runtime
        .eval_context_mut()
        .set(b"__saveignore".to_vec(), saved_main.clone());

    restore_runtime
        .eval_context_mut()
        .set(b"__saveignore2".to_vec(), saved_control.clone());

    // PC 101: restore main property 80.
    expect_executed(restore_runtime.step(), 101);

    assert_eq!(
        restore_runtime
            .eval_context()
            .get_object_property(&main_name, 80),
        Some(&saved_main),
        "PC 101 did not restore main property 80"
    );

    // PC 102: restore control property 80.
    expect_executed(restore_runtime.step(), 102);

    assert_eq!(
        restore_runtime
            .eval_context()
            .get_object_property(&control_name, 80),
        Some(&saved_control),
        "PC 102 did not restore control property 80"
    );

    println!("REAL SETPROP EXECUTION PASSED");
}
