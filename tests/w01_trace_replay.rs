// SPDX-License-Identifier: GPL-3.0-or-later
//! W01: replay the same external input scenario twice and compare the VM/host JSONL trace.
//! Game-specific names and pages exist only in the fixture, never in VM dispatch code here.
use lm_wasm_probe::wasm_api::LmVm;
use serde::Deserialize;
use serde_json::Value;
use std::{fs, path::{Path, PathBuf}};

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    path_cp932_hex: String,
    basename_cp932_hex: String,
    extracted_filename: String,
}

#[derive(Debug, Deserialize)]
struct InputAction {
    when_status: String,
    page: Option<String>,
    action: String,
    value: Option<String>,
    dt_ms: Option<u32>,
    key_code: Option<u8>,
    down: Option<bool>,
    push: Option<bool>,
    #[serde(default = "default_once")]
    once: bool,
}

fn default_once() -> bool { true }

fn decode_hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("valid hex"))
        .collect()
}

fn collect_files(dir: &Path, base: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, base, out);
        } else if path.file_name().map_or(false, |name| name != "index.json") {
            let relative = path
                .strip_prefix(base)
                .expect("file under base")
                .to_string_lossy()
                .replace('/', "\\");
            out.push((relative, path));
        }
    }
}

fn new_vm(root: &Path) -> LmVm {
    let manifest: Vec<ManifestEntry> = serde_json::from_slice(
        &fs::read(root.join("testdata/lsb_manifest.json")).expect("read manifest"),
    ).expect("parse manifest");
    let mut vm = LmVm::new();
    let mut entry_path = None;

    for entry in &manifest {
        let path = decode_hex(&entry.path_cp932_hex);
        let basename = decode_hex(&entry.basename_cp932_hex);
        let bytes = fs::read(root.join("testdata/lsb").join(&entry.extracted_filename))
            .unwrap_or_else(|error| panic!("read {}: {error}", entry.extracted_filename));
        vm.add_page(&path, &basename, &bytes);
        if entry.extracted_filename == "0034_START.lsb" {
            entry_path = Some(path);
        }
    }

    let candidates = fs::read_to_string(root.join("testdata/host_vars.hex"))
        .expect("read host variable candidates");
    vm.set_host_var_candidates(&candidates);

    let txt_root = root.join("testdata/txt");
    let mut files = Vec::new();
    collect_files(&txt_root, &txt_root, &mut files);
    for (relative, path) in files {
        let encoded = encoding_rs::SHIFT_JIS.encode(&relative).0.into_owned();
        vm.add_tsv(&encoded, &fs::read(path).expect("read text resource"));
    }

    vm.set_random_seed(0x1234_5678, 0x9ABC_DEF0);
    vm.start_session(&entry_path.expect("0034_START.lsb in manifest"))
        .expect("start session");
    vm.set_trace_enabled(true).expect("enable trace");
    vm
}

fn run_fixture_once() -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut vm = new_vm(&root);
    let fixture = fs::read_to_string(root.join("tests/fixtures/w01-real-game-input.jsonl"))
        .expect("read W01 input fixture");
    let actions: Vec<InputAction> = fixture
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("parse input JSONL row"))
        .collect();
    let mut consumed = vec![false; actions.len()];
    let mut reached_map = false;

    for round in 0..80 {
        let raw = vm.step_session(6000, false)
            .unwrap_or_else(|error| panic!("round {round}: step_session: {error}"));
        let report: Value = serde_json::from_str(&raw).expect("step report JSON");
        let status = report["status"].as_str().unwrap_or("");
        let page = report["page"].as_str().unwrap_or("");

        let matched = actions.iter().enumerate().find(|(index, action)| {
            action.when_status == status
                && action.page.as_deref().map_or(true, |expected| expected == page)
                && (!action.once || !consumed[*index])
        });

        if let Some((index, action)) = matched {
            match action.action.as_str() {
                "choose" => vm.choose(action.value.as_deref().expect("choice value"))
                    .expect("replay choose"),
                "advance_dialogue" => vm.advance().expect("replay dialogue click"),
                "submit_input" => vm.submit_input(action.value.as_deref().expect("input value"))
                    .expect("replay text input"),
                "advance_time" => vm.advance_time(action.dt_ms.expect("dt_ms"))
                    .expect("replay time advance"),
                "key_state" => {
                    vm.set_key_state(
                        action.key_code.expect("key_code"),
                        action.down.unwrap_or(false),
                        action.push.unwrap_or(true),
                    )
                    .expect("replay keyboard input");
                    reached_map = true;
                    consumed[index] = true;
                    let post_input = vm.step_session(20000, true)
                        .expect("step after keyboard input");
                    let post: Value = serde_json::from_str(&post_input).expect("post-input report");
                    assert_ne!(post["status"].as_str(), Some("blocked"), "{post_input}");
                    vm.clear_key_pushes().expect("clear one-shot keyboard input");
                    break;
                }
                other => panic!("unsupported fixture action: {other}"),
            }
            consumed[index] = true;
        } else if status == "dialogue" || status == "max_steps" {
            // Continue executing without synthesizing an input.
        } else {
            panic!("no fixture action for status={status:?}, page={page:?}: {raw}");
        }
    }

    assert!(reached_map, "fixture did not reach its keyboard-input checkpoint");
    assert!(consumed.iter().filter(|used| **used).count() >= 4);

    let jsonl = vm.take_trace_jsonl().expect("take trace");
    assert!(!jsonl.trim().is_empty(), "trace must not be empty");
    let mut previous_frame = 0u64;
    let mut previous_time_ms = 0u64;
    for (line_no, line) in jsonl.lines().enumerate() {
        let row: Value = serde_json::from_str(line)
            .unwrap_or_else(|error| panic!("invalid trace JSONL line {}: {error}: {line}", line_no + 1));
        let frame = row["frame"].as_u64().expect("trace row has frame");
        let time_ms = row["time_ms"].as_u64().expect("trace row has time_ms");
        assert!(frame >= previous_frame, "trace frame order regressed at line {}", line_no + 1);
        assert!(time_ms >= previous_time_ms, "trace virtual time regressed at line {}", line_no + 1);
        previous_frame = frame;
        previous_time_ms = time_ms;
        if row["kind"] == "step" {
            assert!(row["screens"]["primary"].is_number());
            assert!(row["screens"]["back"].is_number());
            assert!(row["pending"]["type"].is_string());
        }
    }
    assert!(jsonl.contains("\"kind\":\"input\""), "trace must include host inputs");
    assert!(jsonl.contains("\"kind\":\"step\""), "trace must include VM steps");
    jsonl
}

#[test]
fn same_input_jsonl_replays_to_identical_vm_trace() {
    let first = run_fixture_once();
    let second = run_fixture_once();
    assert_eq!(first, second, "W01 replay diverged; first mismatch is shown by assert_eq");
}
