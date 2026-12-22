// SPDX-License-Identifier: GPL-3.0-or-later
//! 宿主右键入口：让“Time=0 无限 Wait”上的界面能被关闭。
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

fn status_of(raw: &str) -> (String, String, u64, serde_json::Value) {
    let v: serde_json::Value = serde_json::from_str(raw).unwrap();
    (
        v["status"].as_str().unwrap_or("").to_string(),
        v["page"].as_str().unwrap_or("?").to_string(),
        v["pc"].as_u64().unwrap_or(0),
        v,
    )
}

/// 推进到停在某个状态（不再前进）为止。
fn settle(vm: &mut LmVm) -> (String, String, u64) {
    let mut last = (String::new(), String::new(), 0);
    for _ in 0..40 {
        let raw = vm.step_session(3000, true).unwrap();
        let (status, page, pc, v) = status_of(&raw);
        assert_ne!(status, "blocked", "{:?}", v["blocked_reason"]);
        last = (status.clone(), page, pc);
        match status.as_str() {
            "need_choice" => break,
            "wait_click" => vm.advance().unwrap(),
            "waiting_time" => vm.advance_time(3000).unwrap(),
            // 仅验证 continuation；占位字节不是有效 GAL 截图。
            "need_save_screen" => vm
                .complete_save_screen(b"LM_TEST_ONLY_SAVE_SCREEN_PLACEHOLDER")
                .unwrap(),
            _ => {}
        }
    }
    last
}

fn open_from_title(item: &str) -> (LmVm, (String, String, u64)) {
    let mut vm = new_vm();
    assert_eq!(settle(&mut vm).0, "need_choice");
    vm.choose(item).unwrap();
    let at = settle(&mut vm);
    (vm, at)
}

#[test]
fn right_click_closes_the_option_menu_and_returns_to_the_title() {
    let (mut vm, at) = open_from_title("オプション");
    assert_eq!(at, ("waiting_time".into(), "■オプションメニュー.lsb".into(), 38));
    assert!(vm.right_click(Some("システムオプションメニュー".into())).unwrap());
    let after = settle(&mut vm);
    println!("option after right click: {after:?}");
    assert_eq!(after.0, "need_choice", "{after:?}");
}

#[test]
fn right_click_leaves_the_scene_recall_screen() {
    let (mut vm, at) = open_from_title("シーン回想");
    assert_eq!(at, ("waiting_time".into(), "■開始.lsb".into(), 103));
    assert!(!thumbnails(&mut vm).is_empty());
    vm.right_click(None).unwrap();
    let after = settle(&mut vm);
    // 离开回想界面后缩略图必须被 Flip Delete 回收，否则会出现在之后的地图上。
    assert_eq!(thumbnails(&mut vm), Vec::<String>::new());
    println!("scene recall after right click: {after:?}");
    assert_eq!(after.0, "need_choice", "{after:?}");
}

#[test]
fn right_click_scraps_the_load_menu_because_rclickscrap_is_set() {
    let (mut vm, at) = open_from_title("続きから");
    assert_eq!(at, ("need_choice".into(), "■ロード.lsb".into(), 9));
    assert!(vm.right_click(None).unwrap());
    let after = settle(&mut vm);
    println!("load menu after right click: {after:?}");
    assert_eq!(after, ("need_choice".into(), "■選択実行.lsb".into(), 81));
}

#[test]
fn right_click_keeps_the_title_menu_because_rclickscrap_is_clear() {
    let mut vm = new_vm();
    let before = settle(&mut vm);
    assert_eq!(before.0, "need_choice");
    // 没有菜单被销毁：仍在等同一个选择（此时不能 step_session）。
    assert!(!vm.right_click(None).unwrap());
    vm.choose("オプション").unwrap();
    assert_eq!(settle(&mut vm).1, "■オプションメニュー.lsb");
}

fn thumbnails(vm: &mut LmVm) -> Vec<String> {
    let o: serde_json::Value = serde_json::from_str(&vm.session_objects().unwrap()).unwrap();
    o.as_object()
        .unwrap()
        .keys()
        .filter(|k| k.starts_with("CGサムネイル"))
        .cloned()
        .collect()
}

#[test]
fn left_click_is_a_one_frame_pulse_and_is_ignored_while_a_menu_waits() {
    let mut vm = new_vm();
    assert_eq!(settle(&mut vm).0, "need_choice");
    assert!(!vm.left_click(None).unwrap());
    vm.choose("シーン回想").unwrap();
    let at = settle(&mut vm);
    assert_eq!(at, ("waiting_time".into(), "■開始.lsb".into(), 103));
    vm.left_click(None).unwrap();
    assert!(vm.session_var("@LClick").unwrap().contains("true"));
    // 回想等待只看右键/选择编号：左键空点后仍停在原处，且脉冲已撤销。
    assert_eq!(settle(&mut vm), at);
    assert!(vm.session_var("@LClick").unwrap().contains("false"));
}
