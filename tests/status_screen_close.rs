//! 复现：状态界面选「閉じる」后 ステータス背景/ステータス表示 是否被删除（宿主式推进：每轮 advance_time + step_session）。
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
fn has(vm: &LmVm, name: &str) -> bool {
    let o: serde_json::Value = serde_json::from_str(&vm.session_objects().unwrap()).unwrap();
    o.get(name).is_some()
}

#[test]
fn status_screen_closes_after_close_button() {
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
    vm.enable_timers(true).unwrap(); // 与浏览器一致
                                     // 推到名字输入后的第一句对话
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
            "waiting_time" | "frame" | "max_steps" | "dialogue" => {
                vm.advance_time(16).unwrap();
            }
            _ => {
                vm.advance_time(16).unwrap();
            }
        }
    }
    assert!(reached, "did not reach post-name dialogue");
    vm.debug_set_var("メニューコマンド使用許可", 1).unwrap();
    // 把开场对话点完，直到进入地图循环（frame/max_steps）才能发菜单键
    let mut map_loop = false;
    vm.advance().unwrap(); // 先点掉当前等待点击的那一句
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
            "need_choice" => {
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
    println!("map loop reached: {map_loop}");
    if map_loop {
        vm.queue_key(77).unwrap();
    }
    let mut menu = None;
    for _ in 0..200 {
        let r = st(&mut vm, 20000);
        let s = r["status"].as_str().unwrap_or("").to_string();
        if s == "need_choice" {
            menu = Some(r["menu_items"].to_string());
            break;
        }
        vm.advance_time(16).unwrap();
    }
    println!("system menu: {:?}", menu);
    assert!(menu.as_deref().unwrap_or("").contains("ステータス表示"));
    vm.choose("ステータス表示").unwrap();
    let r = st(&mut vm, 20000);
    println!("after status: {} {}", r["status"], r["menu_items"]);
    vm.choose("ランドル").unwrap();
    let r = st(&mut vm, 20000);
    println!("after name: {} {}", r["status"], r["menu_items"]);
    println!(
        "status bg exists: {} / text obj: {}",
        has(&vm, "ステータス背景"),
        has(&vm, "ステータス表示")
    );
    // 模拟用户停在选项上 N 秒：宿主一直在 advance_time
    let idle_ms: u32 = std::env::var("IDLE_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5000);
    let mut left = idle_ms;
    while left > 0 {
        let d = left.min(100);
        vm.advance_time(d).unwrap();
        left -= d;
    }
    vm.choose("閉じる").unwrap();
    let mut dialogues = 0;
    let mut last = String::new();
    for i in 0..3000 {
        let r = st(&mut vm, 6000);
        let s = r["status"].as_str().unwrap_or("").to_string();
        if s == "dialogue" {
            dialogues += 1;
        }
        if s == "need_choice" {
            println!("iter {i}: need_choice {}", r["menu_items"]);
            last = s;
            break;
        }
        if i % 300 == 0 {
            println!(
                "iter {i}: status={s} dialogues={dialogues} bg={} txt={}",
                has(&vm, "ステータス背景"),
                has(&vm, "ステータス表示")
            );
        }
        if s == "waiting_time" || s == "frame" || s == "max_steps" {
            vm.advance_time(16).unwrap();
        }
        last = s;
    }
    println!(
        "end: last={last} dialogues={dialogues} bg={} txt={}",
        has(&vm, "ステータス背景"),
        has(&vm, "ステータス表示")
    );
    assert!(
        !has(&vm, "ステータス背景"),
        "ステータス背景 still exists after close"
    );
}
