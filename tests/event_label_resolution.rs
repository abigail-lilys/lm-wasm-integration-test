// SPDX-License-Identifier: GPL-3.0-or-later
//! 事件目标 `页.lsc:标签` 的标签名可能全是数字（如 00000443）。必须按标签名解析，不能当十进制 pc。
//! 回归：敌方血量框的“删除”定时器回调 0000012E.lsc:00000443 曾落到 pc 443（回復弹字分派），
//! 导致血量框永不删除、并反复弹出 +0。
use lm_wasm_probe::lsb::LsbScript;
use lm_wasm_probe::vm_project::{VmProject, VmProjectRuntime};
use serde::Deserialize;
use std::{fs, path::PathBuf};

#[derive(Deserialize)]
struct M {
    path_cp932_hex: String,
    basename_cp932_hex: String,
    extracted_filename: String,
}
fn hx(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn digit_only_label_names_resolve_by_name_not_pc() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let m: Vec<M> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();
    let mut scripts = Vec::new();
    let mut entry = None;
    for e in &m {
        let path = hx(&e.path_cp932_hex);
        let data = fs::read(root.join("testdata/lsb").join(&e.extracted_filename)).unwrap();
        scripts.push((
            path.clone(),
            hx(&e.basename_cp932_hex),
            LsbScript::parse(&data).unwrap(),
        ));
        if e.extracted_filename == "0034_START.lsb" {
            entry = Some(path);
        }
    }
    let project = VmProject::from_scripts_with_basenames(scripts).unwrap();
    let page = project
        .pages()
        .iter()
        .find(|p| p.basename == b"0000012E.lsb")
        .expect("page 0000012E");

    let mut checked = 0;
    for label in ["00000443", "00000444", "00000429"] {
        let expected = page
            .find_label(label.as_bytes())
            .unwrap_or_else(|| panic!("label {label} missing"));
        let as_decimal: usize = label.parse().unwrap();
        assert_ne!(
            expected, as_decimal,
            "label {label}: the test needs a label whose pc differs from its decimal value"
        );
        let mut rt = VmProjectRuntime::new(project.clone(), entry.as_ref().unwrap()).unwrap();
        rt.invoke_event_target(format!("0000012E.lsc:{label}").as_bytes())
            .unwrap();
        assert_eq!(
            rt.pc().map(|p| p.0),
            Some(expected),
            "event target {label} must land on its Label command"
        );
        checked += 1;
    }
    assert_eq!(checked, 3);

    // 没有标签的整页目标仍从页首执行；缺失标签仍报错
    let mut rt = VmProjectRuntime::new(project.clone(), entry.as_ref().unwrap()).unwrap();
    rt.invoke_event_target("0000012E.lsc".as_bytes()).unwrap();
    assert_eq!(rt.pc().map(|p| p.0), Some(0));
    assert!(rt
        .invoke_event_target("0000012E.lsc:0000FFFF".as_bytes())
        .is_err());
}
