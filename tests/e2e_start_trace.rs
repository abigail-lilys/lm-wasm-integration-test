use lm_wasm_probe::lsb::LsbScript;
use lm_wasm_probe::vm_eval::EvalValue;
use lm_wasm_probe::vm_project::{ProjectStepOutcome, VmProject, VmProjectRuntime};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

const ENTRY_FILE: &str = "0034_START.lsb";
const MAX_STEPS: usize = 6000;

thread_local! {
    /// 无头菜单选择的进度：0 = 待投递 クリック，1 = 待投递 決定，2 = 完成或放弃。
    static MENU_EVENTS: std::cell::Cell<u8> = std::cell::Cell::new(0);
}
/// 棘轮：第一个 Stub 出现的步数下限，实现一批命令后上调。
const FIRST_STUB_AT_LEAST: usize = 0;
/// 棘轮：trace 至少要推进到的步数（被 block/Stub 之前）。推进后上调。
const MIN_STEPS_REACHED: usize = 620;

/// 未实现 FUNC 的聚合：id -> (调用次数, 名字)
static HOSTSEEN: std::sync::Mutex<BTreeMap<u8, (usize, String)>> =
    std::sync::Mutex::new(BTreeMap::new());

/// stub 下“越界读悄悄返回 0”的聚合：(页面, 种类) -> 次数，以及首个样本 (下标, 长度)
static OOBSEEN: std::sync::Mutex<BTreeMap<(String, String), (usize, usize, usize)>> =
    std::sync::Mutex::new(BTreeMap::new());

/// 当前 step() 里确有执行语义的命令（Label 由 IR 解析，运行时空操作即正确）。
const IMPL: &[&str] = &[
    "TextIns",
    "If",
    "Elseif",
    "Else",
    "Wait",
    "WhileInit",
    "While",
    "WhileLoop",
    "Break",
    "Continue",
    "Calc",
    "VarNew",
    "VarDel",
    "SetProp",
    "ObjDel",
    "Comment",
    "Label",
    "Jump",
    "Call",
    "Exit",
    "BoxNew",
    "ImgNew",
    "MesNew",
    "Timer",
    "Movie",
    "Cinema",
    "Caption",
    "Menu",
    "Button",
    "ParticleNew",
    "FireNew",
    "Sound",
    "EditNew",
    "MemoNew",
    "MapImgNew",
    "WaveNew",
    "TileNew",
    "SliderNew",
    "ScrollbarNew",
    "GaugeNew",
    "CGCaption",
    "PrevMenuNew",
    "FormatHist",
    "MovieStop",
    "PropMotion",
    "Flip",
];
/// 这些命令是 Stub 时继续跑只会产生垃圾轨迹，必须停。
const CONTROL: &[&str] = &[
    "While",
    "WhileInit",
    "WhileLoop",
    "Break",
    "Continue",
    "DoEvent",
    "IFDEF",
    "IFNDEF",
    "ENDIF",
];
/// 首句对话标志（语料里 TextIns 1253 次，MesNew 仅 22 次，TextIns 才是写字命令）。
const DIALOGUE: &[&str] = &["TextIns"];

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    archive_index: usize,
    archive_path: String,
    path_cp932_hex: String,
    basename_cp932_hex: String,
    extracted_filename: String,
}

fn ctx_map_name(rt: &VmProjectRuntime) -> Option<String> {
    let k = encoding_rs::SHIFT_JIS
        .encode("現在のMAP位置")
        .0
        .into_owned();
    match rt.eval_context().get(&k) {
        Some(EvalValue::String(b)) => Some(encoding_rs::SHIFT_JIS.decode(b).0.into_owned()),
        _ => None,
    }
}

fn decode_hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
enum Outcome {
    Done,
    Goto(String, usize),
    Exit,
    Stub(String),
    Waiting { deadline_ms: u64, stop_event: bool },
    Blocked(String),
}

struct Rt {
    rt: VmProjectRuntime,
    names: Vec<String>,
    dialogues: usize,
    input_submitted: bool,
    keys: std::collections::VecDeque<u16>,
    pushed: bool,
}

