// SPDX-License-Identifier: GPL-3.0-or-later
//! L4 步骤 D2 特征测试：标题菜单 6 项各自经由通用事件入口分派后落在哪里。
//! 现阶段只断言 choose 成功且不 blocked，并打印落点；真实落点确认后再收紧断言。
use lm_wasm_probe::wasm_api::LmVm;
use serde::Deserialize;
use std::{fs, path::PathBuf};

#[derive(Deserialize)]
struct E {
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

fn inject_txt(vm: &mut LmVm, root: &std::path::Path) {
    fn walk(dir: &std::path::Path, base: &std::path::Path, out: &mut Vec<(String, PathBuf)>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_dir() {
                walk(&p, base, out);
            } else if p.file_name().map_or(false, |n| n != "index.json") {
                let rel = p
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('/', "\\");
                out.push((rel, p));
            }
        }
    }
    let dir = root.join("testdata/txt");
    let mut files = Vec::new();
    walk(&dir, &dir, &mut files);
    for (rel, p) in &files {
        vm.add_tsv(&encoding_rs::SHIFT_JIS.encode(rel).0, &fs::read(p).unwrap());
    }
}

fn new_vm() -> LmVm {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let m: Vec<E> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();
    let mut vm = LmVm::new();
    let mut entry = None;
    for e in &m {
        let path = hx(&e.path_cp932_hex);
        let data = fs::read(root.join("testdata/lsb").join(&e.extracted_filename)).unwrap();
        vm.add_page(&path, &hx(&e.basename_cp932_hex), &data);
        if e.extracted_filename == "0034_START.lsb" {
            entry = Some(path);
        }
    }
    vm.set_host_var_candidates(&fs::read_to_string(root.join("testdata/host_vars.hex")).unwrap());
    inject_txt(&mut vm, &root);
    vm.start_session(&entry.unwrap()).unwrap();
    vm
}

const ITEMS: [&str; 6] = [
    "はじめから",
    "続きから",
    "シーン回想",
    "お世話モード",
    "オプション",
    "プログラム終了",
];

fn status_of(raw: &str) -> (String, String, u64, serde_json::Value) {
    let v: serde_json::Value = serde_json::from_str(raw).unwrap();
    (
        v["status"].as_str().unwrap_or("").to_string(),
        v["page"].as_str().unwrap_or("?").to_string(),
        v["pc"].as_u64().unwrap_or(0),
        v,
    )
}

#[test]
fn diag_load_menu_text() {
    let mut vm = new_vm();
    let mut at_menu = false;
    for _ in 0..40 {
        let raw = vm.step_session(6000, true).unwrap();
        let (status, ..) = status_of(&raw);
        match status.as_str() {
            "need_choice" => {
                at_menu = true;
                break;
            }
            "wait_click" => vm.advance().unwrap(),
            "waiting_time" => vm.advance_time(6000).unwrap(),
            _ => {}
        }
    }
    assert!(at_menu);
    vm.choose("続きから").unwrap();
    let mut landed = String::new();
    for _ in 0..6 {
        let raw = vm.step_session(3000, true).unwrap();
        let (status, page, pc, v) = status_of(&raw);
        landed = format!("{status} {page} pc={pc} items={}", v["menu_items"]);
        match status.as_str() {
            "need_choice" | "blocked" | "halted" | "need_input" | "need_action" => break,
            "wait_click" => vm.advance().unwrap(),
            "waiting_time" => vm.advance_time(6000).unwrap(),
            _ => {}
        }
    }
    println!("[DIAG] landed: {landed}");
    let objs = vm.session_objects().unwrap();
    let v: serde_json::Value = serde_json::from_str(&objs).unwrap();
    let names: Vec<String> = v
        .as_object()
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default();
    println!("[DIAG] objects: {names:?}");
    let m = &v["ロードメニュー"];
    println!("[DIAG] ロードメニュー PR_TEXT = {}", m["PR_TEXT"]);
    println!(
        "[DIAG] ロードメニュー PR_NAME = {} PR_PARENT = {}",
        m["PR_NAME"], m["PR_PARENT"]
    );
    for name in ["SS", "pri", "@Result", "i", "S"] {
        let val = vm.session_var(name).unwrap();
        let shown: String = val.chars().take(600).collect();
        println!("[DIAG] var {name} = {shown}");
    }
}
