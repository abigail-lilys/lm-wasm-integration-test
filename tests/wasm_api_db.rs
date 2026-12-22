// SPDX-License-Identifier: GPL-3.0-or-later
use lm_wasm_probe::{memory_db, wasm_api::LmVm};
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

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

fn cp932(s: &str) -> Vec<u8> {
    encoding_rs::SHIFT_JIS.encode(s).0.into_owned()
}

fn collect(dir: &Path, base: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_dir() {
            collect(&p, base, out);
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

// 注入 testdata/txt 里的真实数据文件后，仍应走到首句，且脚本要载入的文件都能命中。
#[test]
fn first_dialogue_with_injected_db_files() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let txt_dir = root.join("testdata/txt");
    if !txt_dir.is_dir() {
        eprintln!("skip: testdata/txt not present");
        return;
    }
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

    let mut files = Vec::new();
    collect(&txt_dir, &txt_dir, &mut files);
    for (rel, p) in &files {
        vm.add_tsv(&cp932(rel), &fs::read(p).unwrap());
    }
    eprintln!("injected {} data files", files.len());

    let json = vm
        .run_to_first_dialogue(&entry.unwrap(), "はじめから", 6000)
        .unwrap();
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();

    eprintln!("========== DB RUN RESULT ==========");
    eprintln!("{}", serde_json::to_string_pretty(&v).unwrap());

    assert_eq!(v["end"], "dialogue");
    assert!(v["dialogue"]["text"].as_str().unwrap().contains("もう朝か"));

    let missing = vm.take_missing_files();
    eprintln!("missing files (hex): {:?}", missing);
    assert!(
        missing.is_empty(),
        "scripts asked for files that were not injected"
    );

    for name in ["通行設定", "イベント設定", "DB名前代替"] {
        let shape = memory_db::table_shape(&cp932(name));
        eprintln!("table {name}: {:?}", shape);
        assert!(shape.is_some(), "table {name} was not created");
    }
}