impl Rt {
    fn load(entry_file: &str, host: &BTreeMap<Vec<u8>, EvalValue>) -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let m: Vec<ManifestEntry> =
            serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
                .unwrap();
        let mut scripts = Vec::new();
        let mut names = Vec::new();
        let mut entry_path = None;
        for (i, e) in m.iter().enumerate() {
            assert_eq!(e.archive_index, i);
            let path = decode_hex(&e.path_cp932_hex);
            let base = decode_hex(&e.basename_cp932_hex);
            if e.extracted_filename == entry_file {
                entry_path = Some(path.clone());
            }
            let data = fs::read(root.join("testdata/lsb").join(&e.extracted_filename))
                .unwrap_or_else(|x| panic!("read {}: {}", e.archive_path, x));
            let script = LsbScript::parse(&data)
                .unwrap_or_else(|x| panic!("parse {}: {}", e.archive_path, x));
            scripts.push((path, base, script));
            names.push(e.extracted_filename.clone());
        }
        let project = VmProject::from_scripts_with_basenames(scripts).unwrap();
        let mut rt =
            VmProjectRuntime::new(project, &entry_path.expect("entry not in manifest")).unwrap();
        for (k, v) in host {
            rt.eval_context_mut().set(k.clone(), v.clone());
        }
        lm_wasm_probe::memory_db::reset_tables();
        lm_wasm_probe::memory_db::set_trace(true);
        inject_txt(&root);
        lm_wasm_probe::vm_eval::set_host_stub(true);
        Rt {
            rt,
            names,
            dialogues: 0,
            input_submitted: false,
            keys: parse_keys(),
            pushed: false,
        }
    }

    /// 无头追踪到玩家名称输入页时，复用 WASM API 的真实交互语义：
    /// 写入 Edit 的 PR_TEXT，再触发 OK 按钮的 PR_ONNOTIFY 回调。
    /// 只在 0103 PC130（输入框和按钮全部创建完成、While 等待关闭）注入。
    fn submit_input_if_ready(&mut self) {
        if self.input_submitted {
            return;
        }
        let page = self.rt.current_page_index().unwrap_or(usize::MAX);
        let pc = self.rt.pc().map(|p| p.0).unwrap_or(usize::MAX);
        if self.name(page) != "0103_文字列入力.lsb" || pc != 130 {
            return;
        }

        let key_label = encoding_rs::SHIFT_JIS.encode("キー押下").0.into_owned();
        let (edit_name, button) = {
            let ctx = self.rt.eval_context();
            let mut names: Vec<Vec<u8>> = ctx.objects().iter().cloned().collect();
            names.sort();
            let mut edit_name = None;
            let mut button = None;

            for name in names {
                let notify = match ctx.get_object_property(&name, 33) {
                    Some(EvalValue::String(value)) if !value.is_empty() => value.clone(),
                    _ => continue,
                };
                let label = notify.rsplit(|&b| b == b':').next().unwrap_or(&[]);
                if label == key_label.as_slice() {
                    edit_name = Some(name);
                } else if name.ends_with(b"OK") {
                    button = Some((name, notify));
                }
            }
            (edit_name, button)
        };

        let edit_name = match edit_name {
            Some(name) => name,
            None => return,
        };
        let (button_name, notify) = match button {
            Some(button) => button,
            None => return,
        };
        let input = std::env::var("INPUT_TEXT").unwrap_or_else(|_| "みらい".to_string());
        let input_bytes = encoding_rs::SHIFT_JIS.encode(&input).0.into_owned();

        self.rt.eval_context_mut().set_object_property(
            &edit_name,
            50, // PR_TEXT
            EvalValue::String(input_bytes),
        );
        self.rt
            .eval_context_mut()
            .set(b"@Sender".to_vec(), EvalValue::String(button_name.clone()));
        self.rt
            .invoke_event_target(&notify)
            .unwrap_or_else(|error| panic!("invoke input OK callback failed: {error}"));
        self.input_submitted = true;
        println!("     [inject] input {} = {}", sj(&edit_name), input);
    }

    fn write_pushes(&mut self, key: Option<usize>) {
        let ctx = self.rt.eval_context_mut();
        let mut arr = vec![EvalValue::Int(0); 256];
        if let Some(k) = key {
            arr[k] = EvalValue::Int(1);
        }
        ctx.set(b"@KeyPush".to_vec(), EvalValue::Array(arr));
    }

    /// 按键注入（环境变量 KEYS，如 "39*4,40*6"）：
    /// 地图主循环 0005_000002A1.lsb 只在 PC 15 检查 @KeyPush，PC 11 是下一圈的循环头。
    /// 因此在 PC 15 之前置位一个键，到下一次 PC 11 清零，一次注入 = 走一格。
    fn drive_keys(&mut self) {
        // GOD=1：测试用，地图主循环 PC15 时把主角 HP 补满，避免被硬怪打死打断路线。
        if std::env::var("GOD").is_ok() {
            let page = self.rt.current_page_index().unwrap_or(usize::MAX);
            let pc = self.rt.pc().map(|p| p.0).unwrap_or(usize::MAX);
            if self.name(page) == "0005_000002A1.lsb" && pc == 15 {
                let enc = |t: &str| encoding_rs::SHIFT_JIS.encode(t).0.into_owned();
                let max = match self.rt.eval_context().get(&enc("主人公HPMAX")) {
                    Some(EvalValue::Int(v)) => Some(*v),
                    _ => None,
                };
                if let Some(m) = max {
                    self.rt
                        .eval_context_mut()
                        .set(enc("主人公HP"), EvalValue::Int(m));
                }
            }
        }
        // BOOST=N：测试用，地图主循环 PC15 时把主角数值抬到至少 N（攻/防），HPMAX 至少 N*10，并补满 HP。
        if let Some(n) = std::env::var("BOOST")
            .ok()
            .and_then(|x| x.parse::<i64>().ok())
        {
            let page = self.rt.current_page_index().unwrap_or(usize::MAX);
            let pc = self.rt.pc().map(|p| p.0).unwrap_or(usize::MAX);
            if self.name(page) == "0005_000002A1.lsb" && pc == 15 {
                let enc = |t: &str| encoding_rs::SHIFT_JIS.encode(t).0.into_owned();
                for (name, floor) in [
                    ("主人公の攻撃力", n),
                    ("主人公の防御力", n),
                    ("主人公HPMAX", n * 10),
                ] {
                    let cur = match self.rt.eval_context().get(&enc(name)) {
                        Some(EvalValue::Int(v)) => Some(*v),
                        _ => None,
                    };
                    if let Some(c) = cur {
                        if c < floor {
                            self.rt
                                .eval_context_mut()
                                .set(enc(name), EvalValue::Int(floor));
                        }
                    }
                }
                let max = match self.rt.eval_context().get(&enc("主人公HPMAX")) {
                    Some(EvalValue::Int(v)) => Some(*v),
                    _ => None,
                };
                if let Some(m) = max {
                    self.rt
                        .eval_context_mut()
                        .set(enc("主人公HP"), EvalValue::Int(m));
                }
            }
        }
        // FORCE_VARS="名字=整数;名字=整数"：测试用，地图主循环 PC15 时强制写入变量，保持原类型（Bool 或 Int）。
        // 例：FORCE_VARS="イベント発生中！フラグ=0" 绕过 外MAP15 东出口的剧情锁（0005 PC1264）。
        if let Ok(spec) = std::env::var("FORCE_VARS") {
            let page = self.rt.current_page_index().unwrap_or(usize::MAX);
            let pc = self.rt.pc().map(|p| p.0).unwrap_or(usize::MAX);
            if self.name(page) == "0005_000002A1.lsb" && pc == 15 {
                for item in spec.split(';') {
                    let Some((name, value)) = item.split_once('=') else {
                        continue;
                    };
                    let Ok(v) = value.trim().parse::<i64>() else {
                        continue;
                    };
                    let key = encoding_rs::SHIFT_JIS.encode(name.trim()).0.into_owned();
                    let new = match self.rt.eval_context().get(&key) {
                        Some(EvalValue::Bool(_)) => EvalValue::Bool(v != 0),
                        _ => EvalValue::Int(v),
                    };
                    self.rt.eval_context_mut().set(key, new);
                }
            }
        }
        // 任意地图：PC15 且未 pushed 时，若怪在四邻则优先撞它（走路撞击=攻击），避免站着挨打。
        {
            let page = self.rt.current_page_index().unwrap_or(usize::MAX);
            if self.name(page) == "0005_000002A1.lsb" {
                let pc = self.rt.pc().map(|p| p.0).unwrap_or(usize::MAX);
                if pc == 15 && !self.pushed {
                    if let Some(k) = self.adjacent_attack_key() {
                        self.write_pushes(Some(k as usize));
                        self.pushed = true;
                        return;
                    }
                }
            }
        }
        if self.keys.is_empty() && !self.pushed {
            if std::env::var("CHASE").is_ok() {
                self.chase_push();
            }
            return;
        }
        let page = self.rt.current_page_index().unwrap_or(usize::MAX);
        if self.name(page) != "0005_000002A1.lsb" {
            return;
        }
        let pc = self.rt.pc().map(|p| p.0).unwrap_or(usize::MAX);
        if pc == 11 && self.pushed {
            self.write_pushes(None);
            self.pushed = false;
        } else if pc == 15 && !self.pushed {
            while let Some(&f) = self.keys.front() {
                if f == 3000 || f == 3001 || f == 3002 {
                    let ready = if f == 3000 {
                        self.stage_ready_i03_4()
                    } else if f == 3001 {
                        self.stage_ready_i03_6()
                    } else {
                        self.stage_ready_boss01()
                    };
                    if ready {
                        if f == 3002 {
                            let enc = |t: &str| encoding_rs::SHIFT_JIS.encode(t).0.into_owned();
                            self.rt
                                .eval_context_mut()
                                .set(enc("主人公位置x"), EvalValue::Int(650));
                            self.rt
                                .eval_context_mut()
                                .set(enc("主人公位置y"), EvalValue::Int(200));
                            println!("     [boss] ボス01 已死，主角放到 (650,200)，准备开宝箱");
                        }
                        self.keys.pop_front();
                    } else {
                        if std::env::var("CHASE").is_ok() {
                            self.chase_push();
                        }
                        return;
                    }
                } else if f >= 4000 {
                    let enc = |t: &str| encoding_rs::SHIFT_JIS.encode(t).0.into_owned();
                    let (x, y) = (((f - 4000) / 20) as i64 * 50, ((f - 4000) % 20) as i64 * 50);
                    self.rt
                        .eval_context_mut()
                        .set(enc("主人公位置x"), EvalValue::Int(x));
                    self.rt
                        .eval_context_mut()
                        .set(enc("主人公位置y"), EvalValue::Int(y));
                    println!("     [tp] 主角放到 ({},{})", x, y);
                    self.keys.pop_front();
                } else if f >= 1000 {
                    if self.dialogues >= (f - 1000) as usize {
                        self.keys.pop_front();
                    } else {
                        return;
                    }
                } else {
                    break;
                }
            }
            if let Some(k) = self.keys.pop_front() {
                let vx = encoding_rs::SHIFT_JIS.encode("主人公位置x").0.into_owned();
                let vy = encoding_rs::SHIFT_JIS.encode("主人公位置y").0.into_owned();
                let pos = {
                    let ctx = self.rt.eval_context();
                    (ctx.get(&vx).cloned(), ctx.get(&vy).cloned())
                };
                {
                    let mname = match ctx_map_name(&self.rt) {
                        Some(m) => m,
                        None => String::new(),
                    };
                    static LASTMAP: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
                    let mut lm = LASTMAP.lock().unwrap();
                    if *lm != mname {
                        println!(
                            "     [map] {} 落点={:?} 剩键={}",
                            mname,
                            pos,
                            self.keys.len()
                        );
                        *lm = mname;
                    }
                }
                println!(
                    "     [key] push {} (剩 {}) logic(x,y)={:?}",
                    k,
                    self.keys.len(),
                    pos
                );
                self.write_pushes(Some(k as usize));
                self.pushed = true;
            }
        }
    }

    /// 洞窟1_3 且 ボス01生存フラグ == 0。
    fn stage_ready_boss01(&self) -> bool {
        let enc = |t: &str| encoding_rs::SHIFT_JIS.encode(t).0.into_owned();
        let ctx = self.rt.eval_context();
        let in_cave = matches!(ctx.get(&enc("現在のMAP位置")), Some(EvalValue::String(b)) if *b == enc("洞窟1_3"));
        let dead = matches!(
            ctx.get(&enc("ボス01生存フラグ")),
            Some(EvalValue::Int(0)) | Some(EvalValue::Bool(false))
        );
        in_cave && dead
    }

    /// みらい発見后：现在发生中的事件 == "I03_6" 且 现在的MAP位置 == "海辺の街"。
    fn stage_ready_i03_6(&self) -> bool {
        let enc = |t: &str| encoding_rs::SHIFT_JIS.encode(t).0.into_owned();
        let ctx = self.rt.eval_context();
        let is_str = |name: &str, want: &str| matches!(ctx.get(&enc(name)), Some(EvalValue::String(b)) if *b == enc(want));
        let ok = is_str("現在のMAP位置", "海辺の街") && is_str("現在発生中のイベント", "I03_6");
        if !ok {
            let show = |name: &str| match ctx.get(&enc(name)) {
                Some(EvalValue::String(b)) => encoding_rs::SHIFT_JIS.decode(b).0.into_owned(),
                Some(other) => format!("{:?}", other),
                None => "(无)".to_string(),
            };
            let line = format!(
                "map={} event={} hero=({},{}) 発生中={} 直後={}",
                show("現在のMAP位置"),
                show("現在発生中のイベント"),
                show("主人公位置x"),
                show("主人公位置y"),
                show("イベント発生中！フラグ"),
                show("模擬戦闘終了直後フラグ"),
            );
            static LAST6: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
            let mut last = LAST6.lock().unwrap();
            if *last != line {
                println!("     [gate6] {}", line);
                *last = line;
            }
        }
        ok
    }

    /// 战后回到学園：现在的MAP位置=="学園" && 现在发生中的事件=="I03_4" && 模擬戦闘終了直後フラグ==0。
    fn stage_ready_i03_4(&self) -> bool {
        let enc = |t: &str| encoding_rs::SHIFT_JIS.encode(t).0.into_owned();
        let ctx = self.rt.eval_context();
        let is_str = |name: &str, want: &str| matches!(ctx.get(&enc(name)), Some(EvalValue::String(b)) if *b == enc(want));
        let flag0 = matches!(
            ctx.get(&enc("模擬戦闘終了直後フラグ")),
            Some(EvalValue::Int(0)) | Some(EvalValue::Bool(false))
        );
        let ok =
            is_str("現在のMAP位置", "学園") && is_str("現在発生中のイベント", "I03_4") && flag0;
        if !ok {
            // 调试：状态变化时打印一行，看门控卡在哪一项。
            let show = |name: &str| match ctx.get(&enc(name)) {
                Some(EvalValue::String(b)) => encoding_rs::SHIFT_JIS.decode(b).0.into_owned(),
                Some(other) => format!("{:?}", other),
                None => "(无)".to_string(),
            };
            let line = format!(
                "map={} event={} flag={} hero=({},{}) 直後={} 発生中={}",
                show("現在のMAP位置"),
                show("現在発生中のイベント"),
                show("模擬戦闘終了直後フラグ"),
                show("主人公位置x"),
                show("主人公位置y"),
                show("模擬戦闘終了直後フラグ"),
                show("イベント発生中！フラグ"),
            );
            static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
            let mut last = LAST.lock().unwrap();
            if *last != line {
                println!("     [gate] {}", line);
                *last = line;
            }
        }
        ok
    }

    /// 找主角四邻（距离 50）内的存活怪，返回朝它的方向键（走路撞击=攻击）。
    fn final_state(&self) {
        let enc = |t: &str| encoding_rs::SHIFT_JIS.encode(t).0.into_owned();
        let ctx = self.rt.eval_context();
        let sh = |n: &str| match ctx.get(&enc(n)) {
            Some(EvalValue::String(b)) => encoding_rs::SHIFT_JIS.decode(b).0.into_owned(),
            Some(o) => format!("{:?}", o),
            None => "(无)".to_string(),
        };
        println!("[FINAL] map={} event={} hero=({},{}) HP={}/{} Lv={} 死亡={} keys_left={} pushed={} dialogues={}",
            sh("現在のMAP位置"), sh("現在発生中のイベント"), sh("主人公位置x"), sh("主人公位置y"),
            sh("主人公HP"), sh("主人公HPMAX"), sh("レベル"), sh("主人公死亡フラグ"),
            self.keys.len(), self.pushed, self.dialogues);
        for t in ["A", "B", "C"] {
            println!(
                "[FINAL] monster{} 生存={} pos=({},{}) HP={} 名前={}",
                t,
                sh(&format!("モンスター{}生存フラグ", t)),
                sh(&format!("モンスター{}位置x", t)),
                sh(&format!("モンスター{}位置y", t)),
                sh(&format!("モンスター{}HP（ランク別）", t)),
                sh(&format!("敵{}の名前", t))
            );
        }
        println!(
            "[FINAL] ボス01生存={} 宝箱01取得={} 宝箱位置=({},{}) 通行判定={} イベント発生中={}",
            sh("ボス01生存フラグ"),
            sh("宝箱01取得フラグ"),
            sh("宝箱位置x"),
            sh("宝箱位置y"),
            sh("通行判定フラグ"),
            sh("イベント発生中！フラグ")
        );
    }

    fn adjacent_attack_key(&self) -> Option<u8> {
        let enc = |t: &str| encoding_rs::SHIFT_JIS.encode(t).0.into_owned();
        let ctx = self.rt.eval_context();
        let geti = |t: &str| match ctx.get(&enc(t)) {
            Some(EvalValue::Int(v)) => Some(*v),
            Some(EvalValue::Bool(true)) => Some(1),
            _ => None,
        };
        let (Some(hx), Some(hy)) = (geti("主人公位置x"), geti("主人公位置y")) else {
            return None;
        };
        for t in ["A", "B", "C"] {
            let alive = geti(&format!("モンスター{}生存フラグ", t)).unwrap_or(0) != 0;
            if !alive {
                continue;
            }
            let (Some(mx), Some(my)) = (
                geti(&format!("モンスター{}位置x", t)),
                geti(&format!("モンスター{}位置y", t)),
            ) else {
                continue;
            };
            let (dx, dy) = (mx - hx, my - hy);
            if dx.abs() + dy.abs() != 50 {
                continue;
            }
            let key = if dx == 50 {
                39
            } else if dx == -50 {
                37
            } else if dy == 50 {
                40
            } else {
                38
            };
            let sh = |n: &str| match ctx.get(&enc(n)) {
                Some(EvalValue::String(b)) => encoding_rs::SHIFT_JIS.decode(b).0.into_owned(),
                Some(o) => format!("{:?}", o),
                None => "(无)".to_string(),
            };
            println!("     [adj] attack monster{} at ({},{}) hero=({},{}) key={} | HP={} 敵dmg={} 合計攻撃={} 主人公HP={}/{} Lv={} 防御={}",
                t, mx, my, hx, hy, key,
                sh(&format!("モンスター{}HP（ランク別）", t)),
                sh(&format!("敵{}へのダメージ", t)),
                sh("合計攻撃力"), sh("主人公HP"), sh("主人公HPMAX"), sh("レベル"), sh("合計防御力"));
            return Some(key);
        }
        None
    }

    /// CHASE=1：键队列用完后，每圈主循环朝 モンスターB 方向按一格（走路撞击 = 普通攻击）。
    /// 与 drive_keys 一致：只在 0005_000002A1.lsb PC 15 注入，PC 11 清零。
    fn chase_push(&mut self) {
        let page = self.rt.current_page_index().unwrap_or(usize::MAX);
        if self.name(page) != "0005_000002A1.lsb" {
            return;
        }
        let pc = self.rt.pc().map(|p| p.0).unwrap_or(usize::MAX);
        if pc != 15 {
            return;
        }
        let enc = |t: &str| encoding_rs::SHIFT_JIS.encode(t).0.into_owned();
        // CHASE 只在地下室(I03_3)/洞窟1_3(I03_6 boss) 生效，避免外MAP 追野怪打乱手动 KEYS。
        let map_ok = {
            let m = enc("現在のMAP位置");
            matches!(self.rt.eval_context().get(&m),
                Some(EvalValue::String(b)) if *b == enc("地下室") || *b == enc("洞窟1_3"))
        };
        if !map_ok {
            return;
        }
        // 目标选择：洞窟1_3 追 モンスターA（ドラゴン1 @600,250），其他地图追 B（地下室模拟战）。
        // CHASE_TARGET=A|B 可手动覆盖。
        let map_is_cave = {
            let m = enc("現在のMAP位置");
            matches!(self.rt.eval_context().get(&m), Some(EvalValue::String(b)) if *b == enc("洞窟1_3"))
        };
        let target = match std::env::var("CHASE_TARGET").ok().as_deref() {
            Some("A") => "A",
            Some("B") => "B",
            _ => {
                if map_is_cave {
                    "A"
                } else {
                    "B"
                }
            }
        };
        let obj_name = format!("モンスター{}", target);
        let px_name = format!("モンスター{}位置x", target);
        let py_name = format!("モンスター{}位置y", target);
        let (hx, hy, mx, my, alive) = {
            let ctx = self.rt.eval_context();
            let geti = |t: &str| match ctx.get(&enc(t)) {
                Some(EvalValue::Int(v)) => Some(*v),
                _ => None,
            };
            let alive = ctx.objects().contains(&enc(&obj_name));
            (
                geti("主人公位置x"),
                geti("主人公位置y"),
                geti(&px_name),
                geti(&py_name),
                alive,
            )
        };
        let (Some(hx), Some(hy), Some(mx), Some(my)) = (hx, hy, mx, my) else {
            return;
        };
        if !alive {
            return;
        }
        let (dx, dy) = (mx - hx, my - hy);
        let key = if dx == 0 && dy == 0 {
            return;
        } else if dx != 0 && dx.abs() >= dy.abs() {
            if dx > 0 {
                39
            } else {
                37
            }
        } else if dy > 0 {
            40
        } else {
            38
        };
        println!(
            "     [chase] push {} hero=({},{}) target{}={:?} alive={}",
            key,
            hx,
            hy,
            target,
            (mx, my),
            alive
        );
        self.write_pushes(Some(key as usize));
        self.pushed = true;
    }

    /// 无头宿主点击：0087 的轮询循环（PC 81）在等玩家点击 選択メニュー。
    /// 依次投递 PR_ONSELECT(クリック) 与 PR_ONPLAYEND(決定)，参数 [項名, 項下標]；
    /// 参数形态与投递顺序来自处理页的用法（推断），找不到项或回调属性时只打印原因并放弃。
    fn maybe_dispatch_menu_choice(&mut self) {
        const PR_ONPLAYEND: u8 = 43;
        const PR_ONSELECT: u8 = 72;
        let stage = MENU_EVENTS.with(|c| c.get());
        if stage >= 2 {
            return;
        }
        let page = self.rt.current_page_index().unwrap_or(usize::MAX);
        let pc = self.rt.pc().map(|p| p.0).unwrap_or(usize::MAX);
        if page != self.page_of("0087_■選択実行.lsb") || pc != 81 {
            return;
        }

        let menu = decode_hex("914991f08381836a8385815b");
        let choice = menu_choice();
        let (name, index) = {
            let ctx = self.rt.eval_context();
            let items = match ctx.menu_items(&menu) {
                Ok(v) => v,
                Err(e) => {
                    println!("     [menu-select] items unavailable: {}", e);
                    MENU_EVENTS.with(|c| c.set(2));
                    return;
                }
            };
            match items.iter().position(|n| *n == choice) {
                Some(i) => (items[i].clone(), i),
                None => {
                    println!("     [menu-select] item not found: {}", sj(&choice));
                    MENU_EVENTS.with(|c| c.set(2));
                    return;
                }
            }
        };
        let prop = if stage == 0 {
            PR_ONSELECT
        } else {
            PR_ONPLAYEND
        };
        let target = match self.rt.eval_context().get_object_property(&menu, prop) {
            Some(EvalValue::String(s)) if !s.is_empty() => s.clone(),
            _ => {
                println!("     [menu-select] no callback property {}", prop);
                MENU_EVENTS.with(|c| c.set(2));
                return;
            }
        };
        self.rt
            .eval_context_mut()
            .set(b"@Sender".to_vec(), EvalValue::String(menu.clone()));
        let params = vec![
            EvalValue::String(name.clone()),
            EvalValue::Int(index as i64),
        ];
        match self.rt.invoke_event_target_with_params(&target, params) {
            Ok(()) => println!(
                "     [menu-select] stage {} {} index={} -> {}",
                stage,
                sj(&name),
                index,
                sj(&target)
            ),
            Err(e) => {
                println!("     [menu-select] invoke failed: {}", e);
                MENU_EVENTS.with(|c| c.set(2));
                return;
            }
        }
        MENU_EVENTS.with(|c| c.set(stage + 1));
    }

    fn page_of(&self, file: &str) -> usize {
        self.names
            .iter()
            .position(|n| n == file)
            .unwrap_or(usize::MAX)
    }

    fn name(&self, i: usize) -> String {
        self.names
            .get(i)
            .cloned()
            .unwrap_or_else(|| format!("page{}", i))
    }

    /// 返回 (执行前页, 执行前pc, 命令名, 结果)
    fn step(&mut self) -> (String, usize, String, Outcome) {
        self.submit_input_if_ready();
        self.drive_keys();
        self.maybe_dispatch_menu_choice();
        let page = self.rt.current_page_index().unwrap_or(usize::MAX);
        let pc = self.rt.pc().map(|p| p.0).unwrap_or(usize::MAX);
        // Waiting is shared by LSB Wait and Flip. Preserve the actual source opcode
        // instead of labeling every pending operation as "Wait".
        let source_command = self
            .rt
            .project()
            .pages()
            .get(page)
            .and_then(|p| p.program.instruction(lm_wasm_probe::vm_ir::VmPc(pc)))
            .map(|instruction| format!("{:?}", instruction.header.command_type))
            .unwrap_or_else(|| "UnknownPending".to_string());
        let before = self.rt.eval_context().objects().clone();
        if page == self.page_of("0001_0000003A.lsb") && pc == 44 {
            self.rt
                .eval_context_mut()
                .set(menu_var(), EvalValue::String(menu_choice()));
            println!("     [inject] 選択値 = {}", sj(&menu_choice()));
        }
        let out = self.rt.step();
        {
            let after = self.rt.eval_context().objects();
            let hx = |o: &Vec<u8>| o.iter().map(|b| format!("{:02x}", b)).collect::<String>();
            for o in after.difference(&before) {
                println!("     +OBJ {}", hx(o));
            }
            for o in before.difference(after) {
                println!("     -OBJ {}", hx(o));
            }
        }
        let pname = self.name(page);
        let (cmd, o) = match out {
            ProjectStepOutcome::Executed { command_type, .. } => {
                let n = format!("{:?}", command_type);
                if IMPL.contains(&n.as_str()) {
                    (n, Outcome::Done)
                } else {
                    (n.clone(), Outcome::Stub(n))
                }
            }
            ProjectStepOutcome::JumpedLocal { to, .. } => {
                ("Jump".into(), Outcome::Goto(pname.clone(), to.0))
            }
            ProjectStepOutcome::JumpedPage {
                to_page, target, ..
            } => ("Jump".into(), Outcome::Goto(self.name(to_page), target.0)),
            ProjectStepOutcome::CallEntered {
                to_page, target, ..
            } => ("Call".into(), Outcome::Goto(self.name(to_page), target.0)),
            ProjectStepOutcome::Returned {
                to_page, target, ..
            } => ("Exit".into(), Outcome::Goto(self.name(to_page), target.0)),
            ProjectStepOutcome::HaltedByExit { .. } => ("Exit".into(), Outcome::Exit),
            ProjectStepOutcome::Waiting {
                deadline_ms,
                stop_event,
                ..
            } => {
                // u64::MAX means "no finite deadline" for an infinite Calc wait.
                // Advancing to that sentinel saturates now_ms and permanently freezes
                // later finite Flip/Motion deadlines. A previously saturated clock is
                // also terminal for this headless driver.
                let now_ms = self.rt.now_ms();
                if deadline_ms == u64::MAX || now_ms == u64::MAX {
                    let suffix = if now_ms == u64::MAX {
                        "clock_saturated"
                    } else {
                        "no_finite_deadline"
                    };
                    (
                        format!(
                            "{}[{} now_ms={} deadline_ms={}]",
                            source_command, suffix, now_ms, deadline_ms
                        ),
                        Outcome::Waiting {
                            deadline_ms,
                            stop_event,
                        },
                    )
                } else {
                    let dt = deadline_ms.saturating_sub(now_ms);
                    self.rt.advance_time(dt);
                    (source_command, Outcome::Done)
                }
            }
            ProjectStepOutcome::SaveScreenRequested { request } => (
                "SaveScreen".into(),
                Outcome::Blocked(format!(
                    "SaveScreen requires host completion: {}",
                    String::from_utf8_lossy(&request.path)
                )),
            ),
            ProjectStepOutcome::FileDialogRequested { request } => (
                (match request.function {
                    0x94 => "SelectOpenFile",
                    0x95 => "SelectSaveFile",
                    0x96 => "SelectDirectory",
                    _ => "FileDialog",
                })
                .into(),
                Outcome::Blocked(format!(
                    "file dialog requires host completion: {}",
                    String::from_utf8_lossy(&request.filter)
                )),
            ),
            ProjectStepOutcome::Blocked { reason } => ("-".into(), Outcome::Blocked(reason)),
            ProjectStepOutcome::Halted => ("-".into(), Outcome::Exit),
        };
        for (f, args) in lm_wasm_probe::vm_eval::drain_host_calls() {
            let nm = lm_wasm_probe::func_table::func_name(f).unwrap_or("?");
            let a: Vec<String> = args
                .iter()
                .map(|x| format!("{:?}", x).chars().take(60).collect())
                .collect();
            let mut m = HOSTSEEN.lock().unwrap();
            let e = m.entry(f).or_insert_with(|| {
                println!("     ?HOSTFUNC first 0x{:02X} {} args={:?}", f, nm, a);
                (0, nm.to_string())
            });
            e.0 += 1;
        }
        for (kind, index, len) in lm_wasm_probe::vm_eval::drain_stub_array_oob() {
            let mut m = OOBSEEN.lock().unwrap();
            let e = m
                .entry((pname.clone(), kind.to_string()))
                .or_insert((0, index, len));
            e.0 += 1;
        }
        for (obj, prop, reg) in lm_wasm_probe::vm_eval::drain_missing_props() {
            println!(
                "     ?MISSPROP {}[0x{:02X}] registered={} (probe)",
                sj(&obj),
                prop,
                reg
            );
        }
        for (obj, prop) in lm_wasm_probe::vm_eval::drain_missing_set_targets() {
            println!(
                "     ?SETPROP-NOOP {}[0x{:02X}] (target never created)",
                sj(&obj),
                prop
            );
        }
        for rec in lm_wasm_probe::vm_project::drain_text_log() {
            let evs: Vec<String> = rec
                .events
                .iter()
                .map(|e| sj(e).replace("\r\n", "/").replace('\u{1}', "^"))
                .collect();
            println!(
                "     [TEXT {}@{} target={} chars={} ret={} var={}] events={:?}",
                pname,
                rec.pc,
                sj(&rec.target),
                rec.chars.len(),
                rec.returns,
                rec.vars,
                evs
            );
            if !rec.chars.is_empty() {
                println!("        {}", decode_chars(&rec.chars));
                self.dialogues += 1;
            }
            // 无头策略（假设）：MESEND 到达即视为消息结束。真实引擎可能要等点击。
            if rec.events.iter().any(|e| e.ends_with(b"MESEND")) {
                let name = msg_end_name();
                let v = match self.rt.eval_context().get(name.as_slice()) {
                    Some(EvalValue::Bool(_)) => EvalValue::Bool(true),
                    _ => EvalValue::Int(1),
                };
                self.rt.eval_context_mut().set(name, v);
                println!("     [policy] MESEND -> __メッセージ終了=1 (headless, immediate)");
            }
        }
        (pname, pc, cmd, o)
    }
}

