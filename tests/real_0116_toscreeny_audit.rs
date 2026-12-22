use lm_wasm_probe::lsb::{
    CommandFieldValue, CommandType, LiveParser, LsbScript, OpeDataType, ParamValue,
};
use lm_wasm_probe::vm_eval::{evaluate, EvalContext, EvalError, EvalValue};
use lm_wasm_probe::vm_ir::VmPc;
use lm_wasm_probe::vm_project::{ProjectStepOutcome, VmProject, VmProjectRuntime};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    path_cp932_hex: String,
    basename_cp932_hex: String,
    extracted_filename: String,
}

fn decode_hex(input: &str) -> Vec<u8> {
    (0..input.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&input[i..i + 2], 16).unwrap())
        .collect()
}

fn load_real_project_and_scripts() -> (
    VmProject,
    Vec<u8>,
    Vec<lm_wasm_probe::lsb::Command>,
    Vec<lm_wasm_probe::lsb::Command>,
) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    let mut scripts = Vec::with_capacity(manifest.len());
    let mut path_0115 = None;
    let mut cmds_0115 = None;
    let mut cmds_0116 = None;

    for entry in &manifest {
        let path = decode_hex(&entry.path_cp932_hex);
        let basename = decode_hex(&entry.basename_cp932_hex);
        let data = fs::read(root.join("testdata/lsb").join(&entry.extracted_filename)).unwrap();
        let script = LsbScript::parse(&data).unwrap();
        if entry.extracted_filename == "0115_メッセージボックス作成.lsb" {
            path_0115 = Some(path.clone());
            cmds_0115 = Some(script.parse_commands().unwrap());
        } else if entry.extracted_filename == "0116_メッセージボックス座標.lsb" {
            cmds_0116 = Some(script.parse_commands().unwrap());
        }
        scripts.push((path, basename, script));
    }

    let project = VmProject::from_scripts_with_basenames(scripts).unwrap();
    (
        project,
        path_0115.unwrap(),
        cmds_0115.unwrap(),
        cmds_0116.unwrap(),
    )
}

fn parser_field<'a>(cmd: &'a lm_wasm_probe::lsb::Command, name: &str) -> &'a LiveParser {
    cmd.fields
        .iter()
        .find_map(|f| match (f.name, &f.value) {
            (n, CommandFieldValue::LiveParser(p)) if n == name => Some(p),
            _ => None,
        })
        .unwrap()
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

