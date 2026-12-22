// SPDX-License-Identifier: GPL-3.0-or-later
use lm_wasm_probe::{
    memory_db,
    vm_eval::{drain_host_calls, drain_missing_props, drain_missing_set_targets, EvalValue},
    wasm_api::LmVm,
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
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

fn dec_cp932(bytes: &[u8]) -> String {
    encoding_rs::SHIFT_JIS.decode(bytes).0.into_owned()
}

fn collect_tsv(dir: &Path, base: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_dir() {
            collect_tsv(&p, base, out);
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

fn fmt_val(v: &EvalValue) -> String {
    match v {
        EvalValue::String(b) => format!("{:?}", dec_cp932(b)),
        EvalValue::Array(items) => {
            let preview: Vec<String> = items.iter().take(6).map(fmt_val).collect();
            if items.len() > 6 {
                format!("[{}, ...({} items)]", preview.join(", "), items.len())
            } else {
                format!("[{}]", preview.join(", "))
            }
        }
        other => format!("{:?}", other),
    }
}

fn fmt_args(args: &[EvalValue]) -> String {
    args.iter().map(fmt_val).collect::<Vec<_>>().join(", ")
}

#[test]
fn map_advance_collects_stubs_and_db_trace() {
    let _dump =
        lm_wasm_probe::vm_eval::FuncCountDump::new("map_advance_collects_stubs_and_db_trace");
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
    collect_tsv(&txt_dir, &txt_dir, &mut files);
    for (rel, p) in &files {
        vm.add_tsv(&cp932(rel), &fs::read(p).unwrap());
    }

    vm.set_random_seed(0x1234_5678, 0x9ABC_DEF0);
    vm.start_session(&entry.unwrap()).unwrap();
    memory_db::set_trace(true);
    let _ = memory_db::drain_trace();

    const MAX_ROUNDS: usize = 80;
    const STEP_BUDGET: u32 = 6000;
    const MAX_CONSECUTIVE_MAX_STEPS: usize = 5;

    let mut stub_calls: BTreeMap<u8, (usize, Vec<String>)> = BTreeMap::new();
    let mut missing_props: BTreeMap<(String, u8, bool), usize> = BTreeMap::new();
    let mut missing_set_targets: BTreeMap<(String, u8), usize> = BTreeMap::new();
    let mut path_trace: Vec<String> = Vec::new();
    let mut dialogues: Vec<String> = Vec::new();
    let mut missing_files: BTreeSet<String> = BTreeSet::new();
    let mut max_steps_streak = 0usize;
    let mut last_action_loc: Option<(String, u64)> = None;

    for round in 0..MAX_ROUNDS {
        let raw = vm.step_session(STEP_BUDGET, true).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();

        for (fid, args) in drain_host_calls() {
            let entry = stub_calls.entry(fid).or_insert((0, Vec::new()));
            entry.0 += 1;
            if entry.1.len() < 4 {
                entry.1.push(fmt_args(&args));
            }
        }
        for (obj, prop, is_read) in drain_missing_props() {
            *missing_props
                .entry((dec_cp932(&obj), prop, is_read))
                .or_insert(0) += 1;
        }
        for (obj, prop) in drain_missing_set_targets() {
            *missing_set_targets
                .entry((dec_cp932(&obj), prop))
                .or_insert(0) += 1;
        }
        let m_hex = vm.take_missing_files();
        if !m_hex.is_empty() {
            for line in m_hex.lines().filter(|l| !l.trim().is_empty()) {
                missing_files.insert(line.trim().to_string());
            }
        }

        let status = v["status"].as_str().unwrap_or("");
        let page = v["page"].as_str().unwrap_or("?").to_string();
        let pc = v["pc"].as_u64().unwrap_or(0);
        let steps = v["steps"].as_u64().unwrap_or(0);
        let dlg = v["dialogue"]["text"].as_str().unwrap_or("");
        if !dlg.is_empty() {
            dialogues.push(dlg.to_string());
        }
        let preview: String = dlg.chars().take(24).collect();
        path_trace.push(format!(
            "r{:02}: status={} page={} pc={} steps={} dlg={:?}",
            round, status, page, pc, steps, preview
        ));

        if status == "max_steps" {
            max_steps_streak += 1;
            if max_steps_streak >= MAX_CONSECUTIVE_MAX_STEPS {
                eprintln!(
                    "stopped after {} consecutive max_steps rounds (likely map loop)",
                    max_steps_streak
                );
                break;
            }
            continue;
        } else {
            max_steps_streak = 0;
        }

        match status {
            "need_choice" => vm.choose("はじめから").unwrap(),
            "wait_click" => vm.advance().unwrap(),
            "need_input" => vm.submit_input("みらい").unwrap(),
            "waiting_time" => vm.advance_time(6000).unwrap(),
            "need_action" => {
                let loc = (page.clone(), pc);
                if last_action_loc.as_ref() == Some(&loc) {
                    eprintln!("stopped: repeated need_action at {:?}", loc);
                    break;
                }
                last_action_loc = Some(loc);
                let btns = v["buttons"].as_array().cloned().unwrap_or_default();
                if let Some(btn) = btns
                    .iter()
                    .filter_map(|b| b.as_str())
                    .find(|b| b.ends_with("OK"))
                    .or_else(|| btns.first().and_then(|b| b.as_str()))
                {
                    vm.click_button(btn).unwrap();
                } else {
                    eprintln!("stopped: need_action with no buttons");
                    break;
                }
            }
            "dialogue" => {}
            "halted" => {
                eprintln!("stopped: halted at {} pc={}", page, pc);
                break;
            }
            "blocked" => {
                eprintln!(
                    "stopped: blocked at {} pc={}: {:?}",
                    page, pc, v["blocked_reason"]
                );
                break;
            }
            other => {
                eprintln!(
                    "stopped: unknown status={} ({:?})",
                    other, v["blocked_reason"]
                );
                break;
            }
        }
    }

    let db_trace = memory_db::drain_trace();
    memory_db::set_trace(false);

    println!(
        "\n=== 1. PATH TRACE ({} rounds, {} dialogues) ===",
        path_trace.len(),
        dialogues.len()
    );
    for line in &path_trace {
        println!("  {}", line);
    }

    println!(
        "\n=== 2. STUB HOST CALLS ({} distinct FUNC ids) ===",
        stub_calls.len()
    );
    for (fid, (count, samples)) in &stub_calls {
        println!(
            "  FUNC 0x{:02X} ({:3}): count={} samples={:?}",
            fid, fid, count, samples
        );
    }

    println!(
        "\n=== 3. DBLoadTsvFile(0x6B) CALLS ({} calls) ===",
        db_trace.load_tsv_calls.len()
    );
    for (table, path, ok) in &db_trace.load_tsv_calls {
        println!(
            "  table={:?} path={:?} ok={}",
            dec_cp932(table),
            dec_cp932(path),
            ok
        );
    }

    println!(
        "\n=== 4. DBSetRecNo(0x5A) CALLS ({} calls) ===",
        db_trace.set_rec_no_calls.len()
    );
    let mut rec_summary: BTreeMap<(String, usize), BTreeSet<i64>> = BTreeMap::new();
    for (table, n, rec_count) in &db_trace.set_rec_no_calls {
        rec_summary
            .entry((dec_cp932(table), *rec_count))
            .or_default()
            .insert(*n);
    }
    for ((table, rec_count), nums) in &rec_summary {
        let vals: Vec<i64> = nums.iter().copied().collect();
        let preview: Vec<i64> = vals.iter().take(20).copied().collect();
        println!(
            "  table={:?} rows={} distinct_rec_nos={} min={:?} max={:?} sample={:?}",
            table,
            rec_count,
            vals.len(),
            vals.first(),
            vals.last(),
            preview
        );
    }

    println!("\n=== 5. MISSING FILES ({}) ===", missing_files.len());
    for f in &missing_files {
        println!("  {}", f);
    }

    println!(
        "\n=== 6. MISSING PROPS ({}) / SET TARGETS ({}) ===",
        missing_props.len(),
        missing_set_targets.len()
    );
    for ((obj, prop, is_read), c) in missing_props.iter().take(15) {
        println!(
            "  prop obj={:?} prop=0x{:02X}({}) read={} count={}",
            obj, prop, prop, is_read, c
        );
    }
    for ((obj, prop), c) in missing_set_targets.iter().take(15) {
        println!(
            "  set_target obj={:?} prop=0x{:02X}({}) count={}",
            obj, prop, prop, c
        );
    }

    assert!(
        dialogues.iter().any(|d| d.contains("もう朝か")),
        "did not reach first dialogue: {:?}",
        dialogues
    );
    assert!(
        !db_trace.load_tsv_calls.is_empty(),
        "expected DBLoadTsvFile(0x6B) to be called at least once"
    );
}

#[test]
fn map_walk_probes_rec_no_and_events() {
    let _dump = lm_wasm_probe::vm_eval::FuncCountDump::new("map_walk_probes_rec_no_and_events");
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
    collect_tsv(&txt_dir, &txt_dir, &mut files);
    for (rel, p) in &files {
        vm.add_tsv(&cp932(rel), &fs::read(p).unwrap());
    }

    vm.set_random_seed(0x1234_5678, 0x9ABC_DEF0);
    vm.start_session(&entry.unwrap()).unwrap();

    // 先推进到进入 000002A1.lsb 地图循环
    for _ in 0..60 {
        let raw = vm.step_session(6000, true).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        match v["status"].as_str().unwrap_or("") {
            "need_choice" => vm.choose("はじめから").unwrap(),
            "wait_click" => vm.advance().unwrap(),
            "need_input" => vm.submit_input("みらい").unwrap(),
            "waiting_time" => vm.advance_time(6000).unwrap(),
            "max_steps" => {
                if v["page"].as_str() == Some("000002A1.lsb") {
                    break;
                }
            }
            "dialogue" => {}
            other => panic!(
                "unexpected setup status: {} ({:?})",
                other, v["blocked_reason"]
            ),
        }
    }

    // 清空开场阶段的 trace，只统计“进入地图后按键走动”的增量
    let _ = drain_host_calls();
    memory_db::set_trace(true);
    let _ = memory_db::drain_trace();

    let mut stub_calls: BTreeMap<u8, (usize, Vec<String>)> = BTreeMap::new();
    let mut events_seen: Vec<String> = Vec::new();
    let mut missing_files: BTreeSet<String> = BTreeSet::new();

    // 依次测试 右(39)、下(40)、左(37)、上(38)，以及确认键(13)
    // 注意：000002A1.lsb 一圈主循环约 7500 步，只在 pc=15..24 检查 @KeyPush，
    // 所以每次按键需给足 9000 步预算让循环扫到 pc=15，再 clear_key_pushes()。
    for &(key, label) in &[
        (39u8, "RIGHT"),
        (40, "DOWN"),
        (37, "LEFT"),
        (38, "UP"),
        (13, "ENTER"),
    ] {
        for tick in 0..6 {
            vm.set_key_state(key, true, true).unwrap();
            let mut raw = vm.step_session(9000, true).unwrap();
            // Wait 现在会让出：遇到 waiting_time 先推进虚拟时间继续跑，
            // 让主循环扫到 pc=15 看见按键之后，才清除 @KeyPush。
            for _ in 0..16 {
                let w: serde_json::Value = serde_json::from_str(&raw).unwrap();
                if w["status"] != "waiting_time" {
                    break;
                }
                vm.advance_time(400).unwrap();
                raw = vm.step_session(9000, true).unwrap();
            }
            let _ = vm.advance_time(400);
            let _ = vm.clear_key_pushes();

            for (fid, args) in drain_host_calls() {
                let e = stub_calls.entry(fid).or_insert((0, Vec::new()));
                e.0 += 1;
                if e.1.len() < 4 {
                    e.1.push(fmt_args(&args));
                }
            }
            let m_hex = vm.take_missing_files();
            if !m_hex.is_empty() {
                for line in m_hex.lines().filter(|l| !l.trim().is_empty()) {
                    missing_files.insert(line.trim().to_string());
                }
            }

            let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
            let status = v["status"].as_str().unwrap_or("");
            let page = v["page"].as_str().unwrap_or("?");
            let pc = v["pc"].as_u64().unwrap_or(0);
            let dlg = v["dialogue"]["text"].as_str().unwrap_or("");
            if true {
                events_seen.push(format!(
                    "{} t{:02}: status={} page={} pc={} dlg={:?}",
                    label, tick, status, page, pc, dlg
                ));
            }
            match status {
                "wait_click" => vm.advance().unwrap(),
                "need_choice" => vm.choose("はじめから").unwrap(),
                "need_input" => vm.submit_input("みらい").unwrap(),
                "waiting_time" => vm.advance_time(6000).unwrap(),
                "blocked" | "halted" => {
                    events_seen.push(format!("  -> stopped: {:?}", v["blocked_reason"]));
                    break;
                }
                _ => {}
            }
        }
        vm.set_key_state(key, false, false).unwrap();
        if matches!(label, "RIGHT" | "DOWN" | "LEFT" | "UP" | "ENTER") {
            if let Ok(objs) = vm.session_objects() {
                if let Ok(ov) = serde_json::from_str::<serde_json::Value>(&objs) {
                    let hero = &ov["主人公"];
                    println!("  [HERO JSON after {}] {}", label, hero);
                    println!(
                        "  [POS PR_LEFT/TOP after {}] {:?}",
                        label,
                        positions(&vm).get("主人公")
                    );
                }
            }
        }
    }

    // 临时渲染诊断：列出当前场景中带图片来源的对象。
    let scene_raw = vm.session_objects().unwrap();
    let scene: serde_json::Value = serde_json::from_str(&scene_raw).unwrap();
    if let Some(objects) = scene.as_object() {
        println!("\n=== RENDER OBJECT SNAPSHOT ({}) ===", objects.len());
        for (id, p) in objects {
            let Some(source) = p.get("PR_SOURCE").and_then(|v| v.as_str()) else {
                continue;
            };
            if source.is_empty() {
                continue;
            }
            let field = |key: &str| p.get(key).map_or("-".to_string(), |v| v.to_string());
            println!(
                "[RENDER OBJ] id={:?} name={} source={:?} left={} top={} visible={} priority={} width={} height={} parent={}",
                id,
                field("PR_NAME"),
                source,
                field("PR_LEFT"),
                field("PR_TOP"),
                field("PR_VISIBLE"),
                field("PR_PRIORITY"),
                field("PR_WIDTH"),
                field("PR_HEIGHT"),
                field("PR_PARENT"),
            );
        }
    }

    let db_trace = memory_db::drain_trace();
    memory_db::set_trace(false);

    println!("\n=== WALK EVENTS ({}) ===", events_seen.len());
    for line in events_seen.iter().take(40) {
        println!("  {}", line);
    }

    println!("\n=== WALK STUB CALLS ({}) ===", stub_calls.len());
    for (fid, (count, samples)) in &stub_calls {
        println!(
            "  FUNC 0x{:02X} ({:3}): count={} samples={:?}",
            fid, fid, count, samples
        );
    }

    println!(
        "\n=== WALK DBLoadTsvFile ({}) ===",
        db_trace.load_tsv_calls.len()
    );
    for (table, path, ok) in &db_trace.load_tsv_calls {
        println!(
            "  table={:?} path={:?} ok={}",
            dec_cp932(table),
            dec_cp932(path),
            ok
        );
    }

    println!(
        "\n=== WALK DBSetRecNo ({}) ===",
        db_trace.set_rec_no_calls.len()
    );
    let mut rec_summary: BTreeMap<(String, usize), BTreeSet<i64>> = BTreeMap::new();
    for (table, n, rec_count) in &db_trace.set_rec_no_calls {
        rec_summary
            .entry((dec_cp932(table), *rec_count))
            .or_default()
            .insert(*n);
    }
    for ((table, rec_count), nums) in &rec_summary {
        let vals: Vec<i64> = nums.iter().copied().collect();
        println!(
            "  table={:?} rows={} distinct={} min={:?} max={:?} values={:?}",
            table,
            rec_count,
            vals.len(),
            vals.first(),
            vals.last(),
            vals
        );
    }

    println!("\n=== WALK MISSING FILES ({}) ===", missing_files.len());
    for f in &missing_files {
        println!("  {}", f);
    }

    assert!(
        !db_trace.set_rec_no_calls.is_empty(),
        "expected DBSetRecNo calls while walking on the map"
    );
    assert!(
        db_trace
            .load_tsv_calls
            .iter()
            .any(|(_, path, ok)| *ok && dec_cp932(path).contains("外map01通行設定")),
        "expected protagonist to walk out of home into 外MAP01: {:?}",
        db_trace
            .load_tsv_calls
            .iter()
            .map(|(t, p, ok)| (dec_cp932(t), dec_cp932(p), *ok))
            .collect::<Vec<_>>()
    );
}

#[derive(Default)]
struct ProbeStats {
    stub_calls: BTreeMap<u8, (usize, Vec<String>)>,
    missing_files: BTreeSet<String>,
    dialogues: Vec<String>,
    pages_visited: BTreeSet<String>,
    tsv_loaded: Vec<String>,
    total_rec_no_calls: usize,
    blocked_note: Option<String>,
    get_int_calls: Vec<(String, i64, i64, i64)>,
    sources: BTreeSet<String>,
}

fn flush_db(st: &mut ProbeStats, label: &str, idx: usize) -> bool {
    let tr = memory_db::drain_trace();
    st.total_rec_no_calls += tr.set_rec_no_calls.len();
    for (t, rec, field, v) in &tr.get_int_calls {
        st.get_int_calls.push((dec_cp932(t), *rec, *field, *v));
    }
    for (_, path, ok) in tr.load_tsv_calls {
        let s = format!("{} (ok={})", dec_cp932(&path), ok);
        println!("  [{} #{:02}] LOAD_TSV: {}", label, idx, s);
        st.tsv_loaded.push(s);
    }
    !tr.set_rec_no_calls.is_empty()
}

fn handle_step(
    vm: &mut LmVm,
    st: &mut ProbeStats,
    raw: &str,
    label: &str,
    step_idx: usize,
) -> Result<bool, String> {
    for (fid, args) in drain_host_calls() {
        let e = st.stub_calls.entry(fid).or_insert((0, Vec::new()));
        e.0 += 1;
        if e.1.len() < 4 {
            e.1.push(fmt_args(&args));
        }
    }
    let m_hex = vm.take_missing_files();
    if !m_hex.is_empty() {
        for line in m_hex.lines().filter(|l| !l.trim().is_empty()) {
            st.missing_files.insert(line.trim().to_string());
        }
    }
    let v: serde_json::Value = serde_json::from_str(raw).unwrap();
    let status = v["status"].as_str().unwrap_or("");
    let page = v["page"].as_str().unwrap_or("?").to_string();
    let pc = v["pc"].as_u64().unwrap_or(0);
    st.pages_visited.insert(page.clone());
    if std::env::var_os("LM_SOURCES_OUT").is_some() {
        collect_sources(vm, &mut st.sources);
    }

    if let Some(d) = v["dialogue"]["text"].as_str() {
        if !d.is_empty() {
            println!(
                "  [{} #{:02}] DLG ({} pc={}): {}",
                label, step_idx, page, pc, d
            );
            st.dialogues.push(d.to_string());
        }
    }
    match status {
        "waiting_time" => {
            vm.advance_time(6000).unwrap();
            // 无头宿主模拟一次性 Cinema 播放结束：真实宿主（index.html:402）播完 LCM 一次性
            // 特效后调用 remove_object。脚本在 `Wait Calc=Exists(移動ムービー) Time=0` 上
            // 无限等待它消失（W-03 之后不再被旧模型的“立即完成”掩盖；播放器状态机属 W-10/W-11）。
            // 游戏特例只出现在测试输入里，不进入 VM。
            let _ = vm.remove_object("移動ムービー");
            Ok(true)
        }
        "wait_click" => {
            vm.advance().unwrap();
            Ok(true)
        }
        "need_choice" => {
            vm.choose("はじめから").unwrap();
            Ok(true)
        }
        "need_input" => {
            vm.submit_input("みらい").unwrap();
            Ok(true)
        }
        "need_action" => {
            let btns = v["buttons"].as_array().cloned().unwrap_or_default();
            if let Some(btn) = btns.first().and_then(|b| b.as_str()) {
                vm.click_button(btn).unwrap();
                Ok(true)
            } else {
                Err(format!("need_action without buttons at {} pc={}", page, pc))
            }
        }
        "blocked" | "halted" => Err(format!(
            "{} at {} pc={}: {:?}",
            status, page, pc, v["blocked_reason"]
        )),
        _ => Ok(false),
    }
}

fn press_once(vm: &mut LmVm, st: &mut ProbeStats, key: u8, label: &str, idx: usize) -> bool {
    vm.set_key_state(key, true, true).unwrap();
    let mut fired = false;
    for _ in 0..25 {
        let raw = vm.step_session(200, true).unwrap();
        {
            let _ = vm.advance_time(400);
        }
        if flush_db(st, label, idx) {
            fired = true;
        }
        match handle_step(vm, st, &raw, label, idx) {
            Ok(true) => {
                let _ = vm.clear_key_pushes();
                let _ = vm.set_key_state(key, false, false);
                for _ in 0..8 {
                    let r2 = vm.step_session(2000, true).unwrap();
                    {
                        let _ = vm.advance_time(400);
                    }
                    flush_db(st, label, idx);
                    match handle_step(vm, st, &r2, label, idx) {
                        Ok(true) => continue,
                        Ok(false) => break,
                        Err(e) => {
                            st.blocked_note = Some(e);
                            return false;
                        }
                    }
                }
                return true;
            }
            Ok(false) => {}
            Err(e) => {
                st.blocked_note = Some(e);
                return false;
            }
        }
        if fired {
            break;
        }
    }
    let _ = vm.clear_key_pushes();
    let _ = vm.set_key_state(key, false, false);
    for _ in 0..6 {
        let r2 = vm.step_session(1500, true).unwrap();
        {
            let _ = vm.advance_time(400);
        }
        flush_db(st, label, idx);
        match handle_step(vm, st, &r2, label, idx) {
            Ok(true) => continue,
            Ok(false) => break,
            Err(e) => {
                st.blocked_note = Some(e);
                return false;
            }
        }
    }
    true
}

#[test]
fn map_outer_world_and_combat_probe() {
    let _dump = lm_wasm_probe::vm_eval::FuncCountDump::new("map_outer_world_and_combat_probe");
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
    collect_tsv(&txt_dir, &txt_dir, &mut files);
    for (rel, p) in &files {
        vm.add_tsv(&cp932(rel), &fs::read(p).unwrap());
    }

    vm.set_random_seed(0x1234_5678, 0x9ABC_DEF0);
    vm.start_session(&entry.unwrap()).unwrap();

    for _ in 0..20 {
        let raw = vm.step_session(6000, true).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        match v["status"].as_str().unwrap_or("") {
            "need_choice" => vm.choose("はじめから").unwrap(),
            "wait_click" => vm.advance().unwrap(),
            "need_input" => vm.submit_input("みらい").unwrap(),
            "waiting_time" => vm.advance_time(6000).unwrap(),
            "max_steps" => break,
            "dialogue" => {}
            other => panic!(
                "unexpected setup status: {} ({:?})",
                other, v["blocked_reason"]
            ),
        }
    }

    let _ = drain_host_calls();
    memory_db::set_trace(true);
    let _ = memory_db::drain_trace();

    let mut st = ProbeStats::default();

    // 第 1 段：出自宅 -> 外MAP01 -> 外MAP02
    let mut in_map02 = false;
    for i in 0..4 {
        if !press_once(&mut vm, &mut st, 39, "HOME_R", i) {
            break;
        }
    }
    for i in 0..6 {
        if !press_once(&mut vm, &mut st, 40, "HOME_D", i) {
            break;
        }
    }
    for i in 0..16 {
        if !press_once(&mut vm, &mut st, 39, "TO_MAP02", i) {
            break;
        }
        if st
            .tsv_loaded
            .iter()
            .any(|s| s.contains("外map02(i02)通行設定"))
        {
            in_map02 = true;
            break;
        }
    }
    println!("  [CHECKPOINT] in_map02={}", in_map02);

    // 第 2 段：在 外MAP02(I02) 精确走到 (12,2) 捡药草 -> (8,6) 找老人 -> 进 外MAP03 遇怪战斗
    if st.blocked_note.is_none() && in_map02 {
        let precise_plan: &[(u8, &str, usize)] = &[
            (40, "ALIGN_DOWN", 10),
            (39, "ALIGN_ROCK", 11),
            (38, "TO_HERB_U", 8),
            (39, "TO_HERB_R", 1),
            (13, "PICK_HERB", 2),
            (40, "TO_ELDER_D", 4),
            (37, "TO_ELDER_L", 4),
            (13, "TALK_ELDER", 2),
            (39, "TO_MAP03", 10),
            (40, "ROAM_D", 5),
            (37, "ROAM_L", 5),
            (38, "ROAM_U", 5),
            (66, "SKILL_B", 3),
            (13, "ROAM_ENTER", 3),
        ];
        'plan: for &(key, label, count) in precise_plan {
            for i in 0..count {
                if !press_once(&mut vm, &mut st, key, label, i) {
                    break 'plan;
                }
            }
        }
    }

    memory_db::set_trace(false);

    println!(
        "
=== OUTER PAGES VISITED ({}) ===",
        st.pages_visited.len()
    );
    println!("  {:?}", st.pages_visited);
    println!(
        "
=== OUTER TSV LOADED ({}) ===",
        st.tsv_loaded.len()
    );
    for t in &st.tsv_loaded {
        println!("  {}", t);
    }
    println!(
        "
=== OUTER BLOCKED/STOPPED ==="
    );
    println!("  {:?}", st.blocked_note);
    println!(
        "
=== OUTER STUB CALLS ({}) ===",
        st.stub_calls.len()
    );
    for (fid, (count, samples)) in &st.stub_calls {
        println!(
            "  FUNC 0x{:02X} ({:3}): count={} samples={:?}",
            fid, fid, count, samples
        );
    }
    println!(
        "
=== OUTER DBSetRecNo ({}) ===",
        st.total_rec_no_calls
    );
    println!(
        "
=== OUTER MISSING FILES ({}) ===",
        st.missing_files.len()
    );
    for f in &st.missing_files {
        println!("  {}", f);
    }

    // 回归保护：I02 采药任务 -> 外MAP03。TSV 载入顺序为 外map02(i02) -> 外map02 -> 外map03。
    assert!(in_map02, "never entered 外MAP02(I02)");
    let pos = |needle: &str| st.tsv_loaded.iter().position(|s| s.contains(needle));
    let order = (
        pos("外map02(i02)通行設定"),
        pos("外map02通行設定"),
        pos("外map03通行設定"),
    );
    assert!(
        matches!(order, (Some(a), Some(b), Some(c)) if a < b && b < c),
        "expected tsv load order i02 < map02 < map03, got {:?}",
        order
    );
    assert!(
        st.missing_files.is_empty(),
        "scripts asked for files that were not injected: {:?}",
        st.missing_files
    );
    assert!(st.total_rec_no_calls > 0, "expected DBSetRecNo calls");
    // 诊断钩子：把路线上出现过的全部 PR_SOURCE 写出来，供按需导出素材使用。
    if let Some(path) = std::env::var_os("LM_SOURCES_OUT") {
        let text: String = st.sources.iter().map(|s| format!("{}\n", s)).collect();
        fs::write(path, text).unwrap();
    }
}

fn positions(vm: &LmVm) -> BTreeMap<String, (i64, i64)> {
    let mut out = BTreeMap::new();
    let Ok(raw) = vm.session_objects() else {
        return out;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return out;
    };
    let Some(objs) = v.as_object() else {
        return out;
    };
    for (name, props) in objs {
        let Some(p) = props.as_object() else { continue };
        let pick = |exact: &str, needle: &str| -> Option<i64> {
            p.get(exact)
                .or_else(|| {
                    p.iter()
                        .find(|(k, _)| k.to_uppercase().contains(needle))
                        .map(|(_, x)| x)
                })
                .and_then(|x| x.as_f64())
                .map(|f| f.round() as i64)
        };
        if let (Some(l), Some(t)) = (pick("PR_LEFT", "LEFT"), pick("PR_TOP", "TOP")) {
            out.insert(name.clone(), (l, t));
        }
    }
    out
}

// 探针（不断言）：判别 DBSetRecNo 记录号起点。
// 打印每次按键前后位置变化的对象，以及该按键期间 DBGetInt 的 (记录号, 字段, 值)。
#[test]
fn map_rec_base_discovery() {
    let _dump = lm_wasm_probe::vm_eval::FuncCountDump::new("map_rec_base_discovery");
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
    collect_tsv(&txt_dir, &txt_dir, &mut files);
    for (rel, p) in &files {
        vm.add_tsv(&cp932(rel), &fs::read(p).unwrap());
    }
    vm.set_random_seed(0x1234_5678, 0x9ABC_DEF0);
    vm.start_session(&entry.unwrap()).unwrap();
    for _ in 0..20 {
        let raw = vm.step_session(6000, true).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        match v["status"].as_str().unwrap_or("") {
            "need_choice" => vm.choose("はじめから").unwrap(),
            "wait_click" => vm.advance().unwrap(),
            "need_input" => vm.submit_input("みらい").unwrap(),
            "waiting_time" => vm.advance_time(6000).unwrap(),
            "max_steps" => break,
            "dialogue" => {}
            other => panic!(
                "unexpected setup status: {} ({:?})",
                other, v["blocked_reason"]
            ),
        }
    }
    let _ = drain_host_calls();
    memory_db::set_trace(true);
    let _ = memory_db::drain_trace();
    let mut st = ProbeStats::default();

    let start = positions(&vm);
    println!(
        "\n=== REC-BASE: OBJECTS WITH LEFT/TOP at start ({}) ===",
        start.len()
    );
    for (k, v) in start.iter().take(20) {
        println!("  {} {:?}", k, v);
    }

    let route: &[(u8, &str, usize)] = &[(39, "HOME_R", 4), (40, "HOME_D", 6), (39, "TO_MAP02", 16)];
    let mut printed = 0usize;
    'route: for &(key, label, count) in route {
        for i in 0..count {
            let before = positions(&vm);
            let n0 = st.get_int_calls.len();
            let ok = press_once(&mut vm, &mut st, key, label, i);
            let after = positions(&vm);
            let moved: Vec<String> = after
                .iter()
                .filter_map(|(k, a)| match before.get(k) {
                    Some(b) if b != a => Some(format!("{}: {:?}->{:?}", k, b, a)),
                    _ => None,
                })
                .collect();
            if !moved.is_empty() && printed < 14 {
                printed += 1;
                println!(
                    "  [{} #{:02}] moved({}): {}",
                    label,
                    i,
                    moved.len(),
                    moved
                        .iter()
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(" | ")
                );
                let mut seen: BTreeMap<(i64, i64, i64), usize> = BTreeMap::new();
                for (_, rec, field, val) in &st.get_int_calls[n0..] {
                    *seen.entry((*rec, *field, *val)).or_insert(0) += 1;
                }
                let list: Vec<String> = seen
                    .iter()
                    .take(8)
                    .map(|((r, f, v), c)| format!("rec={} field={} val={} x{}", r, f, v, c))
                    .collect();
                println!("      GetInt: {}", list.join("; "));
            }
            if !ok {
                break 'route;
            }
        }
    }
    memory_db::set_trace(false);
    println!(
        "=== REC-BASE: total GetInt calls {} ; blocked={:?}",
        st.get_int_calls.len(),
        st.blocked_note
    );
}

fn collect_sources(vm: &LmVm, out: &mut BTreeSet<String>) {
    let Ok(raw) = vm.session_objects() else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return;
    };
    let Some(objs) = v.as_object() else { return };
    for props in objs.values() {
        if let Some(s) = props.get("PR_SOURCE").and_then(|x| x.as_str()) {
            if !s.is_empty() {
                out.insert(s.to_string());
            }
        }
    }
}