/// KEYS="39*4,40*6,39" -> 按键码队列（键码*次数，缺省次数 1）。
fn parse_keys() -> std::collections::VecDeque<u16> {
    let mut q = std::collections::VecDeque::new();
    if let Ok(s) = std::env::var("KEYS") {
        for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            // "@N" = 等到已出现 N 条台词后再继续注入（避开地图切换动画期间的按键）。
            if let Some(n) = part.strip_prefix('@') {
                if let Ok(n) = n.trim().parse::<u16>() {
                    q.push_back(1000 + n);
                }
                continue;
            }
            // "#I03_4" = 等到 学園 + 现在发生中的事件 I03_4 + 模擬戦闘終了直後フラグ==0（战后回到学園）再继续；
            // 等待期间若设了 CHASE=1，会照常追怪打完模拟战。
            if part == "#I03_4" {
                q.push_back(3000);
                continue;
            }
            // "#I03_6" = 等到 海辺の街 的みらい発見场面演完（现在发生中的事件 == I03_6 且在 海辺の街）。
            if part == "#I03_6" {
                q.push_back(3001);
                continue;
            }
            // "#BOSS" = 等到 洞窟1_3 的 ボス01 死亡，然后把主角放到 (0,150)，之后由后续按键走西出口。
            if part == "#BOSS" {
                q.push_back(3002);
                continue;
            }
            // "#TPx_y" = 把主角逻辑位置设为 (x,y)（均为 50 的倍数），例如 #TP0_150。
            if let Some(rest) = part.strip_prefix("#TP") {
                if let Some((xs, ys)) = rest.split_once('_') {
                    if let (Ok(x), Ok(y)) = (xs.trim().parse::<u16>(), ys.trim().parse::<u16>()) {
                        q.push_back(4000 + (x / 50) * 20 + (y / 50));
                    }
                }
                continue;
            }
            let (k, n) = match part.split_once('*') {
                Some((k, n)) => (k, n.trim().parse::<usize>().unwrap_or(1)),
                None => (part, 1),
            };
            if let Ok(k) = k.trim().parse::<u16>() {
                for _ in 0..n {
                    q.push_back(k);
                }
            }
        }
    }
    q
}

