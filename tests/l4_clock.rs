// SPDX-License-Identifier: GPL-3.0-or-later
//! L4 步骤 A 验收：虚拟时钟。
//! 1) 起点为 0，advance_time 累加；2) 只推时间不改变 VM 状态（此阶段没有任何机制读时钟）；
//! 3) 同样的输入序列两次运行，对象状态和时钟完全一致（确定性）。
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

fn reach_map(vm: &mut LmVm) {
    for _ in 0..40 {
        let raw = vm.step_session(6000, true).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        match v["status"].as_str().unwrap_or("") {
            "need_choice" => vm.choose("はじめから").unwrap(),
            "wait_click" => vm.advance().unwrap(),
            "need_input" => vm.submit_input("みらい").unwrap(),
            "waiting_time" => vm.advance_time(6000).unwrap(),
            "dialogue" => {}
            "max_steps" => {
                if v["page"].as_str() == Some("000002A1.lsb") {
                    return;
                }
            }
            other => panic!("unexpected status {other}: {:?}", v["blocked_reason"]),
        }
    }
    panic!("did not reach the map loop");
}

#[test]
fn clock_starts_at_zero_and_accumulates() {
    let mut vm = new_vm();
    assert_eq!(vm.now_ms().unwrap(), 0.0);
    vm.advance_time(16).unwrap();
    vm.advance_time(17).unwrap();
    assert_eq!(vm.now_ms().unwrap(), 33.0);
}

#[test]
fn advancing_time_alone_does_not_change_vm_state() {
    let mut vm = new_vm();
    reach_map(&mut vm);
    let before = vm.session_objects().unwrap();
    let before_ms = vm.now_ms().unwrap();
    vm.advance_time(5000).unwrap();
    assert_eq!(vm.session_objects().unwrap(), before);
    assert_eq!(vm.now_ms().unwrap(), before_ms + 5000.0);
}

fn run_once() -> (String, f64) {
    let mut vm = new_vm();
    reach_map(&mut vm);
    // 到达地图所需的虚拟时间随 Wait/Flip 的实现而变（W-03/W-04 后 Flip 会占时间），
    // 所以以“到达地图时”的时钟为基准，只断言地图循环内的推进量。
    let base_ms = vm.now_ms().unwrap();
    for i in 0..3 {
        vm.queue_key(39).unwrap();
        vm.step_session(20000, true).unwrap();
        vm.advance_time(100 + i).unwrap();
    }
    let elapsed_ms = vm.now_ms().unwrap() - base_ms;
    (vm.session_objects().unwrap(), elapsed_ms)
}

#[test]
fn same_inputs_give_identical_results() {
    let a = run_once();
    let b = run_once();
    assert_eq!(a.1, 303.0);
    assert_eq!(a, b);
}
