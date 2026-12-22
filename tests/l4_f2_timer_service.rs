//! F2 回归：状态画面点「主人公」后，「閉じる」菜单等待期间，定时器回调也要执行（文字框不能是空的）。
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

#[test]
fn hero_status_text_appears_while_close_menu_is_waiting() {
    let mut vm = boot_to_system_menu();
    // 没有等待时（宿主不持有等待）调用 service_timers 必须无副作用
    vm.choose("ステータス表示").unwrap();
    let r = st(&mut vm, 20000);
    assert_eq!(r["status"], "need_choice", "character list");
    vm.choose("ランドル").unwrap();
    let r = st(&mut vm, 20000);
    assert_eq!(r["status"], "need_choice", "close menu: {r}");
    assert_eq!(r["menu_items"].to_string(), "[\"閉じる\"]");
    assert!(has(&vm, "ステータス背景"));
    // 修复前：到这里 ステータス表示 还不存在（回调没机会跑）
    assert!(
        !has(&vm, "ステータス表示"),
        "回调不该在 step_session 之外自己跑"
    );

    // 宿主做的事：每帧 advance_time，隔一会儿调一次 service_timers
    let mut seen_text = String::new();
    for _ in 0..10 {
        vm.advance_time(16).unwrap();
        let r = svc(&mut vm);
        assert_eq!(r["status"], "need_choice");
        assert!(r["blocked_reason"].is_null(), "blocked: {r}");
        for b in r["text_batches"].as_array().unwrap() {
            if b["target"] == "ステータス表示" {
                // text 只有固定字符；变量值（名前（主人公）等）在 segs 里：['c', 字符] / ['v', 变量值] / ['r'] 换行
                let mut t = String::new();
                for sg in b["segs"].as_array().unwrap() {
                    match sg[0].as_str().unwrap_or("") {
                        "c" | "v" => t.push_str(sg[1].as_str().unwrap_or("")),
                        "r" => t.push('\n'),
                        _ => {}
                    }
                }
                seen_text = t;
            }
        }
    }
    assert!(
        has(&vm, "ステータス表示"),
        "状态文字对象应该在「閉じる」菜单等待期间就出现"
    );
    assert!(seen_text.contains("ランドル"), "text batch = {seen_text:?}");
    assert!(seen_text.contains("職業"), "text batch = {seen_text:?}");

    // 服务期间菜单等待状态没有被破坏：再推 step_session 不会替宿主选择，仍然是 need_choice 等待
    // （宿主此时 choose() 之前不能调 step_session，所以只确认 choose 仍然有效）
    vm.choose("閉じる").unwrap();
    let mut closed = false;
    for i in 0..3000 {
        let r = st(&mut vm, 6000);
        let s = r["status"].as_str().unwrap_or("").to_string();
        if s == "frame" || s == "max_steps" {
            closed = true;
            break;
        }
        if s == "waiting_time" {
            vm.advance_time(16).unwrap();
        }
        assert!(i < 2999, "never returned to the map loop");
    }
    assert!(closed);
    assert!(
        !has(&vm, "ステータス背景"),
        "ステータス背景 should be deleted after close"
    );
    assert!(
        !has(&vm, "ステータス表示"),
        "ステータス表示 should be deleted after close"
    );
}

#[test]
fn service_timers_is_a_noop_when_nothing_is_held() {
    let mut vm = boot_to_system_menu();
    vm.choose("閉じる").unwrap();
    // choose 之后宿主应当 step_session；此时还没有持有等待之外的状态变化，
    // 直接 service_timers 仍然允许（waiting_choice 已被 choose 清掉 → idle，无副作用）
    let r = svc(&mut vm);
    assert_eq!(r["steps"], 0, "{r}");
    assert_eq!(r["status"], "idle");
}

#[test]
fn browser_like_text_is_fast_and_close_leaves_nothing() {
    // 浏览器式节奏：每帧 advance_time(16)，need_choice 期间约每 128ms 调一次 service_timers。
    let mut vm = boot_to_system_menu();
    vm.choose("ステータス表示").unwrap();
    let _ = st(&mut vm, 20000);
    vm.choose("ランドル").unwrap();
    let _ = st(&mut vm, 20000);
    let mut first_text_ms = None;
    for i in 0..40u32 {
        vm.advance_time(16).unwrap();
        if i % 8 == 0 {
            let r = svc(&mut vm);
            assert!(r["blocked_reason"].is_null(), "{r}");
        }
        if first_text_ms.is_none() && has(&vm, "ステータス表示") {
            first_text_ms = Some(i * 16);
        }
    }
    // 第一次 service 就应该把整个回调跑完（修复前：每次只走 3 步就停，要很久才出字）
    assert!(
        first_text_ms.map_or(false, |t| t <= 16),
        "text appeared after {:?} ms",
        first_text_ms
    );
    vm.choose("閉じる").unwrap();
    for i in 0..400 {
        vm.advance_time(16).unwrap();
        let _ = st(&mut vm, 6000);
        if i > 100 {
            break;
        }
    }
    assert!(
        !has(&vm, "ステータス表示"),
        "ステータス表示 leaked after close"
    );
    assert!(
        !has(&vm, "ステータス背景"),
        "ステータス背景 leaked after close"
    );
}
