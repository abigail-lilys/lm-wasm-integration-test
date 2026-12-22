use lm_wasm_probe::lsb::{CommandFieldValue, CommandType, LsbScript};
use lm_wasm_probe::vm_eval::EvalValue;
use lm_wasm_probe::vm_ir::VmPc;
use lm_wasm_probe::vm_project::{ProjectStepOutcome, ProjectVmStatus, VmProject, VmProjectRuntime};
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
    assert_eq!(input.len() % 2, 0, "odd-length hex: {input}");

    (0..input.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&input[i..i + 2], 16)
                .unwrap_or_else(|e| panic!("invalid hex {input}: {e}"))
        })
        .collect()
}

#[derive(Debug)]
struct CallRecord {
    source_page: usize,
    source_pc: usize,
    source_path: String,
    target_path: Vec<u8>,
    label: u32,
}

#[derive(Debug)]
struct ExitRecord {
    source_page: usize,
    source_pc: usize,
    source_path: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

#[test]
fn resolves_and_executes_real_game_calls_and_exits() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest_path = root.join("testdata/lsb_manifest.json");
    let lsb_dir = root.join("testdata/lsb");

    let manifest_data = fs::read(&manifest_path).expect("failed to read LSB manifest");

    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&manifest_data).expect("invalid manifest JSON");

    assert_eq!(manifest.len(), 118);

    let mut scripts = Vec::with_capacity(manifest.len());
    let mut calls = Vec::new();
    let mut exits = Vec::new();

    for (expected_index, entry) in manifest.iter().enumerate() {
        assert_eq!(
            entry.archive_index, expected_index,
            "manifest order mismatch"
        );

        let full_path = decode_hex(&entry.path_cp932_hex);
        let basename = decode_hex(&entry.basename_cp932_hex);

        assert!(!full_path.is_empty());
        assert!(!basename.is_empty());

        let file_path = lsb_dir.join(&entry.extracted_filename);
        let data = fs::read(&file_path).unwrap_or_else(|e| {
            panic!(
                "failed to read {:?} ({:?}): {}",
                file_path, entry.archive_path, e
            )
        });

        let script = LsbScript::parse(&data)
            .unwrap_or_else(|e| panic!("LSB parse failed: {:?}: {}", entry.archive_path, e));

        let commands = script
            .parse_commands()
            .unwrap_or_else(|e| panic!("command parse failed: {:?}: {}", entry.archive_path, e));

        for (pc, command) in commands.iter().enumerate() {
            match command.header.command_type {
                CommandType::Call => {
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

                    calls.push(CallRecord {
                        source_page: expected_index,
                        source_pc: pc,
                        source_path: entry.archive_path.clone(),
                        target_path: target_path.unwrap_or_else(|| {
                            panic!("Call Page missing: {:?} PC {}", entry.archive_path, pc)
                        }),
                        label: label.unwrap_or_else(|| {
                            panic!("Call Label missing: {:?} PC {}", entry.archive_path, pc)
                        }),
                    });
                }

                CommandType::Exit => {
                    exits.push(ExitRecord {
                        source_page: expected_index,
                        source_pc: pc,
                        source_path: entry.archive_path.clone(),
                    });
                }

                _ => {}
            }
        }

        scripts.push((full_path, basename, script));
    }

    let project =
        VmProject::from_scripts_with_basenames(scripts).expect("failed to build real game project");

    assert_eq!(project.page_count(), 118);

    // --------------------------------------------------
    // Scan real Calls with non-empty Result destinations.
    // --------------------------------------------------
    println!();
    println!("========== NON-EMPTY CALL RESULT SCAN ==========");

    let mut result_call_count = 0usize;
    let mut printed_result_calls = 0usize;

    for source_index in 0..project.page_count() {
        let source_page = project.page(source_index).unwrap();

        for pc_index in 0..source_page.program.instruction_count() {
            let pc = VmPc(pc_index);
            let instruction = source_page.program.instruction(pc).unwrap();

            if instruction.header.command_type != CommandType::Call {
                continue;
            }

            let mut target_path: Option<Vec<u8>> = None;
            let mut target_label: Option<u32> = None;
            let mut result_name: Option<Vec<u8>> = None;

            for field in &instruction.fields {
                match (field.name, &field.value) {
                    ("Page", lm_wasm_probe::lsb::CommandFieldValue::Bytes(value)) => {
                        target_path = Some(value.clone());
                    }
                    ("Label", lm_wasm_probe::lsb::CommandFieldValue::U32(value)) => {
                        target_label = Some(*value);
                    }
                    ("Result", lm_wasm_probe::lsb::CommandFieldValue::Bytes(value)) => {
                        result_name = Some(value.clone());
                    }
                    _ => {}
                }
            }

            let result_name = result_name.unwrap_or_default();
            if result_name.is_empty() {
                continue;
            }

            result_call_count += 1;

            if printed_result_calls >= 40 {
                continue;
            }

            let target_path = target_path.unwrap_or_default();
            let target_label = target_label.unwrap_or(0);
            let target_page_index = project.find_page(&target_path);

            println!();
            println!("--- RESULT CALL #{} ---", result_call_count);
            println!("SOURCE PAGE: {}", source_index);
            println!("SOURCE PC: {}", pc_index);
            println!(
                "RESULT VARIABLE: {:?}",
                String::from_utf8_lossy(&result_name)
            );
            println!("TARGET PATH BYTES: {:?}", target_path);
            println!("TARGET LABEL: {}", target_label);

            match target_page_index {
                Some(target_index) => {
                    println!("TARGET PAGE INDEX: {}", target_index);

                    let target_page = project.page(target_index).unwrap();
                    match target_page.program.instruction(VmPc(target_label as usize)) {
                        Some(target_instruction) => {
                            println!(
                                "TARGET COMMAND TYPE: {:?}",
                                target_instruction.header.command_type
                            );
                            println!("TARGET COMMAND FIELDS: {:#?}", target_instruction.fields);
                        }
                        None => println!("TARGET INSTRUCTION: MISSING"),
                    }
                }
                None => println!("TARGET PAGE: NOT FOUND"),
            }

            println!("CALL FIELDS: {:#?}", instruction.fields);
            printed_result_calls += 1;
        }
    }

    println!();
    println!("Total Calls with non-empty Result: {}", result_call_count);
    println!("Printed candidates: {}", printed_result_calls);

    // Inspect the shared non-zero-label Call target.
    println!();
    println!("========== PAGE 57 LABEL 16 RETURN-PATH INSPECTION ==========");

    let target = project.page(57).expect("page 57 missing");

    // Temporary: inspect the exact expression encoding at Page 57 PC 34.
    println!("\\n========== PAGE 57 PC 34 RAW EXPRESSION ==========");
    let pc34 = target
        .program
        .instruction(VmPc(34))
        .expect("page 57 PC 34 missing");
    println!("COMMAND TYPE: {:?}", pc34.header.command_type);
    println!("FIELDS: {:#?}", pc34.fields);
    println!("TARGET PATH BYTES: {:?}", target.path);
    println!(
        "TARGET COMMAND COUNT: {}",
        target.program.instruction_count()
    );

    let end = target.program.instruction_count().min(96);

    for pc_index in 0..end {
        let instruction = target.program.instruction(VmPc(pc_index)).unwrap();
        let kind = instruction.header.command_type;

        println!("PC={:04} TYPE={:?}", pc_index, kind);

        if matches!(
            kind,
            CommandType::Calc
                | CommandType::Exit
                | CommandType::Jump
                | CommandType::Call
                | CommandType::VarNew
                | CommandType::VarDel
                | CommandType::Terminate
        ) {
            println!("{:#?}", instruction.fields);
        }
    }

    println!();
    println!("========== ALL EXIT COMMANDS IN PAGE 57 ==========");

    let mut exit_count = 0usize;
    for pc_index in 0..target.program.instruction_count() {
        let instruction = target.program.instruction(VmPc(pc_index)).unwrap();

        if instruction.header.command_type == CommandType::Exit {
            exit_count += 1;
            println!("EXIT PC={}", pc_index);
            println!("{:#?}", instruction.fields);
        }
    }

    println!("PAGE 57 EXIT COUNT: {}", exit_count);

    println!();
    println!("========== CALLER PAGE 49 / PAGE 51 INSPECTION ==========");

    for (page_index, start_pc, end_pc) in
        [(49usize, 45usize, 100usize), (51usize, 22usize, 100usize)]
    {
        let page = project.page(page_index).expect("caller page missing");

        println!("\n========== PAGE {} ==========", page_index);
        println!("PATH BYTES: {:?}", page.path);
        println!("COMMAND COUNT: {}", page.program.instruction_count());

        let end = page.program.instruction_count().min(end_pc);

        for pc_index in start_pc..end {
            let instruction = page.program.instruction(VmPc(pc_index)).unwrap();

            println!(
                "\nPC={:04} TYPE={:?}",
                pc_index, instruction.header.command_type
            );
            println!("{:#?}", instruction.fields);
        }
    }

    println!("========== CALLER INSPECTION END ==========");
    assert_eq!(calls.len(), 3831);
    assert_eq!(exits.len(), 581);

    // --------------------------------------------------
    // Targeted real-game regression: 0092_イベント.lsb PC 385.
    // The command and expressions are parsed from the real LSB.
    // __src is seeded explicitly because this test starts at PC 385.
    // --------------------------------------------------

    let source_page = project.page(92).expect("page 92 missing");
    let source_path = source_page.path.clone();
    let instruction = source_page
        .program
        .instruction(VmPc(385))
        .expect("page 92 PC 385 missing");

    assert_eq!(instruction.header.command_type, CommandType::Call);

    let target_path = instruction
        .fields
        .iter()
        .find_map(|field| {
            if field.name == "Page" {
                if let CommandFieldValue::Bytes(value) = &field.value {
                    return Some(value.clone());
                }
            }
            None
        })
        .expect("PC 385 Page field missing");

    let target_label = instruction
        .fields
        .iter()
        .find_map(|field| {
            if field.name == "Label" {
                if let CommandFieldValue::U32(value) = &field.value {
                    return Some(*value);
                }
            }
            None
        })
        .expect("PC 385 Label field missing");

    assert_eq!(target_label, 66);

    let expected_target_page = project
        .find_page(&target_path)
        .expect("PC 385 target page missing");

    let mut targeted_runtime = VmProjectRuntime::new_at(project.clone(), &source_path, 385)
        .expect("failed to create runtime at page 92 PC 385");

    // Explicit test input: IsDelimiter("?", __src, 1) must be true.
    targeted_runtime
        .eval_context_mut()
        .set(b"__src".to_vec(), EvalValue::String(b"?abcdef".to_vec()));

    match targeted_runtime.step() {
        ProjectStepOutcome::CallEntered {
            from_page,
            from,
            to_page,
            target,
        } => {
            assert_eq!(from_page, 92);
            assert_eq!(from.0, 385);
            assert_eq!(to_page, expected_target_page);
            assert_eq!(target, VmPc(66));
        }
        other => panic!("PC 385 targeted Call did not enter: {:?}", other),
    }

    assert_eq!(targeted_runtime.call_depth(), 1);

    match targeted_runtime.eval_context().get(b"@ParamStr") {
        Some(EvalValue::Array(values)) => {
            assert_eq!(
                values,
                &vec![EvalValue::String(b"abcdef".to_vec())],
                "PC 385 Copy(__src, 2, Length(__src)) produced wrong parameter"
            );
        }
        other => panic!("unexpected @ParamStr after PC 385 Call: {:?}", other),
    }

    // --------------------------------------------------
    // Real-game successful Call -> Exit -> Caller return.
    //
    // Source: page 91, PC 29
    // Target: page 75, label 0
    // Exit condition: Exists("システムメニュー")
    //
    // The object is explicitly seeded because new_at()
    // starts after the caller's preceding initialization.
    // --------------------------------------------------

    let return_source = project.page(91).expect("return source page 91 missing");
    let return_source_path = return_source.path.clone();

    let return_target = project.page(75).expect("return target page 75 missing");

    let mut return_runtime = VmProjectRuntime::new_at(project.clone(), &return_source_path, 29)
        .expect("failed to create successful-return runtime");

    // CP932 bytes for システムメニュー, copied from the real Exit.Calc.
    let system_menu_name: Vec<u8> = vec![
        131, 86, 131, 88, 131, 101, 131, 128, 131, 129, 131, 106, 131, 133, 129, 91,
    ];

    return_runtime
        .eval_context_mut()
        .register_object(system_menu_name.clone());

    assert!(
        return_runtime
            .eval_context()
            .object_exists(&system_menu_name),
        "test fixture failed to register システムメニュー"
    );

    // Step 1: execute the real Call at page 91 PC 29.
    match return_runtime.step() {
        ProjectStepOutcome::CallEntered {
            from_page,
            from,
            to_page,
            target,
        } => {
            assert_eq!(from_page, 91);
            assert_eq!(from, VmPc(29));
            assert_eq!(to_page, 75);
            assert_eq!(to_page, project.find_page(&return_target.path).unwrap());
            assert_eq!(target, VmPc(0));
        }
        other => panic!("expected CallEntered at page 91 PC 29, got {:?}", other),
    }

    assert_eq!(return_runtime.call_depth(), 1);
    assert_eq!(return_runtime.current_page_index(), Some(75));
    assert_eq!(return_runtime.pc(), Some(VmPc(0)));

    // Step 2: Exists("システムメニュー") is now true,
    // so the real target Exit must return to caller PC 30.
    match return_runtime.step() {
        ProjectStepOutcome::Returned {
            from_page,
            from,
            to_page,
            target,
        } => {
            assert_eq!(from_page, 75);
            assert_eq!(from, VmPc(0));
            assert_eq!(to_page, 91);
            assert_eq!(target, VmPc(30));
        }
        other => panic!("expected successful Exit return, got {:?}", other),
    }

    assert_eq!(return_runtime.call_depth(), 0);
    assert_eq!(return_runtime.current_page_index(), Some(91));
    assert_eq!(return_runtime.pc(), Some(VmPc(30)));

    // The Call had no Result target and no previous special variables.
    assert!(
        return_runtime.eval_context().get(b"@ParamStr").is_none(),
        "@ParamStr was not restored after return"
    );
    assert!(
        return_runtime.eval_context().get(b"@Result").is_none(),
        "@Result was not restored after return"
    );

    println!("Real-game successful Call -> Exit -> Caller: passed");
    println!("Source: page 91 PC 29");
    println!("Target: page 75 PC 0");
    println!("Return: page 91 PC 30");
    println!("Call depth after return: 0");
    println!("@ParamStr/@Result restoration: passed");

    println!("Targeted PC 385 Call: passed");
    println!("Target page index: {}", expected_target_page);
    println!("Target label: {}", target_label);
    println!("Injected __src: ?abcdef");
    println!("Computed @ParamStr[0]: abcdef");

    println!("Pages: {}", project.page_count());
    println!("Call commands: {}", calls.len());
    println!("Exit commands: {}", exits.len());

    // --------------------------------------------------
    // Phase 1: Validate every Call target and label.
    // --------------------------------------------------

    let mut exact_targets = 0usize;

    for (index, call) in calls.iter().enumerate() {
        let target_page = project.find_page(&call.target_path).unwrap_or_else(|| {
            panic!(
                "Call target is not an exact full-path match: #{} source={:?} pc={} target={}",
                index,
                call.source_path,
                call.source_pc,
                hex(&call.target_path)
            )
        });

        let target = project.page(target_page).unwrap();

        let label = usize::try_from(call.label).expect("Call label does not fit usize");

        assert!(
            label < target.program.instruction_count(),
            "Call label out of range: #{} source={:?} pc={} target={:?} label={} count={}",
            index,
            call.source_path,
            call.source_pc,
            target.path,
            label,
            target.program.instruction_count()
        );

        exact_targets += 1;
    }

    assert_eq!(exact_targets, 3831);

    // --------------------------------------------------

    // Phase 2: Sample real Call execution.
    // Phase 1 above still validates all Call targets and labels.

    let mut call_samples = Vec::<usize>::new();

    if !calls.is_empty() {
        let last = calls.len() - 1;
        for slot in 0..=8 {
            let index = slot * last / 8;
            if !call_samples.contains(&index) {
                call_samples.push(index);
            }
        }

        // Include all direct Call -> Exit targets.
        for (index, call) in calls.iter().enumerate() {
            let page_index = project.find_page(&call.target_path).unwrap();
            let label = usize::try_from(call.label).unwrap();
            let instruction = project
                .page(page_index)
                .unwrap()
                .program
                .instruction(VmPc(label))
                .unwrap();

            if instruction.header.command_type == CommandType::Exit
                && !call_samples.contains(&index)
            {
                call_samples.push(index);
            }
        }
    }

    call_samples.sort_unstable();

    let mut sampled_entered = 0usize;
    let mut sampled_unsupported = 0usize;
    let mut sampled_false = 0usize;
    let mut direct_exit_targets = 0usize;
    let mut direct_returns = 0usize;
    let mut direct_exit_unsupported = 0usize;
    let mut direct_exit_false = 0usize;

    for &index in &call_samples {
        let call = &calls[index];
        let source = project.page(call.source_page).unwrap();
        let mut runtime =
            VmProjectRuntime::new_at(project.clone(), &source.path, call.source_pc).unwrap();

        match runtime.step() {
            ProjectStepOutcome::CallEntered {
                from_page,
                from,
                to_page,
                target,
            } => {
                let expected_page = project.find_page(&call.target_path).unwrap();
                assert_eq!(from_page, call.source_page);
                assert_eq!(from.0, call.source_pc);
                assert_eq!(to_page, expected_page);
                assert_eq!(target.0, call.label as usize);
                assert_eq!(runtime.current_page_index(), Some(expected_page));
                assert_eq!(runtime.pc(), Some(VmPc(call.label as usize)));
                assert_eq!(runtime.call_depth(), 1);
                sampled_entered += 1;

                let instruction = project
                    .page(expected_page)
                    .unwrap()
                    .program
                    .instruction(VmPc(call.label as usize))
                    .unwrap();

                if instruction.header.command_type == CommandType::Exit {
                    direct_exit_targets += 1;

                    // Temporary diagnostics for all sampled real Call -> Exit candidates.
                    let exit_instruction = instruction;

                    println!();
                    println!("========== DIRECT CALL -> EXIT CANDIDATE ==========");
                    println!("CALL SOURCE PAGE: {}", call.source_page);
                    println!("CALL SOURCE PC: {}", call.source_pc);
                    println!(
                        "CALL TARGET PATH: {}",
                        String::from_utf8_lossy(&call.target_path)
                    );
                    println!("CALL TARGET LABEL: {}", call.label);
                    println!("TARGET PAGE INDEX: {}", expected_page);

                    println!("CALL INSTRUCTION FIELDS:");
                    println!(
                        "{:#?}",
                        source
                            .program
                            .instruction(VmPc(call.source_pc))
                            .expect("sampled Call instruction missing")
                            .fields
                    );

                    println!("EXIT INSTRUCTION FIELDS:");
                    println!("{:#?}", exit_instruction.fields);

                    match runtime.step() {
                        ProjectStepOutcome::Returned {
                            from_page,
                            from,
                            to_page,
                            target,
                        } => {
                            assert_eq!(from_page, expected_page);
                            assert_eq!(from.0, call.label as usize);
                            assert_eq!(to_page, call.source_page);
                            assert_eq!(target.0, call.source_pc + 1);
                            assert_eq!(runtime.call_depth(), 0);

                            if runtime.status() != ProjectVmStatus::Halted {
                                assert_eq!(runtime.current_page_index(), Some(call.source_page));
                                assert_eq!(runtime.pc(), Some(VmPc(call.source_pc + 1)));
                            }
                            direct_returns += 1;
                        }
                        ProjectStepOutcome::Blocked { reason } => {
                            assert!(
                                reason.contains("unsupported Exit condition"),
                                "unexpected Exit block: {}",
                                reason
                            );
                            direct_exit_unsupported += 1;
                        }
                        ProjectStepOutcome::Executed {
                            page,
                            pc,
                            command_type: CommandType::Exit,
                        } => {
                            assert_eq!(page, expected_page);
                            assert_eq!(pc.0, call.label as usize);
                            assert_eq!(runtime.call_depth(), 1);
                            assert_eq!(runtime.current_page_index(), Some(expected_page));

                            if runtime.status() != ProjectVmStatus::Halted {
                                assert_eq!(runtime.pc(), Some(VmPc(call.label as usize + 1)));
                            }

                            direct_exit_false += 1;
                        }
                        other => panic!("unexpected direct Exit outcome: {:?}", other),
                    }
                }
            }
            ProjectStepOutcome::Blocked { reason } => {
                assert!(
                    reason.contains("unsupported Call condition")
                        || reason.contains("Call parameter"),
                    "unexpected Call block: {}",
                    reason
                );
                assert_eq!(runtime.call_depth(), 0);
                sampled_unsupported += 1;
            }
            ProjectStepOutcome::Executed {
                command_type: CommandType::Call,
                ..
            } => sampled_false += 1,
            other => panic!("unexpected sampled Call outcome: {:?}", other),
        }
    }

    assert_eq!(
        sampled_entered + sampled_unsupported + sampled_false,
        call_samples.len()
    );

    // Phase 3: Sample real Exit execution.

    let mut exit_samples = Vec::<usize>::new();
    if !exits.is_empty() {
        let last = exits.len() - 1;
        for slot in 0..=8 {
            let index = slot * last / 8;
            if !exit_samples.contains(&index) {
                exit_samples.push(index);
            }
        }
    }
    exit_samples.sort_unstable();

    let mut sampled_top_level_exit = 0usize;
    let mut sampled_exit_unsupported = 0usize;
    let mut sampled_false_exits = 0usize;

    for &index in &exit_samples {
        let exit = &exits[index];
        let source = project.page(exit.source_page).unwrap();
        let mut runtime =
            VmProjectRuntime::new_at(project.clone(), &source.path, exit.source_pc).unwrap();

        match runtime.step() {
            ProjectStepOutcome::HaltedByExit { page, pc } => {
                assert_eq!(page, exit.source_page);
                assert_eq!(pc.0, exit.source_pc);
                assert_eq!(runtime.status(), ProjectVmStatus::Halted);
                sampled_top_level_exit += 1;
            }
            ProjectStepOutcome::Blocked { reason } => {
                assert!(
                    reason.contains("unsupported Exit condition"),
                    "unexpected Exit block: {}",
                    reason
                );
                sampled_exit_unsupported += 1;
            }
            ProjectStepOutcome::Executed {
                command_type: CommandType::Exit,
                ..
            } => sampled_false_exits += 1,
            other => panic!("unexpected sampled Exit outcome: {:?}", other),
        }
    }

    assert_eq!(
        sampled_top_level_exit + sampled_exit_unsupported + sampled_false_exits,
        exit_samples.len()
    );

    println!();
    println!("========== STATIC CORPUS VALIDATION ==========");
    println!("Exact Call target paths: {}", exact_targets);
    println!("All Call labels in range: {}", exact_targets);
    println!("Total Call commands: {}", calls.len());
    println!("Total Exit commands: {}", exits.len());

    println!();
    println!("========== SAMPLED CALL EXECUTION ==========");
    println!("Call samples: {}", call_samples.len());
    println!("Call entered: {}", sampled_entered);
    println!(
        "Call blocked (condition/parameter context): {}",
        sampled_unsupported
    );
    println!("Call false conditions: {}", sampled_false);

    println!();
    println!("========== DIRECT CALL / EXIT RETURN ==========");
    println!("Calls targeting Exit directly: {}", direct_exit_targets);
    println!("Successful returns: {}", direct_returns);
    println!(
        "Unsupported target Exit conditions: {}",
        direct_exit_unsupported
    );
    println!("False target Exit conditions: {}", direct_exit_false);

    println!();
    println!("========== SAMPLED EXIT EXECUTION ==========");
    println!("Exit samples: {}", exit_samples.len());
    println!("Top-level Exit halted: {}", sampled_top_level_exit);
    println!("Unsupported Exit conditions: {}", sampled_exit_unsupported);
    println!("Exit false conditions: {}", sampled_false_exits);

    assert_eq!(
        direct_returns + direct_exit_unsupported + direct_exit_false,
        direct_exit_targets
    );
}