/// 注入 testdata/txt 下的真实 TSV（路径用 '\' 分隔的 CP932），与 tests/wasm_api_db.rs 一致。
fn inject_txt(root: &std::path::Path) {
    fn walk(dir: &std::path::Path, base: &std::path::Path) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_dir() {
                walk(&p, base);
            } else if p.file_name().map_or(false, |f| f != "index.json") {
                let rel = p
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('/', "\\");
                if let Ok(data) = fs::read(&p) {
                    lm_wasm_probe::memory_db::add_file(
                        &encoding_rs::SHIFT_JIS.encode(&rel).0,
                        &data,
                    );
                }
            }
        }
    }
    let dir = root.join("testdata/txt");
    walk(&dir, &dir);
}

fn sj(b: &[u8]) -> String {
    encoding_rs::SHIFT_JIS.decode(b).0.into_owned()
}

/// 无头选择注入：到达 0001 PC 44（读取 選択値 的第一个条件 Jump）前写入。
/// 环境变量 MENU_CHOICE 指定，默认「はじめから」。
fn menu_var() -> Vec<u8> {
    decode_hex("914991f0926c")
}

fn menu_choice() -> Vec<u8> {
    match std::env::var("MENU_CHOICE").ok().as_deref() {
        Some("continue") => "続きから".as_bytes().to_vec(),
        _ => decode_hex("82cd82b682df82a982e7"),
    }
}