#[test]
fn audit_real_0116_toscreeny_commands_and_snapshot() {
    let (project, path_0115, cmds_0115, cmds_0116) = load_real_project_and_scripts();
    let main_name = messagebox_name();
    let base_name = messagebox_base_name();

    // 1. 审计 0116 命令流中的两处 ToScreenY(0x24) 真实上下文
    assert_eq!(cmds_0116.len(), 26);
    assert_eq!(cmds_0116[11].header.command_type, CommandType::Calc);
    assert_eq!(cmds_0116[20].header.command_type, CommandType::SetProp);
    assert_eq!(cmds_0116[25].header.command_type, CommandType::SetProp);

    let pc11_calc = parser_field(&cmds_0116[11], "Calc");
    assert_eq!(pc11_calc.entries.len(), 5);
    assert_eq!(pc11_calc.entries[1].func, Some(0x24));
    assert_eq!(pc11_calc.entries[1].name, b"____1");
    assert_eq!(pc11_calc.entries[1].operands.len(), 2);
    assert_eq!(pc11_calc.entries[1].operands[0].type_id, 0); // PARAM_VAR
    assert!(
        matches!(&pc11_calc.entries[1].operands[0].value, ParamValue::StringBytes(b) if b == &base_name)
    );
    assert_eq!(pc11_calc.entries[1].operands[1].type_id, 1); // PARAM_INT
    assert!(matches!(
        pc11_calc.entries[1].operands[1].value,
        ParamValue::Int(0)
    ));
    assert_eq!(pc11_calc.entries[4].type_id, OpeDataType::To as u8);
    assert_eq!(pc11_calc.entries[4].name, b"y");

    let pc25_prop = parser_field(&cmds_0116[25], "ObjProp");
    let pc25_val = parser_field(&cmds_0116[25], "Value");
    assert_eq!(
        evaluate(pc25_prop, &mut EvalContext::new()).unwrap(),
        EvalValue::Int(4)
    ); // PR_TOP
    assert_eq!(pc25_val.entries[2].func, Some(0x24));
    assert_eq!(pc25_val.entries[2].name, b"____2");
    assert_eq!(pc25_val.entries[2].operands.len(), 2);
    assert_eq!(pc25_val.entries[2].operands[0].type_id, 0); // PARAM_VAR
    assert!(
        matches!(&pc25_val.entries[2].operands[0].value, ParamValue::StringBytes(b) if b == &main_name)
    );
    assert_eq!(pc25_val.entries[2].operands[1].type_id, 1); // PARAM_INT
    assert!(matches!(
        pc25_val.entries[2].operands[1].value,
        ParamValue::Int(0)
    ));

    // 2. 用真实 0115 (標準) 创建路径构建组件属性快照：
    //    显式注入 0115 PC0/PC1 缺失的调用前宿主状态 (__pr="", __vis=false, StatusFontName="")
    let mut runtime = VmProjectRuntime::new_at(project, &path_0115, 7).unwrap();
    {
        let ctx = runtime.eval_context_mut();
        ctx.set(b"StatusFontName".to_vec(), EvalValue::String(Vec::new()));
        ctx.set(b"__pr".to_vec(), EvalValue::String(Vec::new()));
        ctx.set(b"__vis".to_vec(), EvalValue::Bool(false));
    }
    assert!(matches!(
        runtime.step(),
        ProjectStepOutcome::Executed {
            pc: VmPc(7),
            command_type: CommandType::BoxNew,
            ..
        }
    ));
    assert!(matches!(
        runtime.step(),
        ProjectStepOutcome::Executed {
            pc: VmPc(8),
            command_type: CommandType::MesNew,
            ..
        }
    ));
    // 执行 0115 PC111-112：写入全局变量 メッセージボックス 与 メッセージボックス土台
    assert_eq!(
        evaluate(
            parser_field(&cmds_0115[111], "Calc"),
            runtime.eval_context_mut()
        )
        .unwrap(),
        EvalValue::String(main_name.clone())
    );
    assert_eq!(
        evaluate(
            parser_field(&cmds_0115[112], "Calc"),
            runtime.eval_context_mut()
        )
        .unwrap(),
        EvalValue::String(base_name.clone())
    );

    // 验证真实快照中的 PR_PARENT 与 PR_TOP
    assert_eq!(
        runtime.eval_context().get_object_property(&base_name, 1),
        Some(&EvalValue::String(Vec::new()))
    );
    assert_eq!(
        runtime.eval_context().get_object_property(&base_name, 4),
        Some(&EvalValue::Int(450))
    );
    assert_eq!(
        runtime.eval_context().get_object_property(&base_name, 6),
        Some(&EvalValue::Int(150))
    );
    assert_eq!(
        runtime.eval_context().get_object_property(&main_name, 1),
        Some(&EvalValue::String(base_name.clone()))
    );
    assert_eq!(
        runtime.eval_context().get_object_property(&main_name, 4),
        Some(&EvalValue::Int(10))
    );

    // 3. 在真实快照上执行 0116 PC11 的 ToScreenY 与完整 Calc
    let pc11_toscreeny_only = LiveParser {
        entries: vec![pc11_calc.entries[1].clone()],
    };
    assert_eq!(
        evaluate(&pc11_toscreeny_only, runtime.eval_context_mut()).unwrap(),
        EvalValue::Int(450)
    );
    assert_eq!(
        evaluate(pc11_calc, runtime.eval_context_mut()).unwrap(),
        EvalValue::Float(525.0) // 450 + 150 / 2.0
    );
    assert_eq!(
        runtime.eval_context().get(b"y"),
        Some(&EvalValue::Float(525.0))
    );

    // 4. 在真实快照上执行 0116 PC25 的 ToScreenY(メッセージボックス, 0)
    let pc25_toscreeny_only = LiveParser {
        entries: vec![pc25_val.entries[2].clone()],
    };
    assert_eq!(
        evaluate(&pc25_toscreeny_only, runtime.eval_context_mut()).unwrap(),
        EvalValue::Int(460) // 10 (メッセージボックス) + 450 (メッセージボックス土台)
    );

    // 5. 完整求值 0116 PC25 SetProp.Value 需要 名前ラベル 的 PR_HEIGHT（由宿主 .gal 素材尺寸提供，不可靠快照缺此状态）
    // 模拟 0092 PC368 已创建 名前ラベル，但宿主尚未提供素材高度。
    let name_label = match &pc25_val.entries[0].operands[0].value {
        ParamValue::StringBytes(b) => b.clone(),
        _ => unreachable!(),
    };
    runtime
        .eval_context_mut()
        .register_object(name_label.clone());

    assert_eq!(
        evaluate(pc25_val, runtime.eval_context_mut()).unwrap(),
        EvalValue::Int(450) // 460 - 10 - default PR_HEIGHT(0)
    );

    // 宿主补入 .gal 高度后，验证 PC25 算式传播。
    // 0116 PC25 应写出 460 - 10 - height。
    runtime
        .eval_context_mut()
        .set_object_property(&name_label, 1, EvalValue::String(Vec::new()));
    runtime
        .eval_context_mut()
        .set_object_property(&name_label, 6, EvalValue::Int(24));
    let final_top = evaluate(pc25_val, runtime.eval_context_mut()).unwrap();
    assert_eq!(final_top, EvalValue::Int(426)); // 460 - 10 - 24
    runtime
        .eval_context_mut()
        .set_object_property(&name_label, 4, final_top);
    assert_eq!(
        runtime.eval_context().get_object_property(&name_label, 4),
        Some(&EvalValue::Int(426))
    );
}
