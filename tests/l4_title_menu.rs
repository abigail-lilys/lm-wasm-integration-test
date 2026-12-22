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
        // 与网页宿主一致：live.lpb 的 exit_lsb = ノベルシステム\■終了時.lsb。
        if e.extracted_filename == "0055_■終了時.lsb" {
            vm.set_exit_page(&path);
        }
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
fn title_menu_items_each_dispatch_without_blocking() {
    let mut problems: Vec<String> = Vec::new();
    for item in ITEMS {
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
                "dialogue" | "max_steps" => {}
                other => panic!("[{item}] unexpected status before menu: {other}"),
            }
        }
        if !at_menu {
            problems.push(format!("[{item}] title menu never appeared"));
            continue;
        }
        if let Err(e) = vm.choose(item) {
            println!("[{item}] choose -> Err({e})");
            problems.push(format!("[{item}] choose failed: {e}"));
            continue;
        }
        let mut last = (String::new(), String::new(), 0u64);
        let mut blocked: Option<String> = None;
        for _ in 0..40 {
            let raw = vm.step_session(3000, true).unwrap();
            let (status, page, pc, v) = status_of(&raw);
            last = (status.clone(), page, pc);
            match status.as_str() {
                "blocked" => {
                    blocked = Some(format!("{:?}", v["blocked_reason"]));
                    break;
                }
                "need_save_screen" => {
                    let req = &v["save_screen"];
                    println!(
                        "[{item}] SaveScreen path={} cx={} cy={}",
                        req["path"], req["cx"], req["cy"]
                    );

                    // 仅验证宿主请求完成和 VM continuation；不是有效 GAL 截图。
                    const TEST_ONLY_SCREEN_BYTES: &[u8] = b"LM_TEST_ONLY_SAVE_SCREEN_PLACEHOLDER";
                    vm.complete_save_screen(TEST_ONLY_SCREEN_BYTES).unwrap();

                    // 完成请求后继续 step_session，不把它当作最终落点。
                    continue;
                }
                "need_action" => {
                    println!("[{item}] action buttons={}", v["buttons"]);

                    let objects: serde_json::Value =
                        serde_json::from_str(&vm.session_objects().unwrap()).unwrap();

                    let fields = [
                        "PR_NAME",
                        "PR_PARENT",
                        "PR_SOURCE",
                        "PR_VISIBLE",
                        "PR_TEXT",
                        "PR_ONNOTIFY",
                        "PR_COMPOTYPE",
                        "PR_BUTTONSOURCE",
                        "PR_GROUPINDEX",
                    ];

                    let map = objects
                        .as_object()
                        .expect("session_objects must be an object");
                    println!("[{item}] object count={}", map.len());

                    for (name, props) in map {
                        print!("[{item}] object {name}");
                        for key in fields {
                            let value = props.get(key).unwrap_or(&serde_json::Value::Null);
                            print!(" | {key}={value}");
                        }
                        println!();
                    }

                    break;
                }
                "halted" | "need_choice" | "need_input" => break,
                "wait_click" => vm.advance().unwrap(),
                "waiting_time" => vm.advance_time(6000).unwrap(),
                _ => {}
            }
        }
        println!(
            "[{item}] end status={} page={} pc={} blocked={:?}",
            last.0, last.1, last.2, blocked
        );
        let got = (last.0.as_str(), last.1.as_str(), last.2);
        match item {
            "はじめから" => {
                if got != ("need_input", "文字列入力.lsb", 131) {
                    problems.push(format!("[{item}] unexpected landing {got:?}"));
                }
            }
            // 第二层菜单：读档槽 / 子菜单 / 确认框，都停在共享页 ■選択実行 的菜单等待点
            // 続きから：■ロード 创建 ロードメニュー 后 `Wait Exists(ロードメニュー)` 等它消失；
            // 宿主还没有把这类菜单作为选择点呈现，所以 VM 停在等待上。
            "続きから" => {
                if got.0 != "need_choice" || !got.1.contains("ロード") {
                    problems.push(format!("[{item}] unexpected landing {got:?}"));
                }
            }
            "お世話モード" => {
                if got != ("need_choice", "■選択実行.lsb", 81) {
                    problems.push(format!("[{item}] unexpected landing {got:?}"));
                }
            }
            // 以下两项在 W-03 后停在“Time=0 的无限 Wait”上：Calc 读一个由对应界面/事件
            // 清除的条件，宿主还没有呈现这些界面（事件队列属 W-05）。旧模型把
            // “Calc=真, Time=0”当成立即完成，才会穿透到共享选择点 81。
            // 证据 A：CrySirror `vm.rs:2158`（0x198428）：Time=0 不超时，只等 Calc 为假。
            //   オプション：Wait Calc=オプション実行中；シーン回想：Wait Calc 含 @RClick/シーン回想終了；
            //   （プログラム終了已不在此列：它由 Terminate 停机。）
            "シーン回想" => {
                if got != ("waiting_time", "■開始.lsb", 103) {
                    problems.push(format!("[{item}] unexpected landing {got:?}"));
                }
            }
            "オプション" => {
                if got != ("waiting_time", "■オプションメニュー.lsb", 38) {
                    problems.push(format!("[{item}] unexpected landing {got:?}"));
                }
            }
            "プログラム終了" => {
                // Call ■終了.lsb 内的 Terminate：引擎请求关闭，VM 停机（W-13 Terminate）。
                if (got.0, got.1) != ("halted", "■終了時.lsb") {
                    problems.push(format!("[{item}] unexpected landing {got:?}"));
                }
            }
            _ => {}
        }
        if let Some(b) = blocked {
            problems.push(format!("[{item}] blocked: {b}"));
        }
    }
    assert!(problems.is_empty(), "{:#?}", problems);
}

#[test]
fn choosing_an_unknown_item_reports_why_instead_of_spinning() {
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
    vm.choose("ありません").unwrap();
    let raw = vm.step_session(3000, true).unwrap();
    let (status, _, _, v) = status_of(&raw);
    assert_eq!(status, "blocked", "{raw}");
    assert!(
        v["blocked_reason"]
            .to_string()
            .contains("is not an item of menu"),
        "{raw}"
    );
}