fn msg_end_name() -> Vec<u8> {
    decode_hex("5f5f83818362835a815b83578f4997b9")
}

fn decode_chars(chars: &[u16]) -> String {
    lm_wasm_probe::wasm_api::decode_chars(chars)
}

struct Report {
    steps: usize,
    end: String,
    first_stub: Option<(usize, String, usize, String)>,
    hist: BTreeMap<String, usize>,
    dialogue_at: Option<usize>,
    max_depth: usize,
    final_depth: usize,
}

fn run_once(max: usize, host: &BTreeMap<Vec<u8>, EvalValue>) -> Report {
    HOSTSEEN.lock().unwrap().clear();
    OOBSEEN.lock().unwrap().clear();
    let mut rt = Rt::load(ENTRY_FILE, host);
    let mut last_page = String::new();
    let mut ti = 0usize;
    let mut anchor_hits: BTreeMap<(String, usize), Vec<usize>> = BTreeMap::new();
    let mut visits: BTreeMap<(String, usize), usize> = BTreeMap::new();
    let spin_max: usize = std::env::var("SPIN_MAX")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or(2000);
    let mut recent: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let want: usize = std::env::var("TEXTINS_N")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);

    // 地图状态探针：只读取 EvalContext，不改变 VM 执行语义。
    let map_names: Vec<(&str, Vec<u8>)> = [
        "現在のMAP位置",
        "マップ移動元",
        "主人公位置x",
        "主人公位置y",
        "マップ移動フラグ",
    ]
    .iter()
    .map(|name| (*name, encoding_rs::SHIFT_JIS.encode(name).0.into_owned()))
    .collect();

    let mut last_map_state: Option<String> = None;

    let mut r = Report {
        steps: 0,
        end: "max_steps".into(),
        first_stub: None,
        hist: BTreeMap::new(),
        dialogue_at: None,
        max_depth: 0,
        final_depth: 0,
    };
    for i in 0..max {
        let (page, pc, cmd, out) = rt.step();
        r.steps = i + 1;
        r.final_depth = rt.rt.call_stack().len();
        r.max_depth = r.max_depth.max(r.final_depth);

        // 每一步执行后读取；仅在五个变量中至少一个发生变化时输出。
        let map_state = {
            let ctx = rt.rt.eval_context();
            map_names
                .iter()
                .map(|(label, key)| match ctx.get(key) {
                    Some(EvalValue::String(value)) => {
                        format!("{}={}", label, sj(value))
                    }
                    Some(value) => format!("{}={:?}", label, value),
                    None => format!("{}=<unset>", label),
                })
                .collect::<Vec<_>>()
                .join(" | ")
        };

        if last_map_state.as_deref() != Some(map_state.as_str()) {
            println!("[MAPSTATE] step={} after {}@{} {}", i, page, pc, map_state);
            last_map_state = Some(map_state);
        }
        if recent.len() >= 24 {
            recent.pop_front();
        }
        recent.push_back(format!("{}@{} {}", page, pc, cmd));
        if cmd == "MovieStop" || cmd == "Flip" {
            let h = anchor_hits.entry((page.clone(), pc)).or_default();
            h.push(i);
            if h.len() >= 4 && h[h.len() - 1] - h[h.len() - 2] == h[h.len() - 2] - h[h.len() - 3] {
                r.end = format!(
                    "loop:{}@{} period={}",
                    page,
                    pc,
                    h[h.len() - 1] - h[h.len() - 2]
                );
                println!(
                    "LOOP DETECTED at {}@{} every {} steps",
                    page,
                    pc,
                    h[h.len() - 1] - h[h.len() - 2]
                );
                break;
            }
        }
        if rt.dialogues >= want {
            r.dialogue_at = Some(i);
            r.end = "dialogue".into();
            break;
        }
        {
            let v = visits.entry((page.clone(), pc)).or_insert(0);
            *v += 1;
            if *v > spin_max {
                r.end = format!("spin:{}@{}", page, pc);
                println!("SPIN at {}@{} (>2000 visits)", page, pc);
                break;
            }
        }
        if page != last_page {
            println!("--- PAGE {} (step #{:03})", page, i);
            last_page = page.clone();
        }
        if std::env::var("TRACE_ALL").is_ok() || !matches!(out, Outcome::Done) {
            println!("#{:03} {}@{:<3} {:<12} -> {:?}", i, page, pc, cmd, out);
        }
        match &out {
            Outcome::Stub(n) => {
                *r.hist.entry(n.clone()).or_default() += 1;
                if r.first_stub.is_none() {
                    r.first_stub = Some((i, page.clone(), pc, n.clone()));
                }
                if DIALOGUE.contains(&n.as_str()) {
                    ti += 1;
                    println!("     [TextIns #{} at {}@{}]", ti, page, pc);
                    if ti >= want {
                        r.dialogue_at = Some(i);
                        r.end = "dialogue".into();
                        break;
                    }
                }
                if CONTROL.contains(&n.as_str()) {
                    r.end = format!("blocked_on_stub:{}", n);
                    break;
                }
            }
            Outcome::Exit => {
                r.end = "exit".into();
                break;
            }
            Outcome::Waiting {
                deadline_ms,
                stop_event,
            } => {
                r.end = format!(
                    "waiting: {}@{} deadline={}ms stop_event={}",
                    page, pc, deadline_ms, stop_event
                );
                break;
            }
            Outcome::Blocked(why) => {
                r.end = format!("runtime_blocked: {}", why);
                break;
            }
            _ => {}
        }
    }
    if r.end == "max_steps" {
        let mut top: Vec<_> = visits.iter().collect();
        top.sort_by(|a, b| b.1.cmp(a.1));
        println!("[MAXSTEPS] 访问最多的 PC:");
        for (k, n) in top.iter().take(8) {
            println!("   {}@{} x{}", k.0, k.1, n);
        }
        println!("[MAXSTEPS] 最后 {} 步:", recent.len());
        for s in &recent {
            println!("   {}", s);
        }
    }
    rt.final_state();
    r
}

