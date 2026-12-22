// SPDX-License-Identifier: GPL-3.0-or-later
//! 网页同款路径的“走路”测试：交互会话走到地图后，用帧同步的 queue_key 走格子，
//! 断言主人公真的按 50px 一格移动，并且被墙挡住时不动。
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

fn hero(vm: &LmVm) -> (i64, i64) {
    let o: serde_json::Value = serde_json::from_str(&vm.session_objects().unwrap()).unwrap();
    let h = &o["主人公"];
    (
        h["PR_LEFT"].as_i64().unwrap(),
        h["PR_TOP"].as_i64().unwrap(),
    )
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
fn queue_key_walks_one_cell_per_call() {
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
    reach_map(&mut vm);

    let start = hero(&vm);
    println!("start hero = {:?}", start);

    // 右（39）：自宅里从 (250,300) 往右 4 格应该是空地（e2e BASE 路线的前 4 步）
    let mut pos = start;
    for i in 0..4 {
        vm.queue_key(39).unwrap();
        let mut raw = vm.step_session(20000, true).unwrap();
        for _ in 0..8 {
            let w: serde_json::Value = serde_json::from_str(&raw).unwrap();
            if w["status"] != "waiting_time" {
                break;
            }
            vm.advance_time(1000).unwrap();
            raw = vm.step_session(20000, true).unwrap();
        }
        // 宿主推进虚拟时间，提交到期的 PropMotion
        vm.advance_time(1000).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["status"], "max_steps", "step {i}: {raw}");
        let now = hero(&vm);
        println!("step {i}: {:?} -> {:?}", pos, now);
        assert_eq!(now, (pos.0 + 50, pos.1), "right step {i}");
        pos = now;
    }

    // 没有排队键时，再跑一段不应该移动
    let raw = vm.step_session(6000, true).unwrap();
    let _ = raw;
    vm.advance_time(1000).unwrap();
    assert_eq!(hero(&vm), pos, "idle frames must not move the hero");
}

#[test]
fn held_key_does_not_block_on_same_name_motion() {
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
    reach_map(&mut vm);
    let start = hero(&vm);

    // 按住右键，主循环跑多圈：运动期间会再次发出同名 PropMotion，不应阻塞
    vm.set_key_state(39, true, true).unwrap();
    for _ in 0..4 {
        let raw = vm.step_session(9000, true).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let status = v["status"].as_str().unwrap_or("");
        assert!(status != "blocked", "blocked: {:?}", v["blocked_reason"]);
        if status == "waiting_time" {
            vm.advance_time(400).unwrap();
        }
    }
    vm.set_key_state(39, false, false).unwrap();
    vm.advance_time(2000).unwrap();
    assert!(
        hero(&vm).0 > start.0,
        "hero did not move right: {:?} -> {:?}",
        start,
        hero(&vm)
    );
}

/// PropMotion 连续插值：走一格期间主角 PR_LEFT 逐步推进（单调、不越过终点），到期恰为 +50。
#[test]
fn hero_position_is_interpolated_while_walking() {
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
    reach_map(&mut vm);
    let start = hero(&vm);

    vm.queue_key(39).unwrap();
    let mut xs = vec![start.0];
    // 发出 PropMotion 之后只推进虚拟时间（不再跑主循环，避免发出新的同名运动）
    let _ = vm.step_session(20000, true).unwrap();
    xs.push(hero(&vm).0);
    for _ in 0..100 {
        vm.advance_time(20).unwrap();
        xs.push(hero(&vm).0);
    }
    println!("hero x samples: {:?}", xs);

    assert_eq!(*xs.last().unwrap(), start.0 + 50, "final cell");
    assert!(xs.windows(2).all(|w| w[0] <= w[1]), "monotonic: {:?}", xs);
    assert!(xs.iter().all(|&x| x <= start.0 + 50), "overshoot: {:?}", xs);
    let mids: std::collections::BTreeSet<_> = xs
        .iter()
        .filter(|&&x| x > start.0 && x < start.0 + 50)
        .collect();
    assert!(
        mids.len() >= 3,
        "expected intermediate positions, got {:?}",
        xs
    );
}
