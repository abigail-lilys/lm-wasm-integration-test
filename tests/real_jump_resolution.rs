use lm_wasm_probe::lsb::{CommandFieldValue, CommandType, LsbScript};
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
    assert_eq!(input.len() % 2, 0, "odd-length hex string: {input}");

    (0..input.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&input[i..i + 2], 16)
                .unwrap_or_else(|e| panic!("invalid hex {input}: {e}"))
        })
        .collect()
}

struct JumpRecord {
    source_page: usize,
    source_pc: usize,
    source_archive_path: String,
    target_path: Vec<u8>,
    label: u32,
}

#[test]
fn resolves_all_real_game_jump_targets() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest_path = root.join("testdata/lsb_manifest.json");
    let lsb_dir = root.join("testdata/lsb");

    let manifest_data =
        fs::read(&manifest_path).expect("failed to read testdata/lsb_manifest.json");

    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&manifest_data).expect("invalid LSB manifest JSON");

    assert_eq!(manifest.len(), 118);

    let mut scripts = Vec::with_capacity(manifest.len());
    let mut jumps = Vec::new();

    for (expected_index, entry) in manifest.iter().enumerate() {
        assert_eq!(
            entry.archive_index, expected_index,
            "manifest archive order mismatch"
        );

        let full_path = decode_hex(&entry.path_cp932_hex);
        let basename = decode_hex(&entry.basename_cp932_hex);

        assert!(!full_path.is_empty(), "empty full path");
        assert!(!basename.is_empty(), "empty basename");

        let lsb_path = lsb_dir.join(&entry.extracted_filename);
        let data = fs::read(&lsb_path).unwrap_or_else(|e| {
            panic!(
                "failed to read {} ({:?}): {}",
                lsb_path.display(),
                entry.archive_path,
                e
            )
        });

        let script = LsbScript::parse(&data).unwrap_or_else(|e| {
            panic!(
                "LSB parse failed: {}: {:?}: {}",
                entry.extracted_filename, entry.archive_path, e
            )
        });

        let commands = script.parse_commands().unwrap_or_else(|e| {
            panic!("command parse failed: {}: {}", entry.extracted_filename, e)
        });

        for (pc, command) in commands.iter().enumerate() {
            if command.header.command_type != CommandType::Jump {
                continue;
            }

            let mut target_path = None;
            let mut label = None;

            for field in &command.fields {
                match (field.name, &field.value) {
                    ("Page", CommandFieldValue::Bytes(value)) => {
                        target_path = Some(value.clone());
                    }
                    ("Label", CommandFieldValue::U32(value)) => {
                        label = Some(*value);
                    }
                    _ => {}
                }
            }

            let target_path = target_path.unwrap_or_else(|| {
                panic!(
                    "Jump Page field missing: {} PC {}",
                    entry.extracted_filename, pc
                )
            });

            let label = label.unwrap_or_else(|| {
                panic!(
                    "Jump Label field missing: {} PC {}",
                    entry.extracted_filename, pc
                )
            });

            jumps.push(JumpRecord {
                source_page: expected_index,
                source_pc: pc,
                source_archive_path: entry.archive_path.clone(),
                target_path,
                label,
            });
        }

        scripts.push((full_path, basename, script));
    }

    let project = VmProject::from_scripts_with_basenames(scripts)
        .expect("failed to construct real VM project");

    assert_eq!(project.page_count(), 118);

    let mut local = 0usize;
    let mut external = 0usize;
    let mut full_path_self = 0usize;

    for (jump_index, jump) in jumps.iter().enumerate() {
        let target_page = project
            .resolve_jump_target(jump.source_page, &jump.target_path)
            .unwrap_or_else(|reason| {
                panic!(
                    "Jump resolution failed at #{}, source page {}, target hex {}, reason: {}",
                    jump_index,
                    jump.source_page,
                    jump.target_path
                        .iter()
                        .map(|b| format!("{:02X}", b))
                        .collect::<String>(),
                    reason
                )
            });

        let target = project
            .page(target_page)
            .expect("resolved page index is invalid");

        let label = usize::try_from(jump.label).expect("Jump label does not fit usize");

        assert!(
            label < target.program.instruction_count(),
            "Jump label out of range: jump #{}, target page {}, label {}, instruction count {}",
            jump_index,
            target_page,
            label,
            target.program.instruction_count()
        );

        if target_page == jump.source_page {
            local += 1;

            let source = project
                .page(jump.source_page)
                .expect("source page index is invalid");

            if jump.target_path == source.path && jump.target_path != source.basename {
                full_path_self += 1;
            } else if jump.target_path != source.basename {
                panic!(
                    "Unexpected self-resolution: source={:?}, target_hex={}",
                    jump.source_archive_path,
                    jump.target_path
                        .iter()
                        .map(|b| format!("{:02X}", b))
                        .collect::<String>(),
                );
            }
        } else {
            external += 1;
        }
    }

    // 对全部真实外部 Jump 执行一次 Runtime::step()。
    // 这会实际经过 Rust classify_jump_condition()，而不是依赖
    // Python str(Calc) 的结果推断 Rust 条件识别成功。
    let mut runtime_external = 0usize;

    for (jump_index, jump) in jumps.iter().enumerate() {
        let target_page = project
            .resolve_jump_target(jump.source_page, &jump.target_path)
            .expect("previous target-resolution pass should have succeeded");

        if target_page == jump.source_page {
            continue;
        }

        let source = project
            .page(jump.source_page)
            .expect("source page index is invalid");

        let mut runtime = VmProjectRuntime::new_at(project.clone(), &source.path, jump.source_pc)
            .unwrap_or_else(|error| {
                panic!(
                    "Runtime creation failed for external Jump #{}: source={:?} pc={}: {}",
                    jump_index, jump.source_archive_path, jump.source_pc, error
                )
            });

        let outcome = runtime.step();

        match outcome {
            ProjectStepOutcome::JumpedPage {
                from_page,
                from,
                to_page,
                target,
            } => {
                assert_eq!(
                    from_page, jump.source_page,
                    "wrong source page at external Jump #{}",
                    jump_index
                );
                assert_eq!(
                    from.0, jump.source_pc,
                    "wrong source PC at external Jump #{}",
                    jump_index
                );
                assert_eq!(
                    to_page, target_page,
                    "wrong destination page at external Jump #{}",
                    jump_index
                );
                assert_eq!(
                    target.0, jump.label as usize,
                    "wrong destination PC at external Jump #{}",
                    jump_index
                );
            }

            other => {
                panic!(
                    "External Jump did not execute as JumpedPage:                      #{} source={:?} pc={} target_hex={} label={} outcome={:?}                      blocked_reason={:?}",
                    jump_index,
                    jump.source_archive_path,
                    jump.source_pc,
                    jump.target_path
                        .iter()
                        .map(|b| format!("{:02X}", b))
                        .collect::<String>(),
                    jump.label,
                    other,
                    runtime.blocked_reason()
                );
            }
        }

        assert_eq!(
            runtime.current_page_index(),
            Some(target_page),
            "Runtime current page mismatch at external Jump #{}",
            jump_index
        );

        assert_eq!(
            runtime.pc().map(|pc| pc.0),
            Some(jump.label as usize),
            "Runtime current PC mismatch at external Jump #{}",
            jump_index
        );

        runtime_external += 1;
    }

    println!("Runtime external jumps executed: {}", runtime_external);
    assert_eq!(runtime_external, 23);

    println!("Pages: {}", project.page_count());
    println!("Jump commands: {}", jumps.len());
    println!("Local jumps: {}", local);
    println!("External jumps: {}", external);
    println!("Full-path self jumps: {}", full_path_self);
    println!("All target labels are in range.");

    assert_eq!(jumps.len(), 3690);
    assert_eq!(local, 3667);
    assert_eq!(external, 23);
    assert_eq!(full_path_self, 5);
}