/// 语料里扫出的宿主变量候选（CP932 原始字节），用有损文本匹配错误信息。
fn host_candidates() -> Vec<Vec<u8>> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/host_vars.hex");
    fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| decode_hex(l.trim()))
        .collect()
}

/// 宿主变量默认值。遇到类型不符时在这里按名字覆盖。
fn host_default(name: &[u8]) -> EvalValue {
    let n = String::from_utf8_lossy(name);
    // ステータスMIDIポート：脚本里与空字符串比较，必须是字符串。
    if name == decode_hex("83588365815b835e83584d494449837c815b8367").as_slice() {
        return EvalValue::String(Vec::new());
    }
    // PR_FONTNAME 需要字符串。
    if n.contains("FontName") {
        return EvalValue::String(Vec::new());
    }
    match &*n {
        // 占位值：真实分辨率待确认（L4 阶段从项目设置读取）。
        "@ScrWidth" => EvalValue::Int(800),
        "@ScrHeight" => EvalValue::Int(600),
        _ => EvalValue::Int(0),
    }
}

/// 宿主变量自动发现：遇到 unknown variable 就按字节预置默认值重跑。
fn run(max: usize) -> Report {
    let max: usize = std::env::var("MAX_STEPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(max);
    let cands = host_candidates();
    let mut host: BTreeMap<Vec<u8>, EvalValue> = BTreeMap::new();
    for _ in 0..80 {
        let r = run_once(max, &host);
        if let Some(rest) = r.end.split("unknown variable: ").nth(1) {
            let shown = rest.trim();
            let hit = cands.iter().find(|c| String::from_utf8_lossy(c) == shown);
            let name = match hit {
                Some(c) => c.clone(),
                None => {
                    println!("[host var] 非 Status 候选，按字节近似定义: {}", shown);
                    shown.as_bytes().to_vec()
                }
            };
            if !host.contains_key(&name) {
                println!("[host var] define {}", String::from_utf8_lossy(&name));
                let v = host_default(&name);
                host.insert(name, v);
                continue;
            }
        }
        let names: Vec<String> = host
            .keys()
            .map(|k| String::from_utf8_lossy(k).into_owned())
            .collect();
        println!("HOST VARS NEEDED ({}): {:?}", names.len(), names);
        return r;
    }
    run_once(max, &host)
}

fn print_report(r: &Report) {
    println!("\n===== E2E SUMMARY =====");
    println!("steps={} end={}", r.steps, r.end);
    println!("FIRST STUB: {:?}", r.first_stub);
    println!("stub histogram: {:?}", r.hist);
    println!(
        "max call depth (@StackCount): {} final: {}",
        r.max_depth, r.final_depth
    );
    {
        let m = OOBSEEN.lock().unwrap();
        let total: usize = m.values().map(|v| v.0).sum();
        println!("array OOB reads silently 0 under stub: {total}");
        let mut v: Vec<_> = m.iter().collect();
        v.sort_by(|a, b| (b.1).0.cmp(&(a.1).0));
        for ((page, kind), (n, idx, len)) in v.into_iter().take(8) {
            println!("  OOB {page} {kind} x{n} first(index={idx},len={len})");
        }
    }
    println!("dialogue_at: {:?}", r.dialogue_at);
    let tr = lm_wasm_probe::memory_db::drain_trace();
    let loads: Vec<String> = tr
        .load_tsv_calls
        .iter()
        .map(|(n, p, ok)| format!("{}:{}{}", sj(n), sj(p), if *ok { "" } else { "(失败)" }))
        .collect();
    println!(
        "[DB] TSV 载入 {} 次，最近 8 次: {:?}",
        loads.len(),
        loads.iter().rev().take(8).collect::<Vec<_>>()
    );
    println!(
        "[DB] 缺失文件: {:?}",
        lm_wasm_probe::memory_db::drain_missing_files()
            .iter()
            .map(|p| sj(p))
            .collect::<Vec<_>>()
    );
    let m = HOSTSEEN.lock().unwrap();
    let mut v: Vec<_> = m.iter().collect();
    v.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
    println!(
        "host FUNC calls (按次数): {}",
        v.iter()
            .map(|(k, (n, nm))| format!("0x{:02X}{}x{}", k, nm, n))
            .collect::<Vec<_>>()
            .join(" ")
    );
}

#[test]
fn start_trace_never_panics_and_ratchets() {
    let _dump =
        lm_wasm_probe::vm_eval::FuncCountDump::new("e2e_start_trace_never_panics_and_ratchets");
    let r = run(MAX_STEPS);
    print_report(&r);
    assert!(
        r.steps >= MIN_STEPS_REACHED,
        "回退：只推进了 {} 步（棘轮 {}）",
        r.steps,
        MIN_STEPS_REACHED
    );
    if let Some((i, ..)) = &r.first_stub {
        assert!(
            *i >= FIRST_STUB_AT_LEAST,
            "回退：第一个 Stub 提前到 step#{}",
            i
        );
    }
}

/// 验收：在注入菜单选择和探针假设下，命令层能从 0034 走到第一句剧情台词。
/// 台词文本取自 pylivemaker 的静态解码，作为对照。
#[test]
fn start_reaches_first_dialogue() {
    let _dump = lm_wasm_probe::vm_eval::FuncCountDump::new("e2e_start_reaches_first_dialogue");
    // 默认验收到第一句；设置 TEXTINS_N=N 可继续推进到第 N 条 TextIns。
    // 不在测试内覆盖环境变量，以便沿真实剧情路径逐句追踪。
    let want: usize = std::env::var("TEXTINS_N")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    let r = run(MAX_STEPS);
    print_report(&r);
    assert_eq!(
        r.end, "dialogue",
        "未到目标第 {} 条 TextIns：{}",
        want, r.end
    );
}
