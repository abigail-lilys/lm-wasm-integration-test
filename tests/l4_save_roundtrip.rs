// SPDX-License-Identifier: GPL-3.0-or-later
// 往返：新游戏进地图 -> 通过游戏自己的 ■セーブ 页存档 -> 改变状态 -> ■ロード 页读档 -> 状态应回到存档时。
use lm_wasm_probe::wasm_api::LmVm;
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

fn collect_tsv(dir: &Path, base: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_dir() {
            collect_tsv(&p, base, out);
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

fn step(vm: &mut LmVm, budget: u32) -> serde_json::Value {
    serde_json::from_str(&vm.step_session(budget, true).unwrap()).unwrap()
}
fn ok_button(v: &serde_json::Value) -> String {
    let bs: Vec<&str> = v["buttons"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|b| b.as_str())
        .collect();
    bs.iter()
        .find(|b| b.ends_with("OK"))
        .or(bs.first())
        .unwrap()
        .to_string()
}
fn st(v: &serde_json::Value) -> String {
    v["status"].as_str().unwrap_or("").to_string()
}
fn loc(v: &serde_json::Value) -> String {
    format!("{}@{}", v["page"].as_str().unwrap_or("?"), v["pc"])
}

fn boot_to_map() -> Option<LmVm> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let txt_dir = root.join("testdata/txt");
    if !txt_dir.is_dir() {
        eprintln!("skip: testdata/txt not present");
        return None;
    }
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
    let mut files = Vec::new();
    collect_tsv(&txt_dir, &txt_dir, &mut files);
    for (rel, p) in &files {
        vm.add_tsv(&cp932(rel), &fs::read(p).unwrap());
    }
    vm.set_random_seed(0x1234_5678, 0x9ABC_DEF0);
    vm.start_session(&entry.unwrap()).unwrap();
    vm.enable_timers(std::env::var("TIMERS").map_or(true, |v| v != "0"))
        .unwrap();

    // 1) 新游戏走到地图循环（max_steps/frame 连续出现）。
    let mut quiet = 0;
    for _ in 0..120 {
        let v = step(&mut vm, 6000);
        match st(&v).as_str() {
            "need_choice" => vm.choose("はじめから").unwrap(),
            "wait_click" => vm.advance().unwrap(),
            "need_input" => vm.submit_input("みらい").unwrap(),
            "waiting_time" => vm.advance_time(6000).unwrap(),
            "need_action" => {
                let b = v["buttons"][0].as_str().unwrap_or("").to_string();
                vm.click_button(&b).unwrap();
            }
            "max_steps" | "frame" => {
                quiet += 1;
                if quiet >= 3 {
                    break;
                }
            }
            "blocked" | "halted" => panic!("setup {} {:?}", loc(&v), v["blocked_reason"]),
            _ => {}
        }
    }
    Some(vm)
}

#[test]
fn save_then_load_through_game_pages() {
    let Some(mut vm) = boot_to_map() else { return };
    let before = step(&mut vm, 6000);
    println!("MAP at {} status={}", loc(&before), st(&before));
    let var_names = ["主人公位置x", "主人公位置y"];
    let snap = |vm: &LmVm| {
        var_names
            .iter()
            .map(|n| format!("{n}={}", vm.session_var(n).unwrap()))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let saved_vars = snap(&vm);
    println!("SAVE-TIME vars: {saved_vars}");

    // 2) 调游戏自己的存档页，选槽位 3，点确认框 OK。
    vm.set_host_datetime(2026, 12, 5, 14, 30, 7).unwrap();
    vm.invoke_page("ノベルシステム\\■セーブ.lsb").unwrap();
    let mut clicked_ok = false;
    let mut slot3_after_save = String::new();
    for round in 0..30 {
        let v = step(&mut vm, 6000);
        let s = st(&v);
        println!("SAVE r{round:02} {s} {}", loc(&v));
        match s.as_str() {
            "need_choice" => {
                let items: Vec<String> = v["menu_items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect();
                if clicked_ok {
                    println!("AFTER-OK need_choice items={} loc={}", items.len(), loc(&v));
                    let o: serde_json::Value =
                        serde_json::from_str(&vm.session_objects().unwrap()).unwrap();
                    println!(
                        "AFTER-OK has セーブメニュー={} objs={}",
                        o.get("セーブメニュー").is_some(),
                        o.as_object()
                            .unwrap()
                            .keys()
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(",")
                    );
                    println!(
                        "AFTER-OK menu PR_TEXT={:?} PR_SOURCE={:?} PR_SELECTED={:?} 97={:?}",
                        o["セーブメニュー"]["PR_TEXT"],
                        o["セーブメニュー"]["PR_SOURCE"],
                        o["セーブメニュー"].get("PR_SELECTED"),
                        o["セーブメニュー"].get("0x61")
                    );
                    println!("AFTER-OK @Sender={}", vm.session_var("@Sender").unwrap());
                    if items.len() < 3 {
                        break;
                    }
                    slot3_after_save = items[2].clone();
                    break;
                }
                vm.choose(&items[2]).unwrap();
            }
            "need_save_screen" => vm.complete_save_screen(b"TEST-PNG").unwrap(),
            "need_input" => vm.submit_input("test-memo").unwrap(),
            "wait_click" => vm.advance().unwrap(),
            "waiting_time" => vm.advance_time(3000).unwrap(),
            "need_action" => {
                let b = ok_button(&v);
                println!("  click {b}");
                vm.click_button(&b).unwrap();
                clicked_ok = true;
                if std::env::var("PATHTRACE").is_ok() {
                    let mut last = String::new();
                    for _ in 0..400 {
                        let w = step(&mut vm, 1);
                        let l = loc(&w);
                        if l != last {
                            print!("{l} ");
                            if l.starts_with("セーブ.lsb@")
                                || l.starts_with("ボタン")
                                || l.starts_with("■ダイアログ")
                            {
                                let ss = vm.session_var("SS").unwrap();
                                {
                                    let o: serde_json::Value =
                                        serde_json::from_str(&vm.session_objects().unwrap())
                                            .unwrap();
                                    let mt = o["セーブメニュー"]["PR_TEXT"]
                                        .as_str()
                                        .map(|s| s.len())
                                        .unwrap_or(0);
                                    println!(
                                        "\n   SS={} @Sender={} menuTextLen={}",
                                        &ss[..ss.len().min(60)],
                                        vm.session_var("@Sender").unwrap(),
                                        mt
                                    );
                                }
                            }
                            last = l;
                        }
                        if st(&w) == "need_choice" || st(&w) == "blocked" {
                            break;
                        }
                    }
                    println!();
                }
            }
            "blocked" | "halted" => panic!("save phase {} {:?}", loc(&v), v["blocked_reason"]),
            _ => {}
        }
    }
    println!("SLOT3 after save: {slot3_after_save}");
    {
        let o: serde_json::Value = serde_json::from_str(&vm.session_objects().unwrap()).unwrap();
        for (n, obj) in o.as_object().unwrap() {
            if let Some(m) = obj.as_object() {
                for (k, v) in m {
                    if k.starts_with("PR_ON") && v.as_str().map_or(false, |s| !s.is_empty()) {
                        println!("CB {n} {k} = {v}");
                    }
                }
            }
        }
    }
    {
        let o: serde_json::Value = serde_json::from_str(&vm.session_objects().unwrap()).unwrap();
        let txt = o["セーブメニュー"]["PR_TEXT"].as_str().unwrap_or("<none>");
        println!("MENU PR_TEXT line3: {:?}", txt.lines().nth(2));
        println!(
            "calls: {}",
            vm.function_call_counts()
                .lines()
                .filter(|l| l.contains("0x1B") || l.contains("GetSaveCaption"))
                .collect::<Vec<_>>()
                .join(" | ")
        );
    }
    assert!(
        !slot3_after_save.is_empty() && !slot3_after_save.contains("--/--"),
        "slot 3 caption was not written"
    );
    assert!(
        slot3_after_save.contains("26/12/05 14:30"),
        "caption should carry the host date/time: {slot3_after_save}"
    );

    // 读档前先改动状态：位置变量改成别的值，读档后必须回到存档时的值。
    vm.debug_set_var("主人公位置x", 999).unwrap();
    vm.debug_set_var("主人公位置y", 777).unwrap();
    let mutated = snap(&vm);
    println!("MUTATED vars: {mutated}");
    assert_ne!(mutated, saved_vars, "mutation did not take effect");

    // 3) 读档：调游戏自己的 ■ロード 页，选槽位 3，点确认框 OK，直到回到地图循环。
    vm.invoke_page("ノベルシステム\\■ロード.lsb").unwrap();
    let mut loaded = false;
    let mut chose = false;
    for round in 0..60 {
        let v = step(&mut vm, 6000);
        let s = st(&v);
        println!("LOAD r{round:02} {s} {}", loc(&v));
        match s.as_str() {
            "need_choice" => {
                let items: Vec<String> = v["menu_items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect();
                if chose {
                    panic!("load menu came back without loading: {}", loc(&v));
                }
                chose = true;
                vm.choose(&items[2]).unwrap();
            }
            "need_save_screen" => vm.complete_save_screen(b"TEST-PNG").unwrap(),
            "wait_click" => vm.advance().unwrap(),
            "waiting_time" => vm.advance_time(3000).unwrap(),
            "need_action" => {
                let b = ok_button(&v);
                println!("  click {b}");
                vm.click_button(&b).unwrap();
            }
            "blocked" | "halted" => panic!("load phase {} {:?}", loc(&v), v["blocked_reason"]),
            "max_steps" | "frame" => {
                loaded = true;
                println!("LOAD settled at {}", loc(&v));
                break;
            }
            _ => {}
        }
    }
    assert!(loaded, "load never settled");
    let after = snap(&vm);
    println!("AFTER-LOAD vars: {after}");
    assert_eq!(saved_vars, after);
    let objs: serde_json::Value = serde_json::from_str(&vm.session_objects().unwrap()).unwrap();
    assert!(
        objs.get("セーブメニュー").is_none() && objs.get("ロードメニュー").is_none(),
        "menus must be gone after load"
    );
}

/// 真实路径：地图按 M（键 77）-> 系统菜单 -> 选「セーブ」-> 选槽 -> 确认。
#[test]
fn save_through_real_system_menu_key() {
    let Some(mut vm) = boot_to_map() else { return };
    vm.debug_set_var("メニューコマンド使用許可", 1).unwrap(); // 序章默认禁用菜单
    vm.set_frame_yield(true).unwrap(); // 与浏览器一致：键盘输入只在循环头让出时被取走
    vm.queue_key(77).unwrap();
    let mut stage = 0; // 0=等系统菜单, 1=已选セーブ, 2=已选槽, 3=已确认
    for round in 0..80 {
        let v = step(&mut vm, 20000);
        let s = st(&v);
        let items: Vec<String> = v["menu_items"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        println!(
            "KEY r{round:02} stage={stage} {s} {} items={:?}",
            loc(&v),
            items.iter().take(8).collect::<Vec<_>>()
        );
        if round < 4 {
            let o: serde_json::Value =
                serde_json::from_str(&vm.session_objects().unwrap()).unwrap();
            let names: Vec<&String> = o
                .as_object()
                .unwrap()
                .keys()
                .filter(|k| k.contains("メニュー") || k.contains("システム"))
                .collect();
            println!("   menu-ish objects: {:?} keyfields={}", names, v["key"]);
        }
        match s.as_str() {
            "need_choice" if stage == 0 => {
                let pick = items.iter().find(|x| x.as_str() == "セーブ").cloned();
                match pick {
                    Some(p) => {
                        vm.choose(&p).unwrap();
                        stage = 1;
                    }
                    None => panic!("system menu has no セーブ: {items:?}"),
                }
            }
            "need_choice" if stage == 1 => {
                vm.choose(&items[2]).unwrap();
                stage = 2;
            }
            "need_choice" if stage == 3 => {
                println!("SLOT3: {}", items[2]);
                assert!(!items[2].contains("--/--"), "slot 3 not written");
                return;
            }
            "need_save_screen" => vm.complete_save_screen(b"TEST-PNG").unwrap(),
            "need_action" => {
                let b = ok_button(&v);
                vm.click_button(&b).unwrap();
                stage = 3;
            }
            "wait_click" => vm.advance().unwrap(),
            "waiting_time" => vm.advance_time(3000).unwrap(),
            "blocked" | "halted" => panic!("{} {:?}", loc(&v), v["blocked_reason"]),
            _ => {}
        }
    }
    panic!("never reached a written slot (stage {stage})");
}

/// 存档菜单里用 cancel_menu（相当于右键）退出：应直接回到地图循环，而且不会被残留按键再次打开系统菜单。
#[test]
fn cancel_save_menu_returns_to_map_without_reopening_menu() {
    let Some(mut vm) = boot_to_map() else { return };
    vm.debug_set_var("メニューコマンド使用許可", 1).unwrap();
    vm.set_frame_yield(true).unwrap();
    vm.queue_key(77).unwrap();
    let mut stage = 0;
    for _ in 0..60 {
        let v = step(&mut vm, 20000);
        match st(&v).as_str() {
            "need_choice" if stage == 0 => {
                vm.choose("セーブ").unwrap();
                stage = 1;
            }
            "need_save_screen" => vm.complete_save_screen(b"x").unwrap(),
            "need_choice" if stage == 1 => break,
            "blocked" | "halted" => panic!("{} {:?}", loc(&v), v["blocked_reason"]),
            _ => {}
        }
    }
    assert_eq!(stage, 1, "never reached the save menu");
    vm.cancel_menu().unwrap();
    let mut frames = 0;
    for r in 0..30 {
        let v = step(&mut vm, 20000);
        println!("CANCEL r{r:02} {} {}", st(&v), loc(&v));
        match st(&v).as_str() {
            "frame" | "max_steps" => {
                frames += 1;
            }
            "need_choice" => panic!("a menu reopened after cancel: {:?}", v["menu_items"]),
            "blocked" | "halted" => panic!("{} {:?}", loc(&v), v["blocked_reason"]),
            _ => {}
        }
    }
    assert!(frames >= 20, "map loop should keep running after cancel");
}

/// 选「閉じる」退出系统菜单后也不会被残留按键重新打开。
#[test]
fn close_item_leaves_system_menu_for_good() {
    let Some(mut vm) = boot_to_map() else { return };
    vm.debug_set_var("メニューコマンド使用許可", 1).unwrap();
    vm.set_frame_yield(true).unwrap();
    vm.queue_key(77).unwrap();
    let mut opened = false;
    for _ in 0..30 {
        let v = step(&mut vm, 20000);
        if st(&v) == "need_choice" {
            opened = true;
            break;
        }
    }
    assert!(opened, "system menu did not open");
    vm.choose("閉じる").unwrap();
    let mut frames = 0;
    for r in 0..30 {
        let v = step(&mut vm, 20000);
        println!("CLOSE r{r:02} {} {}", st(&v), loc(&v));
        match st(&v).as_str() {
            "frame" | "max_steps" => {
                frames += 1;
            }
            "need_choice" => panic!("system menu reopened after 閉じる"),
            "blocked" | "halted" => panic!("{} {:?}", loc(&v), v["blocked_reason"]),
            _ => {}
        }
    }
    assert!(frames >= 20);
}

/// 音量调整打开后屏幕上有哪些对象（找滑块）。
#[test]
fn probe_volume_screen_objects() {
    let Some(mut vm) = boot_to_map() else { return };
    vm.debug_set_var("メニューコマンド使用許可", 1).unwrap();
    vm.set_frame_yield(true).unwrap();
    vm.queue_key(77).unwrap();
    for _ in 0..30 {
        if st(&step(&mut vm, 20000)) == "need_choice" {
            break;
        }
    }
    vm.choose("音量調整").unwrap();
    let v = step(&mut vm, 20000);
    println!(
        "VOL status={} {} items={}",
        st(&v),
        loc(&v),
        v["menu_items"]
    );
    let o: serde_json::Value = serde_json::from_str(&vm.session_objects().unwrap()).unwrap();
    for (name, obj) in o.as_object().unwrap() {
        if name == "スライダー（BGM）" {
            println!("SLIDERPROPS {}", obj);
        }
        if name.contains("スライダー")
            || name.contains("音量")
            || name.contains("システムオプション")
        {
            let cbs: Vec<String> = obj
                .as_object()
                .unwrap()
                .iter()
                .filter(|(k, v)| {
                    k.starts_with("PR_ON") && v.as_str().map_or(false, |s| !s.is_empty())
                })
                .map(|(k, v)| format!("{k}={v}"))
                .collect();
            println!(
                "VOLOBJ {name} vis={} src={} left={} top={} w={} h={} cbs={:?}",
                obj.get("PR_VISIBLE").unwrap_or(&serde_json::Value::Null),
                obj.get("PR_SOURCE").unwrap_or(&serde_json::Value::Null),
                obj.get("PR_LEFT").unwrap_or(&serde_json::Value::Null),
                obj.get("PR_TOP").unwrap_or(&serde_json::Value::Null),
                obj.get("PR_WIDTH").unwrap_or(&serde_json::Value::Null),
                obj.get("PR_HEIGHT").unwrap_or(&serde_json::Value::Null),
                cbs
            );
        }
    }
}

/// 探索：系统菜单每一项选中后怎么走（不断言，只打印；blocked/循环要靠这里发现）。
#[test]
fn explore_system_menu_items() {
    for item in ["ステータス表示", "装備", "道具", "捨てる", "音量調整"] {
        let Some(mut vm) = boot_to_map() else { return };
        vm.debug_set_var("メニューコマンド使用許可", 1).unwrap();
        vm.set_frame_yield(true).unwrap();
        vm.queue_key(77).unwrap();
        let mut opened = false;
        for _ in 0..30 {
            if st(&step(&mut vm, 20000)) == "need_choice" {
                opened = true;
                break;
            }
        }
        assert!(opened, "system menu did not open for {item}");
        vm.choose(item).unwrap();
        let mut trail: Vec<String> = Vec::new();
        let mut frames = 0;
        let mut verdict = String::from("(rounds exhausted)");
        for _ in 0..40 {
            let v = step(&mut vm, 20000);
            let s = st(&v);
            let items: Vec<String> = v["menu_items"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let tag = format!(
                "{s}@{}{}",
                loc(&v),
                if items.is_empty() {
                    String::new()
                } else {
                    format!(" items={:?}", items.iter().take(5).collect::<Vec<_>>())
                }
            );
            if trail.last() != Some(&tag) {
                trail.push(tag);
            }
            match s.as_str() {
                "frame" | "max_steps" => {
                    frames += 1;
                    if frames >= 5 {
                        verdict = "back on map".into();
                        break;
                    }
                }
                "blocked" | "halted" => {
                    verdict = format!("BLOCKED at {} : {:?}", loc(&v), v["blocked_reason"]);
                    break;
                }
                "need_choice" => {
                    // 子菜单：优先选带「閉じる/戻る/キャンセル/やめる」的项，否则取消
                    let deep = std::env::var("DEEP").is_ok() && trail.len() < 4;
                    if deep
                        && items.iter().any(|x| {
                            !["閉じる", "戻る", "キャンセル", "やめる"]
                                .iter()
                                .any(|k| x.contains(k))
                        })
                    {
                        let x = items
                            .iter()
                            .find(|x| {
                                !["閉じる", "戻る", "キャンセル", "やめる"]
                                    .iter()
                                    .any(|k| x.contains(k))
                            })
                            .unwrap();
                        vm.choose(x).unwrap();
                    } else if let Some(x) = items.iter().find(|x| {
                        ["閉じる", "戻る", "キャンセル", "やめる"]
                            .iter()
                            .any(|k| x.contains(k))
                    }) {
                        vm.choose(x).unwrap();
                    } else if vm.cancel_menu().is_err() {
                        verdict = format!(
                            "STUCK need_choice at {} items={:?}",
                            loc(&v),
                            items.iter().take(6).collect::<Vec<_>>()
                        );
                        break;
                    }
                }
                "need_action" => {
                    let bs: Vec<&str> = v["buttons"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|b| b.as_str())
                        .collect();
                    let pick = bs
                        .iter()
                        .find(|b| b.ends_with("OK") || b.contains("閉") || b.contains("戻"))
                        .or(bs.first())
                        .map(|b| b.to_string());
                    match pick {
                        Some(b) => vm.click_button(&b).unwrap(),
                        None => {
                            verdict = format!("STUCK need_action at {} (no buttons)", loc(&v));
                            break;
                        }
                    }
                }
                "wait_click" => {
                    println!(
                        "   TEXT at {} batches={} keys={:?}",
                        loc(&v),
                        v["text_batches"],
                        v.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>())
                    );
                    let o: serde_json::Value =
                        serde_json::from_str(&vm.session_objects().unwrap()).unwrap();
                    if let Some(mb) = o.get("メッセージボックス") {
                        println!(
                            "   MSGBOX PR_TEXT={} VISIBLE={}",
                            mb.get("PR_TEXT").unwrap_or(&serde_json::Value::Null),
                            mb.get("PR_VISIBLE").unwrap_or(&serde_json::Value::Null)
                        );
                    }
                    vm.advance().unwrap()
                }
                "waiting_time" => vm.advance_time(3000).unwrap(),
                "need_input" => vm.submit_input("x").unwrap(),
                "need_save_screen" => vm.complete_save_screen(b"x").unwrap(),
                _ => {}
            }
        }
        println!("ITEM {item}: {verdict}");
        for t in trail.iter().take(12) {
            println!("   > {t}");
        }
    }
}

/// 音量调整：宿主设置滑块 -> 脚本的 スライダー変更 更新音量变量；菜单仍等待，随后「閉じる」回到地图。
#[test]
fn volume_sliders_update_script_state() {
    let Some(mut vm) = boot_to_map() else { return };
    vm.debug_set_var("メニューコマンド使用許可", 1).unwrap();
    vm.set_frame_yield(true).unwrap();
    vm.queue_key(77).unwrap();
    for _ in 0..30 {
        if st(&step(&mut vm, 20000)) == "need_choice" {
            break;
        }
    }
    vm.choose("音量調整").unwrap();
    let v = step(&mut vm, 20000);
    assert_eq!(st(&v), "need_choice");
    for (slider, var, val) in [
        ("スライダー（BGM）", "StatusBGMVolume", 400i64),
        ("スライダー（効果音）", "StatusSEVolume", 650),
        ("スライダー（ボイス）", "StatusVoiceVolume", 900),
    ] {
        vm.set_slider(slider, val).unwrap();
        let v = step(&mut vm, 20000);
        println!(
            "SLIDER {slider}={val} -> {} {} {var}={}",
            st(&v),
            loc(&v),
            vm.session_var(var).unwrap()
        );
        assert_eq!(
            st(&v),
            "need_choice",
            "menu should still be waiting after {slider}"
        );
        assert!(
            vm.session_var(var).unwrap().contains(&val.to_string()),
            "{var} not updated"
        );
    }
    // 超出范围会被限制到 PR_MAX
    vm.set_slider("スライダー（BGM）", 99999).unwrap();
    let v = step(&mut vm, 20000);
    println!(
        "CLAMP {} StatusBGMVolume={}",
        st(&v),
        vm.session_var("StatusBGMVolume").unwrap()
    );
    assert!(vm.session_var("StatusBGMVolume").unwrap().contains("1000"));
    assert!(vm.set_slider("存在しない", 1).is_err());
    vm.choose("閉じる").unwrap();
    let mut frames = 0;
    for _ in 0..20 {
        let v = step(&mut vm, 20000);
        if matches!(st(&v).as_str(), "frame" | "max_steps") {
            frames += 1;
        } else if st(&v) == "need_choice" {
            panic!("menu reopened");
        }
    }
    assert!(frames >= 10);
}
