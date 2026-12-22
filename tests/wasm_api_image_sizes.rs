//! 宿主提供图片尺寸后，0116 `x = (@ScrWidth - PR_WIDTH(メッセージボックス土台)) / 2` 才能把对话框底板居中。
//! 没有尺寸时 PR_WIDTH=0，底板被摆到 (400,400)（浏览器里右下角多出的深色框）。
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

/// 返回对话出现后 メッセージボックス土台 的 (PR_LEFT, PR_TOP)。
fn base_pos(sizes: Option<&str>) -> (f64, f64, String) {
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
    if let Some(j) = sizes {
        vm.set_image_sizes(j).unwrap();
    }
    for _ in 0..20 {
        let raw = vm.step_session(6000, true).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let st = v["status"].as_str().unwrap_or("").to_string();
        match st.as_str() {
            "need_choice" => vm.choose("はじめから").unwrap(),
            "wait_click" => vm.advance().unwrap(),
            "need_input" => vm.submit_input("みらい").unwrap(),
            "waiting_time" => vm.advance_time(6000).unwrap(),
            "dialogue" => {}
            other => panic!("unexpected status {other}"),
        }
        let objs: serde_json::Value = serde_json::from_str(&vm.session_objects().unwrap()).unwrap();
        if let Some(o) = objs.get("メッセージボックス土台") {
            let l = o["PR_LEFT"].as_f64();
            let t = o["PR_TOP"].as_f64();
            if let (Some(l), Some(t)) = (l, t) {
                if st == "wait_click" || st == "dialogue" {
                    return (l, t, o["PR_SOURCE"].as_str().unwrap_or("").to_string());
                }
            }
        }
    }
    panic!("メッセージボックス土台 never positioned");
}

#[test]
fn message_base_is_centered_only_when_host_supplies_image_size() {
    let (l0, t0, src) = base_pos(None);
    println!("without sizes: ({l0},{t0}) src={src}");
    assert_eq!(l0, 400.0, "no size => width 0 => x = ScrWidth/2");

    let json =
        r#"{"グラフィック/インターフェース/コマンド枠/会話背景（ドラクエ風）2.gal":[600,150]}"#;
    let (l1, t1, _) = base_pos(Some(json));
    println!("with sizes: ({l1},{t1})");
    assert_eq!(l1, 100.0, "x = (800 - 600) / 2");
    assert_eq!(t1, t0, "y does not depend on PR_WIDTH");
}
