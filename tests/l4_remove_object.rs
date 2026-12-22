//! remove_object 回归：宿主可以像 ObjDel 一样删除一个对象（一次性特效播完后用）。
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
                out.push((
                    p.strip_prefix(base)
                        .unwrap()
                        .to_string_lossy()
                        .replace('/', "\\"),
                    p,
                ));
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
fn st(vm: &mut LmVm, budget: u32) -> serde_json::Value {
    serde_json::from_str(&vm.step_session(budget, true).unwrap()).unwrap()
}
fn svc(vm: &mut LmVm) -> serde_json::Value {
    serde_json::from_str(&vm.service_timers(4000).unwrap()).unwrap()
}
fn has(vm: &LmVm, name: &str) -> bool {
    let o: serde_json::Value = serde_json::from_str(&vm.session_objects().unwrap()).unwrap();
    o.get(name).is_some()
}

fn boot_to_system_menu() -> LmVm {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let m: Vec<E> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();
    let mut vm = LmVm::new();
    let mut entry = None;
    for e in &m {
        let path = hx(&e.path_cp932_hex);
        vm.add_page(
            &path,
            &hx(&e.basename_cp932_hex),
            &fs::read(root.join("testdata/lsb").join(&e.extracted_filename)).unwrap(),
        );
        if e.extracted_filename == "0034_START.lsb" {
            entry = Some(path);
        }
    }
    vm.set_host_var_candidates(&fs::read_to_string(root.join("testdata/host_vars.hex")).unwrap());
    inject_txt(&mut vm, &root);
    vm.start_session(&entry.unwrap()).unwrap();
    let _ = vm.set_frame_yield(true);
    vm.enable_timers(true).unwrap();
    let mut named = false;
    let mut reached = false;
    for _ in 0..400 {
        let r = st(&mut vm, 6000);
        let s = r["status"].as_str().unwrap_or("").to_string();
        match s.as_str() {
            "need_choice" => {
                let it = r["menu_items"].to_string();
                if it.contains("はじめから") {
                    vm.choose("はじめから").unwrap();
                } else {
                    break;
                }
            }
            "need_input" => {
                vm.submit_input("ランドル").unwrap();
                named = true;
            }
            "wait_click" => {
                if named {
                    reached = true;
                    break;
                }
                vm.advance().unwrap();
            }
            _ => {
                vm.advance_time(16).unwrap();
            }
        }
    }
    assert!(reached, "did not reach post-name dialogue");
    vm.debug_set_var("メニューコマンド使用許可", 1).unwrap();
    vm.advance().unwrap();
    let mut map_loop = false;
    for _ in 0..600 {
        let r = st(&mut vm, 6000);
        let s = r["status"].as_str().unwrap_or("").to_string();
        match s.as_str() {
            "wait_click" => {
                vm.advance().unwrap();
            }
            "frame" | "max_steps" => {
                map_loop = true;
                break;
            }
            "need_input" => {
                vm.submit_input("ランドル").unwrap();
            }
            _ => {
                vm.advance_time(16).unwrap();
            }
        }
    }
    assert!(map_loop, "map loop not reached");
    vm.queue_key(77).unwrap();
    for _ in 0..200 {
        let r = st(&mut vm, 20000);
        if r["status"] == "need_choice" {
            return vm;
        }
        vm.advance_time(16).unwrap();
    }
    panic!("system menu not reached");
}

fn names(vm: &LmVm) -> Vec<String> {
    let o: serde_json::Value = serde_json::from_str(&vm.session_objects().unwrap()).unwrap();
    o.as_object().unwrap().keys().cloned().collect()
}

#[test]
fn remove_object_deletes_like_objdel() {
    let mut vm = boot_to_system_menu();
    let before = names(&vm);
    assert!(!before.is_empty());
    let victim = before
        .iter()
        .find(|n| n.as_str() != "背景")
        .unwrap_or(&before[0])
        .clone();
    assert!(
        vm.remove_object(&victim).unwrap(),
        "first removal should report it existed"
    );
    assert!(!names(&vm).contains(&victim), "{victim} still present");
    assert!(
        !vm.remove_object(&victim).unwrap(),
        "second removal should report absent"
    );
    assert!(!vm.remove_object("存在しないオブジェクト").unwrap());
    assert_eq!(names(&vm).len(), before.len() - 1);
}
