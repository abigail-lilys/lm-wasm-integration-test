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

/// 注入 testdata/txt 里的数据文件和 .lpm 菜单源文件（标题菜单需要菜单项）。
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

#[test]
fn api_reaches_first_dialogue() {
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

    let json = vm
        .run_to_first_dialogue(&entry.unwrap(), "はじめから", 6000)
        .unwrap();
    println!("{}", json);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["end"], "dialogue");
    // 对照：pylivemaker 对 0007 PC11 的静态解码
    assert!(v["dialogue"]["text"].as_str().unwrap().contains("もう朝か"));
}

#[test]
fn api_interactive_session_reaches_second_dialogue() {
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
    let mut dialogues = Vec::new();
    let mut saw_input = false;
    for _ in 0..20 {
        let raw = vm.step_session(6000, true).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        if let Some(t) = v["dialogue"]["text"].as_str() {
            dialogues.push(t.to_string());
        }
        match v["status"].as_str().unwrap_or("") {
            "need_choice" => vm.choose("はじめから").unwrap(),
            "wait_click" => vm.advance().unwrap(),
            "need_input" => {
                saw_input = true;
                vm.submit_input("みらい").unwrap();
            }
            "waiting_time" => vm.advance_time(6000).unwrap(),
            "dialogue" => {}
            other => panic!(
                "unexpected interactive status: {} ({:?})",
                other, v["blocked_reason"]
            ),
        }
        if dialogues.len() >= 2 {
            break;
        }
    }
    assert!(saw_input, "expected 0103 input dialog");
    assert!(dialogues[0].contains("もう朝か"));
    assert!(
        dialogues.len() >= 2,
        "expected dialogues after input: {:?}",
        dialogues
    );
}
