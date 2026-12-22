use lm_wasm_probe::lsb::LsbScript;
use lm_wasm_probe::vm_eval::EvalValue;
use lm_wasm_probe::vm_project::{ProjectStepOutcome, VmProject, VmProjectRuntime};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    archive_index: usize,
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

#[test]
fn executes_real_page57_pc34_dimto_array_write() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    assert_eq!(manifest.len(), 118);

    let mut scripts = Vec::with_capacity(manifest.len());

    let mut target_path = None;

    for (index, entry) in manifest.iter().enumerate() {
        assert_eq!(entry.archive_index, index);

        let path = decode_hex(&entry.path_cp932_hex);
        let basename = decode_hex(&entry.basename_cp932_hex);

        if index == 57 {
            target_path = Some(path.clone());
        }

        let data = fs::read(root.join("testdata/lsb").join(&entry.extracted_filename))
            .unwrap_or_else(|e| panic!("read {} failed: {}", entry.extracted_filename, e));

        let script = LsbScript::parse(&data).unwrap();
        scripts.push((path, basename, script));
    }

    let target_path = target_path.expect("Page 57 missing from manifest");

    let project = VmProject::from_scripts_with_basenames(scripts).unwrap();

    let mut runtime = VmProjectRuntime::new_at(project, &target_path, 34).unwrap();

    let index = 7usize;
    let original = EvalValue::String(b"UNCHANGED".to_vec());
    let values = vec![original.clone(); 30];

    runtime
        .eval_context_mut()
        .set(b"@Result".to_vec(), EvalValue::Array(values.clone()));
    runtime
        .eval_context_mut()
        .set(b"i".to_vec(), EvalValue::Int(index as i64));
    runtime
        .eval_context_mut()
        .set(b"S".to_vec(), EvalValue::String(b"DIMTO_WRITE_OK".to_vec()));

    let outcome = runtime.step();

    assert!(
        matches!(
            outcome,
            ProjectStepOutcome::Executed {
                command_type: lm_wasm_probe::lsb::CommandType::Calc,
                ..
            }
        ),
        "Page 57 PC 34 did not execute successfully: {:?}",
        outcome
    );

    let result = runtime
        .eval_context()
        .get(b"@Result")
        .expect("@Result disappeared");

    let EvalValue::Array(actual) = result else {
        panic!("@Result is not an array: {:?}", result);
    };

    assert_eq!(actual.len(), 30);
    assert_eq!(
        actual[index],
        EvalValue::String(b"DIMTO_WRITE_OK".to_vec()),
        "DimTo proxy failed to write the selected array element"
    );

    for (i, value) in actual.iter().enumerate() {
        if i != index {
            assert_eq!(
                value, &original,
                "unexpected modification at array index {}",
                i
            );
        }
    }

    println!("REAL PAGE 57 PC 34 DIMTO WRITE: PASSED");
    println!("Array length: {}", actual.len());
    println!("Written index: {}", index);
    println!("Written value: DIMTO_WRITE_OK");
}

#[test]
fn executes_real_page57_pc18_set_array() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    assert_eq!(manifest.len(), 118);

    let mut scripts = Vec::with_capacity(manifest.len());
    let mut target_path = None;

    for (index, entry) in manifest.iter().enumerate() {
        assert_eq!(entry.archive_index, index);

        let path = decode_hex(&entry.path_cp932_hex);
        let basename = decode_hex(&entry.basename_cp932_hex);

        if index == 57 {
            target_path = Some(path.clone());
        }

        let data = fs::read(root.join("testdata/lsb").join(&entry.extracted_filename))
            .unwrap_or_else(|e| panic!("read {} failed: {}", entry.extracted_filename, e));

        let script = LsbScript::parse(&data).unwrap();
        scripts.push((path, basename, script));
    }

    let target_path = target_path.expect("Page 57 missing from manifest");
    let project = VmProject::from_scripts_with_basenames(scripts).unwrap();

    // Start from the actual Page 57 PC 18 with an empty EvalContext.
    let mut runtime = VmProjectRuntime::new_at(project, &target_path, 18).unwrap();

    assert!(
        runtime.eval_context().get(b"@Result").is_none(),
        "@Result should not exist before SetArray"
    );

    let outcome = runtime.step();

    assert!(
        matches!(
            outcome,
            ProjectStepOutcome::Executed {
                command_type: lm_wasm_probe::lsb::CommandType::Calc,
                ..
            }
        ),
        "Page 57 PC 18 did not execute successfully: {:?}",
        outcome
    );

    let result = runtime
        .eval_context()
        .get(b"@Result")
        .expect("SetArray did not create @Result");

    let EvalValue::Array(items) = result else {
        panic!("@Result is not an array after SetArray: {:?}", result);
    };

    assert_eq!(
        items.len(),
        30,
        "SetArray(@Result,30) created an incorrect array length"
    );

    println!("REAL PAGE 57 PC 18 SETARRAY: PASSED");
    println!("@Result existed before execution: false");
    println!("@Result type after execution: Array");
    println!("@Result length: {}", items.len());
}
