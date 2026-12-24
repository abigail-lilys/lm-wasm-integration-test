//! L5：WASM 边界。支持探针模式（run_to_first_dialogue）与交互式会话（start_session/step_session/advance/choose/submit_input/click_button）。

use crate::lsb::LsbScript;
use crate::prop_table::prop_name;
use crate::vm_eval::FileDialogRequest;
use crate::vm_eval::{
    drain_host_calls, drain_missing_props, drain_missing_set_targets, float80_to_f64,
    set_host_stub, EvalValue, SaveScreenRequest,
};
use crate::vm_project::{
    drain_scene_log, drain_text_log, set_scene_log, ProjectStepOutcome, RuntimeTraceFrame,
    SceneEvent, VmProject, VmProjectRuntime,
};
use serde::Serialize;
use serde_json::Value as JsonValue;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use wasm_bindgen::prelude::*;

fn sj(b: &[u8]) -> String {
    encoding_rs::SHIFT_JIS.decode(b).0.into_owned()
}

fn enc(s: &str) -> Vec<u8> {
    encoding_rs::SHIFT_JIS.encode(s).0.into_owned()
}

fn bytes_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

fn eval_value_json(value: &EvalValue) -> JsonValue {
    match value {
        EvalValue::Null => serde_json::json!({"type": "null"}),
        EvalValue::Bool(v) => serde_json::json!({"type": "bool", "value": v}),
        EvalValue::Int(v) => serde_json::json!({"type": "int", "value": v}),
        EvalValue::Float(v) => serde_json::json!({"type": "float", "value": v}),
        EvalValue::String(v) => serde_json::json!({
            "type": "string",
            "value": sj(v),
            "cp932_hex": bytes_hex(v),
        }),
        EvalValue::Array(items) => serde_json::json!({
            "type": "array",
            "value": items.iter().map(eval_value_json).collect::<Vec<_>>(),
        }),
        EvalValue::Float80(v) => serde_json::json!({
            "type": "float80",
            "hex": bytes_hex(v),
        }),
    }
}

#[derive(Serialize)]
struct SaveScreenInfo {
    path: String,
    path_cp932_hex: String,
    cx: Option<JsonValue>,
    cy: Option<JsonValue>,
}

impl From<&SaveScreenRequest> for SaveScreenInfo {
    fn from(request: &SaveScreenRequest) -> Self {
        Self {
            path: sj(&request.path),
            path_cp932_hex: bytes_hex(&request.path),
            cx: request.cx.as_ref().map(eval_value_json),
            cy: request.cy.as_ref().map(eval_value_json),
        }
    }
}

#[derive(Serialize)]
struct FileDialogInfo {
    function: u8,
    kind: String,
    filter: String,
    filter_cp932_hex: String,
}

impl From<&FileDialogRequest> for FileDialogInfo {
    fn from(request: &FileDialogRequest) -> Self {
        Self {
            function: request.function,
            kind: match request.function {
                0x94 => "open",
                0x95 => "save",
                0x96 => "directory",
                _ => "unknown",
            }
            .to_string(),
            filter: sj(&request.filter),
            filter_cp932_hex: bytes_hex(&request.filter),
        }
    }
}

/// TWdChar.ch（u16）→ 文字。实测：CP932 首字节在高位、次字节在低位。
pub fn decode_chars(chars: &[u16]) -> String {
    let mut bytes = Vec::new();
    for &c in chars {
        let (hi, lo) = ((c >> 8) as u8, (c & 0xff) as u8);
        if hi != 0 {
            bytes.push(hi);
        }
        bytes.push(lo);
    }
    sj(&bytes)
}

fn build_segs(rt: &VmProjectRuntime, nodes: &[crate::vm_project::TextNode]) -> Vec<JsonValue> {
    use crate::vm_project::TextNode;
    fn flush(run: &mut Vec<u16>, out: &mut Vec<JsonValue>) {
        if !run.is_empty() {
            out.push(JsonValue::Array(vec![
                JsonValue::String("c".into()),
                JsonValue::String(decode_chars(run)),
            ]));
            run.clear();
        }
    }
    let mut out = Vec::new();
    let mut run: Vec<u16> = Vec::new();
    for n in nodes {
        match n {
            TextNode::Char(c) => run.push(*c),
            TextNode::Event(e) => {
                flush(&mut run, &mut out);
                out.push(JsonValue::Array(vec![
                    JsonValue::String("e".into()),
                    JsonValue::String(sj(e)),
                ]));
            }
            TextNode::Return => {
                flush(&mut run, &mut out);
                out.push(JsonValue::Array(vec![JsonValue::String("r".into())]));
            }
            TextNode::Var(name) => {
                flush(&mut run, &mut out);
                let val = match rt.eval_context().get(name) {
                    Some(EvalValue::String(b)) => sj(b),
                    Some(EvalValue::Int(i)) => i.to_string(),
                    _ => String::new(),
                };
                out.push(JsonValue::Array(vec![
                    JsonValue::String("v".into()),
                    JsonValue::String(val),
                ]));
            }
        }
    }
    flush(&mut run, &mut out);
    out
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| s.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()))
        .collect()
}

/// 宿主变量默认值（探针）。
fn host_default(name: &[u8]) -> EvalValue {
    if name == enc("ステータスMIDIポート").as_slice() {
        return EvalValue::String(Vec::new());
    }
    if name.windows(8).any(|w| w == b"FontName".as_slice()) {
        return EvalValue::String(Vec::new());
    }
    // 推断：只被当数组使用的存档状态变量，新游戏时为空数组（见 CGモード / シーン回想 的 IndexOfStr/SetArray/CopyArray 用法）。
    for array_only in ["ステータスCGモードクリア", "ステータスシーン回想クリア"]
    {
        if name == enc(array_only).as_slice() {
            return EvalValue::Array(Vec::new());
        }
    }
    if name == b"@ScrWidth".as_slice() {
        return EvalValue::Int(800);
    }
    if name == b"@ScrHeight".as_slice() {
        return EvalValue::Int(600);
    }
    if name == b"@KeyPush" || name == b"@KeyDown" {
        return EvalValue::Array(vec![EvalValue::Int(0); 256]);
    }
    EvalValue::Int(0)
}

fn selection_empty(rt: &VmProjectRuntime) -> bool {
    match rt.eval_context().get(&enc("選択値")) {
        Some(EvalValue::String(b)) => b.is_empty(),
        None | Some(EvalValue::Null) => true,
        _ => false,
    }
}

fn menu_present(rt: &VmProjectRuntime) -> bool {
    rt.eval_context()
        .menu_items(&enc("選択メニュー"))
        .map(|v| !v.is_empty())
        .unwrap_or(false)
}

fn page_label(rt: &VmProjectRuntime, idx: usize) -> String {
    rt.project()
        .page(idx)
        .map(|p| sj(&p.basename))
        .unwrap_or_default()
}

fn append_trace_input(session: &mut Session, action: &str, data: JsonValue) {
    if !session.trace_enabled {
        return;
    }
    // VM step rows are buffered by the runtime; flush them before appending the
    // accepted host input so JSONL order is the actual execution/input order.
    flush_trace_frames(session);
    let row = serde_json::json!({
        "kind": "input",
        "frame": session.rt.trace_frame(),
        "time_ms": session.rt.now_ms(),
        "action": action,
        "data": data,
    });
    if let Ok(line) = serde_json::to_string(&row) {
        session.trace_lines.push(line);
    }
}

fn trace_frame_json(rt: &VmProjectRuntime, frame: RuntimeTraceFrame) -> JsonValue {
    let event_queue: Vec<JsonValue> = frame
        .event_queue
        .iter()
        .map(|(name, auto_scrap)| {
            serde_json::json!({
                "kind": "timer",
                "sender": sj(name),
                "auto_scrap": auto_scrap,
            })
        })
        .collect();
    serde_json::json!({
        "kind": "step",
        "frame": frame.frame,
        "time_ms": frame.time_ms,
        "page": page_label(rt, frame.page),
        "pc": frame.pc,
        "next_page": frame.next_page.map(|page| page_label(rt, page)),
        "next_pc": frame.next_pc,
        "total_executed": frame.total_executed,
        "call_stack_depth": frame.call_stack_depth,
        "screens": {
            "primary": frame.primary_screen,
            "back": frame.back_screen,
        },
        "pending": {
            "type": frame.pending_type,
            "deadline_ms": frame.pending_deadline_ms,
            "stop_event": frame.pending_stop_event,
            "recheck_calc": frame.pending_recheck,
            "suspended_deadline_ms": frame.suspended_wait_deadline_ms,
            "suspended_stop_event": frame.suspended_wait_stop_event,
            "suspended_recheck_calc": frame.suspended_wait_recheck,
            "flip_from_screen": frame.flip_from_screen,
            "flip_wipe": frame.flip_wipe,
            "flip_elapsed_ms": frame.flip_elapsed_ms,
            "flip_duration_ms": frame.flip_duration_ms,
            "flip_reverse": frame.flip_reverse,
            "suspended_flip_from_screen": frame.suspended_flip_from_screen,
            "suspended_flip_elapsed_ms": frame.suspended_flip_elapsed_ms,
            "suspended_flip_stop_event": frame.suspended_flip_stop_event,
            "suspended_flip_count": frame.suspended_flip_count,
        },
        "event_queue": event_queue,
        "objects": {
            "count": frame.object_count,
            "fnv1a64": format!("{:016x}", frame.object_hash),
        },
        "variables_fnv1a64": format!("{:016x}", frame.variable_hash),
        "outcome": frame.outcome,
    })
}

fn flush_trace_frames(session: &mut Session) {
    if !session.trace_enabled {
        return;
    }
    for frame in session.rt.take_trace_frames() {
        let row = trace_frame_json(&session.rt, frame);
        if let Ok(line) = serde_json::to_string(&row) {
            session.trace_lines.push(line);
        }
    }
}

fn eval_to_json(v: &EvalValue) -> JsonValue {
    match v {
        EvalValue::Null => JsonValue::Null,
        EvalValue::Bool(b) => JsonValue::Bool(*b),
        EvalValue::Int(i) => serde_json::json!(i),
        EvalValue::Float(f) => serde_json::json!(f),
        EvalValue::Float80(raw) => serde_json::json!(float80_to_f64(raw)),
        EvalValue::String(b) => JsonValue::String(sj(b)),
        EvalValue::Array(items) => JsonValue::Array(items.iter().map(eval_to_json).collect()),
    }
}

#[derive(Serialize)]
struct Dialogue {
    page: String,
    pc: usize,
    step: usize,
    text: String,
}

#[derive(Serialize)]
struct RunResult {
    end: String,
    steps: usize,
    restarts: usize,
    host_vars: Vec<String>,
    pages: Vec<String>,
    dialogue: Option<Dialogue>,
}

struct Attempt {
    end: String,
    steps: usize,
    pages: Vec<String>,
    dialogue: Option<Dialogue>,
    unknown_var: Option<String>,
}

#[derive(Serialize)]
struct TextBatch {
    page: String,
    pc: usize,
    target: String,
    text: String,
    events: Vec<String>,
    vars: usize,
    segs: Vec<JsonValue>,
}

#[derive(Serialize)]
#[serde(tag = "kind")]
enum JsSceneEvent {
    #[serde(rename = "obj_create")]
    ObjectCreate {
        page: String,
        pc: usize,
        stack: Vec<String>,
        command: String,
        name: String,
        props: BTreeMap<String, JsonValue>,
    },
    #[serde(rename = "set_prop")]
    SetProp {
        name: String,
        prop_id: u8,
        prop: String,
        value: JsonValue,
        created: bool,
    },
    #[serde(rename = "obj_del")]
    ObjectDelete {
        name: String,
        pc: usize,
        stack: Vec<String>,
    },
    #[serde(rename = "command")]
    Command {
        page: String,
        pc: usize,
        command: String,
    },
}

#[derive(Serialize)]
struct InputFieldInfo {
    name: String,
    default_text: String,
}

#[derive(Serialize)]
struct StepSessionReport {
    status: String,
    /// 脚本执行过 Terminate（引擎请求关闭；status 同时为 halted）。
    terminated: bool,
    steps: usize,
    total_executed: u64,
    page: String,
    pc: usize,
    resolved_host_vars: Vec<String>,
    dialogue: Option<Dialogue>,
    text_batches: Vec<TextBatch>,
    scene_events: Vec<JsSceneEvent>,
    input_fields: Vec<InputFieldInfo>,
    buttons: Vec<String>,
    menu_items: Vec<String>,
    trace: Vec<String>,
    blocked_reason: Option<String>,
    save_screen: Option<SaveScreenInfo>,
    file_dialog: Option<FileDialogInfo>,
}

struct Session {
    rt: VmProjectRuntime,
    title_page: Option<usize>,
    menu_var: Vec<u8>,
    msg_end_var: Vec<u8>,
    auto_vars: BTreeSet<Vec<u8>>,
    waiting_click: bool,
    waiting_choice: bool,
    waiting_input: bool,
    choice_injected: bool,
    select_exec: Option<usize>,
    select_exec_b: Option<usize>,
    menu_stage: u8,
    choice: Vec<u8>,
    map_page: Option<usize>,
    pending_key: Option<u8>,
    key_applied: bool,
    /// 右键单帧脉冲：@RClick 已置真，下一次 step_session 结束时清回假。
    rclick_pulse: bool,
    /// 左键单帧脉冲（@LClick）。
    lclick_pulse: bool,
    frame_yield: bool,
    /// VM 停在“等菜单消失”的 Wait 上时，这个菜单的名字（等待宿主 choose()）。
    generic_menu: Option<Vec<u8>>,
    /// 宿主提供的当前日期时间 [年,月,日,时,分,秒]；每次 step_session 开始时写入 @Year/@Month/@Day/@Hour/@Min/@Sec。
    host_datetime: Option<[i64; 6]>,
    trace_enabled: bool,
    trace_lines: Vec<String>,
}

#[wasm_bindgen]
pub struct LmVm {
    files: Vec<(Vec<u8>, Vec<u8>, Vec<u8>)>,
    candidates: Vec<Vec<u8>>,
    session: Option<Session>,
    exit_page: Option<Vec<u8>>,
}

#[wasm_bindgen]
impl LmVm {
    #[wasm_bindgen(constructor)]
    pub fn new() -> LmVm {
        LmVm {
            files: Vec::new(),
            candidates: Vec::new(),
            session: None,
            exit_page: None,
        }
    }

    /// 传入一页：完整路径（CP932）、basename（CP932）、LSB 原始字节。
    pub fn add_page(&mut self, path_cp932: &[u8], basename_cp932: &[u8], lsb: &[u8]) {
        self.files
            .push((path_cp932.to_vec(), basename_cp932.to_vec(), lsb.to_vec()));
    }

    /// 注入 Random(0x1A) 的种子（JS: vm.set_random_seed(lo, hi)）。0/0 回落到默认种子。
    pub fn set_random_seed(&mut self, seed_lo: u32, seed_hi: u32) {
        crate::vm_eval::set_random_seed(((seed_hi as u64) << 32) | seed_lo as u64);
    }

    /// 当前 wasm 线性内存字节数（原生目标返回 0）。
    pub fn memory_bytes(&self) -> usize {
        #[cfg(target_arch = "wasm32")]
        {
            core::arch::wasm32::memory_size(0) * 65536
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            0
        }
    }

    /// 宿主注入数据文件（DBLoadTsvFile 用）。路径为脚本里的 CP932 路径，内容为文件原始字节。
    pub fn add_tsv(&mut self, path_cp932: &[u8], data: &[u8]) {
        crate::memory_db::add_file(path_cp932, data);
    }

    /// 同 add_tsv，但路径用 UTF-8 字符串（浏览器端没有 CP932 编码器）：斜杠自动换成反斜杠，内部转成 CP932。
    /// 用于 .lpm 菜单源文件等不在 txt 打包 blob 里的文件。
    pub fn add_file_utf8(&mut self, path: &str, data: &[u8]) {
        let normalized = path.replace('/', "\\");
        crate::memory_db::add_file(&enc(&normalized), data);
    }

    /// 取走“脚本要载入但宿主没注入”的数据文件：规范化后的 CP932 路径，十六进制，每行一个。
    pub fn take_missing_files(&mut self) -> String {
        crate::memory_db::drain_missing_files()
            .iter()
            .map(|p| p.iter().map(|b| format!("{:02x}", b)).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// 本线程内各函数 ID 的求值次数，格式 `0x45:3,0x46:1`（无头路线/浏览器端统计函数覆盖用）。
    pub fn function_call_counts(&self) -> String {
        crate::vm_eval::function_call_counts()
            .iter()
            .map(|(id, n)| format!("0x{id:02X}:{n}"))
            .collect::<Vec<_>>()
            .join(",")
    }

    pub fn page_count(&self) -> usize {
        self.files.len()
    }

    /// testdata/host_vars.hex 的全文（每行一个变量名的 CP932 十六进制）。
    pub fn set_host_var_candidates(&mut self, hex_lines: &str) {
        self.candidates = hex_lines
            .lines()
            .filter_map(from_hex)
            .filter(|v| !v.is_empty())
            .collect();
    }

    /// 启动交互式播放器会话。
    /// 配置 LPB 的退出页（VFF 路径，CP932）。须在 start_session 之前调用。
    pub fn set_exit_page(&mut self, path_cp932: &[u8]) {
        self.exit_page = Some(path_cp932.to_vec());
    }

    pub fn start_session(&mut self, entry_path_cp932: &[u8]) -> Result<String, String> {
        crate::memory_db::reset_tables();
        crate::host_ui::reset();
        set_host_stub(true);
        set_scene_log(true);
        let _ = (
            drain_text_log(),
            drain_scene_log(),
            drain_host_calls(),
            drain_missing_props(),
            drain_missing_set_targets(),
        );
        let mut rt = self.build_runtime(entry_path_cp932)?;
        if let Some(exit) = &self.exit_page {
            if !rt.set_exit_page(exit) {
                return Err(format!("exit page not mounted: {}", sj(exit)));
            }
        }
        let title_page = rt
            .project()
            .pages()
            .iter()
            .position(|p| p.basename.as_slice() == &b"0000003A.lsb"[..]);
        let select_exec = rt
            .project()
            .pages()
            .iter()
            .position(|p| p.basename.as_slice() == enc("■選択実行.lsb").as_slice());
        let select_exec_b = rt
            .project()
            .pages()
            .iter()
            .rposition(|p| p.basename.as_slice() == enc("■選択実行.lsb").as_slice())
            .filter(|i| Some(*i) != select_exec);
        let map_page = rt
            .project()
            .pages()
            .iter()
            .position(|p| p.basename.as_slice() == enc("000002A1.lsb").as_slice());
        let page = rt
            .current_page_index()
            .map(|i| page_label(&rt, i))
            .unwrap_or_default();
        self.session = Some(Session {
            rt,
            title_page,
            menu_var: enc("選択値"),
            msg_end_var: enc("__メッセージ終了"),
            auto_vars: BTreeSet::new(),
            waiting_click: false,
            waiting_choice: false,
            waiting_input: false,
            choice_injected: false,
            select_exec,
            select_exec_b,
            menu_stage: 0,
            choice: Vec::new(),
            map_page,
            pending_key: None,
            key_applied: false,
            rclick_pulse: false,
            lclick_pulse: false,
            frame_yield: false,
            generic_menu: None,
            host_datetime: None,
            trace_enabled: false,
            trace_lines: Vec::new(),
        });
        Ok(page)
    }

    /// 开启/关闭 JSON Lines Trace。`frame` 是单调 VM step 序号，不是渲染器帧号。
    pub fn set_trace_enabled(&mut self, enabled: bool) -> Result<(), String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        if !enabled {
            flush_trace_frames(s);
        }
        s.rt.set_trace_enabled(enabled);
        s.trace_enabled = enabled;
        Ok(())
    }

    /// 取走自上次调用以来的 JSON Lines Trace；每行是 VM step 或宿主输入事件。
    pub fn take_trace_jsonl(&mut self) -> Result<String, String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        flush_trace_frames(s);
        Ok(std::mem::take(&mut s.trace_lines).join("\n"))
    }

    /// 推进一步或多步交互会话，直到等待点击、等待选项、等待输入、达到步数上限、阻塞或结束。
    pub fn step_session(
        &mut self,
        max_steps: u32,
        auto_empty_mesend: bool,
    ) -> Result<String, String> {
        let candidates = self.candidates.clone();
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        // 宿主时间：读档会把这些变量换回存档时的值，所以每次推进前都重新写入。
        if let Some(d) = s.host_datetime {
            for (name, v) in ["@Year", "@Month", "@Day", "@Hour", "@Min", "@Sec"]
                .iter()
                .zip(d)
            {
                s.rt.eval_context_mut()
                    .set(name.as_bytes().to_vec(), EvalValue::Int(v));
            }
        }
        if s.waiting_click {
            return Err("session waiting for advance()".to_string());
        }
        if s.waiting_choice {
            return Err("session waiting for choose()".to_string());
        }
        if s.waiting_input {
            return Err("session waiting for submit_input() / click_button()".to_string());
        }

        // 上一次让出的是“等菜单消失”的 Wait，用户已经选了：触发该菜单的 PR_ONSELECT（第 0 阶段）。
        if s.choice_injected {
            if let Some(menu) = s.generic_menu.take() {
                let choice = s.choice.clone();
                s.choice_injected = false;
                let _ = dispatch_title_menu(&mut s.rt, &menu, &choice, 0);
            }
        }

        set_host_stub(true);
        set_scene_log(true);
        let _ = (
            drain_host_calls(),
            drain_missing_props(),
            drain_missing_set_targets(),
        );

        let mut status = "max_steps".to_string();
        let mut steps = 0usize;
        let mut resolved_host_vars = Vec::new();
        let mut dialogue = None;
        let mut text_batches = Vec::new();
        let mut scene_events = Vec::new();
        let mut input_fields = Vec::new();
        let mut buttons = Vec::new();
        let mut blocked_reason = None;
        let mut save_screen = None;
        let mut file_dialog = None;
        let mut last_pc = s.rt.pc().map(|p| p.0).unwrap_or(0);
        let mut last_page = s.rt.current_page_index().unwrap_or(0);
        let mut spin_counts: HashMap<(usize, usize), u32> = HashMap::new();
        let mut recent: Vec<(usize, usize)> = Vec::new();

        for i in 0..max_steps as usize {
            let page = s.rt.current_page_index().unwrap_or(last_page);
            let pc = s.rt.pc().map(|p| p.0).unwrap_or(last_pc);
            last_page = page;
            last_pc = pc;
            recent.push((page, pc));
            if recent.len() > 12 {
                recent.remove(0);
            }

            // 菜单循环(0087 pc81..109)已退出、走到循环之后：复位，下一次菜单再让出等选择。
            if s.choice_injected
                && ((Some(page) == s.select_exec && pc == 110)
                    || (Some(page) == s.select_exec_b && pc == 64))
            {
                s.choice_injected = false;
                s.menu_stage = 0;
            }
            // 新机制：标题菜单在 0087「■選択実行」PC 81 等待选择；旧机制是标题页 PC 44 读「選択値」。两处都要在没选时让出。
            if !s.choice_injected
                && ((Some(page) == s.select_exec && pc == 81)
                    || (Some(page) == s.select_exec_b && pc == 35 && menu_present(&s.rt))
                    || (Some(page) == s.title_page && pc == 44 && selection_empty(&s.rt)))
            {
                s.waiting_choice = true;
                status = "need_choice".to_string();
                break;
            }
            // 地图主循环（000002A1）只在 PC 15 检查 @KeyPush，PC 11 是下一圈的循环头：
            // 在 PC 15 之前置位排队的键，下一次到 PC 11 清零并让出控制，一次 queue_key = 走一格（与 e2e 的 drive_keys 同一套）。
            if Some(page) == s.map_page {
                if pc == 11 && s.key_applied {
                    s.rt.eval_context_mut().set(
                        b"@KeyPush".to_vec(),
                        EvalValue::Array(vec![EvalValue::Int(0); 256]),
                    );
                    s.key_applied = false;
                    status = "max_steps".to_string();
                    break;
                }
                if s.frame_yield && pc == 11 && i > 0 && !s.key_applied {
                    status = "frame".to_string();
                    break;
                }
                if pc == 15 && !s.key_applied {
                    if let Some(k) = s.pending_key.take() {
                        let mut arr = vec![EvalValue::Int(0); 256];
                        arr[k as usize] = EvalValue::Int(1);
                        s.rt.eval_context_mut()
                            .set(b"@KeyPush".to_vec(), EvalValue::Array(arr));
                        s.key_applied = true;
                    }
                }
            }
            if s.choice_injected
                && s.menu_stage < 2
                && ((Some(page) == s.select_exec && pc == 81)
                    || (Some(page) == s.select_exec_b && pc == 35))
            {
                let menu = enc("選択メニュー");
                let choice = s.choice.clone();
                s.menu_stage = dispatch_title_menu(&mut s.rt, &menu, &choice, s.menu_stage);
            }

            let load_generation_before = s.rt.load_generation();
            let out = s.rt.step();
            steps = i + 1;

            // GameLoad 替换了整个 VM 运行状态。丢弃旧 PC 对应的宿主日志，
            // 清除旧页面遗留的交互等待，但保留静态页面索引和项目配置。
            if s.rt.load_generation() != load_generation_before {
                let _ = drain_scene_log();
                let _ = drain_text_log();

                s.waiting_click = false;
                s.waiting_choice = false;
                s.waiting_input = false;
                s.choice_injected = false;
                s.generic_menu = None;
                s.menu_stage = 0;
                s.choice.clear();
                s.pending_key = None;
                s.key_applied = false;
                s.frame_yield = false;

                // 不处理旧 GameLoad 指令的 outcome，也不沿用旧日志。
                continue;
            }

            let mut had_activity = false;
            for ev in drain_scene_log() {
                had_activity = true;
                scene_events.push(convert_scene_event(&s.rt, ev));
            }

            match out {
                ProjectStepOutcome::SaveScreenRequested { request } => {
                    save_screen = Some(SaveScreenInfo::from(&request));
                    status = "need_save_screen".to_string();
                    break;
                }
                ProjectStepOutcome::FileDialogRequested { request } => {
                    file_dialog = Some(FileDialogInfo::from(&request));
                    status = "need_file_dialog".to_string();
                    break;
                }
                ProjectStepOutcome::Blocked { reason } => {
                    if let Some(shown) = reason
                        .split("unknown variable: ")
                        .nth(1)
                        .map(|x| x.trim().to_string())
                    {
                        let name = candidates
                            .iter()
                            .find(|c| String::from_utf8_lossy(c) == shown.as_str())
                            .cloned()
                            .unwrap_or_else(|| shown.as_bytes().to_vec());
                        if !s.auto_vars.contains(&name) {
                            let val = host_default(&name);
                            s.rt.eval_context_mut().set(name.clone(), val);
                            s.auto_vars.insert(name.clone());
                            resolved_host_vars.push(sj(&name));
                            s.rt.clear_block();
                            continue;
                        }
                    }
                    status = "blocked".to_string();
                    blocked_reason = Some(reason);
                    break;
                }
                ProjectStepOutcome::Waiting { .. } => {
                    // 推断：VM 停在“等菜单消失”的 Wait 上时，这个菜单就是选择点（任意 Menu 对象）。
                    if let Some(menu) = s.rt.waiting_menu() {
                        s.generic_menu = Some(menu);
                        s.waiting_choice = true;
                        status = "need_choice".to_string();
                    } else {
                        status = "waiting_time".to_string();
                    }
                    break;
                }
                ProjectStepOutcome::Halted | ProjectStepOutcome::HaltedByExit { .. } => {
                    status = "halted".to_string();
                    break;
                }
                _ => {}
            }

            let mut should_yield = false;
            for rec in drain_text_log() {
                had_activity = true;
                let text = decode_chars(&rec.chars);
                let events: Vec<String> = rec.events.iter().map(|e| sj(e)).collect();
                let has_mesend = rec.events.iter().any(|e| e.ends_with(b"MESEND"));
                let has_waitplay = rec.events.iter().any(|e| e.starts_with(b"^WAITPLAY"));
                let p_label = page_label(&s.rt, rec.page);
                let target = sj(&rec.target);

                if !text.is_empty() && dialogue.is_none() {
                    dialogue = Some(Dialogue {
                        page: p_label.clone(),
                        pc: rec.pc,
                        step: steps,
                        text: text.clone(),
                    });
                }
                if !text.is_empty() || !events.is_empty() {
                    text_batches.push(TextBatch {
                        page: p_label,
                        pc: rec.pc,
                        target,
                        text: text.clone(),
                        events,
                        vars: rec.vars,
                        segs: build_segs(&s.rt, &rec.nodes),
                    });
                }

                if !rec.chars.is_empty() || has_waitplay || (has_mesend && !auto_empty_mesend) {
                    if has_mesend {
                        s.waiting_click = true;
                        status = "wait_click".to_string();
                    } else {
                        status = "dialogue".to_string();
                    }
                    should_yield = true;
                } else if has_mesend && auto_empty_mesend {
                    set_msg_end(&mut s.rt, &s.msg_end_var);
                }
            }
            if should_yield {
                break;
            }

            if had_activity {
                spin_counts.clear();
            } else {
                let c = spin_counts.entry((page, pc)).or_insert(0);
                *c += 1;
                if *c >= 512 {
                    let (edits, btns) = inspect_interactive_ui(&s.rt);
                    if !edits.is_empty() || !btns.is_empty() {
                        input_fields = edits;
                        buttons = btns;
                        s.waiting_input = true;
                        status = if input_fields.is_empty() {
                            "need_action".to_string()
                        } else {
                            "need_input".to_string()
                        };
                        break;
                    }
                }
            }
        }

        flush_trace_frames(s);

        let cur_page =
            s.rt.current_page_index()
                .map(|i| page_label(&s.rt, i))
                .unwrap_or_else(|| page_label(&s.rt, last_page));
        let cur_pc = s.rt.pc().map(|p| p.0).unwrap_or(last_pc);
        let menu_items: Vec<String> = if status == "need_choice" {
            let menu_name = s
                .generic_menu
                .clone()
                .unwrap_or_else(|| enc("選択メニュー"));
            s.rt.eval_context()
                .menu_items(&menu_name)
                .map(|v| v.iter().map(|n| sj(n)).collect())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let trace: Vec<String> = if status == "need_action" {
            // 基名相同的页面不止一个（如 4 个 ■選択実行），所以带上页面索引；最前面加宿主侧的菜单状态。
            let mut t: Vec<String> = recent
                .iter()
                .map(|(p, c)| format!("{}#{}:{}", page_label(&s.rt, *p), p, c))
                .collect();
            t.insert(
                0,
                format!(
                    "[host choice_injected={} menu_stage={} choice={}]",
                    s.choice_injected,
                    s.menu_stage,
                    sj(&s.choice)
                ),
            );
            t
        } else {
            Vec::new()
        };
        if s.rclick_pulse {
            s.rt.eval_context_mut()
                .set(b"@RClick".to_vec(), EvalValue::Bool(false));
            s.rclick_pulse = false;
        }
        if s.lclick_pulse {
            s.rt.eval_context_mut()
                .set(b"@LClick".to_vec(), EvalValue::Bool(false));
            s.lclick_pulse = false;
        }
        // 按键是一次性的：宿主一旦被叫去处理菜单/点击/输入/确认框，就把本轮排队的 @KeyPush 清掉。
        // 否则菜单关闭后脚本回到同一轮循环继续读 @KeyPush[77]，会把刚关掉的菜单立刻又打开
        // （证据：选「閉じる」后追踪到 000002A1 pc391 -> pc396 重新置位 メニューコマンドフラグ）。
        if s.key_applied
            && matches!(
                status.as_str(),
                "need_choice"
                    | "wait_click"
                    | "need_input"
                    | "need_action"
                    | "need_save_screen"
                    | "need_file_dialog"
            )
        {
            s.rt.eval_context_mut().set(
                b"@KeyPush".to_vec(),
                EvalValue::Array(vec![EvalValue::Int(0); 256]),
            );
            s.key_applied = false;
        }
        let report = StepSessionReport {
            terminated: s.rt.terminated(),
            status,
            steps,
            total_executed: s.rt.total_executed(),
            page: cur_page,
            pc: cur_pc,
            resolved_host_vars,
            dialogue,
            text_batches,
            scene_events,
            input_fields,
            buttons,
            menu_items,
            trace,
            blocked_reason,
            save_screen,
            file_dialog,
        };
        serde_json::to_string(&report).map_err(|e| e.to_string())
    }

    /// 完成当前 SaveScreen 宿主请求，并将截图原始字节写入虚拟文件系统。
    pub fn complete_save_screen(&mut self, data: &[u8]) -> Result<(), String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        s.rt.complete_save_screen(data).map_err(|e| e.to_string())?;
        append_trace_input(
            s,
            "complete_save_screen",
            serde_json::json!({ "byte_len": data.len() }),
        );
        Ok(())
    }

    /// 读取脚本写出的虚拟文件（如 "mem:__workscr.gal"）；不存在返回 None。
    pub fn virtual_file(&self, path: &str) -> Option<Vec<u8>> {
        let p = enc(path);
        // 先查存在性：get_file 会把缺失路径记进“待注入”清单。
        crate::memory_db::file_exists(&p).then(|| crate::memory_db::get_file(&p)).flatten()
    }

    pub fn set_cinema_length(&self, source: &str, frames: u32) {
        crate::memory_db::set_cinema_length(&enc(source), frames as u64);
    }

    /// 动画当前帧；-1 = VM 没在计时，-2 = 对象已删除。
    pub fn cinema_position(&self, name: &str) -> i32 {
        self.session
            .as_ref()
            .map_or(-1, |s| s.rt.cinema_position(&enc(name)) as i32)
    }

    pub fn gauges_active(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.rt.eval_context().gauges_active())
    }

    pub fn file_revision(&self) -> u32 {
        crate::memory_db::file_revision()
    }

    /// 完成当前 SelectOpenFile / SelectSaveFile / SelectDirectory 请求。传入 None 表示取消；
    /// Some(path) 使用 Unicode 路径输入，边界处编码为游戏所需的 CP932。
    pub fn complete_file_dialog(&mut self, selected_path: Option<String>) -> Result<(), String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        let trace_path = selected_path.clone();
        let selected_path = selected_path.map(|path| enc(&path));
        s.rt.complete_file_dialog(selected_path)
            .map_err(|e| e.to_string())?;
        append_trace_input(
            s,
            "complete_file_dialog",
            serde_json::json!({ "selected_path": trace_path }),
        );
        Ok(())
    }

    /// 推进虚拟时钟（毫秒）并提交到期运动；脚本等待由后续 step_session 恢复。
    pub fn advance_time(&mut self, dt_ms: u32) -> Result<(), String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        s.rt.advance_time(dt_ms as u64);
        append_trace_input(s, "advance_time", serde_json::json!({ "dt_ms": dt_ms }));
        Ok(())
    }

    /// 活动的 PropMotion 数（含暂停的）。宿主据此决定是否每帧刷新对象、是否保留自制补间。
    pub fn motion_active_count(&self) -> Result<u32, String> {
        let s = self
            .session
            .as_ref()
            .ok_or_else(|| "session not started".to_string())?;
        Ok(s.rt.motion_active_count() as u32)
    }

    /// 当前虚拟时钟（毫秒，f64 以避免 JS BigInt）。
    pub fn now_ms(&self) -> Result<f64, String> {
        let s = self
            .session
            .as_ref()
            .ok_or_else(|| "session not started".to_string())?;
        Ok(s.rt.now_ms() as f64)
    }

    /// 设置虚拟按键状态（key_code 对应标准按键码，如 37:左, 38:上, 39:右, 40:下）。
    pub fn set_key_state(&mut self, key_code: u8, down: bool, push: bool) -> Result<(), String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        {
            let ctx = s.rt.eval_context_mut();
            let mut update_key_array = |name: &[u8], val: i64| {
                let mut arr = match ctx.get(name) {
                    Some(EvalValue::Array(items)) => items.clone(),
                    _ => vec![EvalValue::Int(0); 256],
                };
                if arr.len() < 256 {
                    arr.resize(256, EvalValue::Int(0));
                }
                if let Some(slot) = arr.get_mut(key_code as usize) {
                    *slot = EvalValue::Int(val);
                }
                ctx.set(name.to_vec(), EvalValue::Array(arr));
            };

            update_key_array(b"@KeyDown", if down { 1 } else { 0 });
            update_key_array(b"@KeyPush", if push { 1 } else { 0 });
        }
        append_trace_input(
            s,
            "key_state",
            serde_json::json!({
                "key_code": key_code,
                "down": down,
                "push": push,
            }),
        );
        Ok(())
    }

    /// 清空所有 @KeyPush（通常在每帧处理完输入后调用，保留 @KeyDown 按住状态）。
    /// 帧同步按键：排队一个键码，下一次 step_session 会在地图主循环的 PC 15 前置位 @KeyPush，
    /// 走完一圈（回到 PC 11）后清零并返回 status=max_steps。一次调用 = 走一格。
    /// 只在地图场景（步进状态 max_steps）有意义；等待点击/选择/输入时返回错误。
    pub fn queue_key(&mut self, key_code: u8) -> Result<(), String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        if s.waiting_click || s.waiting_choice || s.waiting_input {
            return Err(
                "session is waiting for a click/choice/input; queue_key is for the map loop"
                    .to_string(),
            );
        }
        s.pending_key = Some(key_code);
        append_trace_input(s, "queue_key", serde_json::json!({ "key_code": key_code }));
        Ok(())
    }

    /// 开启后，地图主循环每回到循环头(PC 11)就返回 status="frame"，由宿主按帧驱动。
    pub fn set_frame_yield(&mut self, on: bool) -> Result<(), String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        s.frame_yield = on;
        append_trace_input(s, "set_frame_yield", serde_json::json!({ "enabled": on }));
        Ok(())
    }

    pub fn clear_key_pushes(&mut self) -> Result<(), String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        s.rt.eval_context_mut().set(
            b"@KeyPush".to_vec(),
            EvalValue::Array(vec![EvalValue::Int(0); 256]),
        );
        append_trace_input(s, "clear_key_pushes", JsonValue::Null);
        Ok(())
    }

    /// 开启/关闭定时器调度（默认关闭，直到 L5 在真实路线上验证）。
    pub fn enable_timers(&mut self, on: bool) -> Result<(), String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        s.rt.set_timers_enabled(on);
        append_trace_input(s, "enable_timers", serde_json::json!({ "enabled": on }));
        Ok(())
    }

    /// F2：宿主持有等待（need_choice / wait_click / need_input）期间，让到期的定时器回调照常执行。
    /// 状态画面的文字由 1ms 定时器的回调生成，而紧接着的「閉じる」菜单是宿主等待，所以必须在这里跑。
    /// 不会执行宿主正持有的那条命令，也不会改变等待状态；返回的报告里 status 保持当前等待状态，
    /// 宿主只需要处理其中的 scene_events / text_batches（以及 blocked_reason）。
    pub fn service_timers(&mut self, max_steps: u32) -> Result<String, String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        let held = if s.waiting_choice {
            "need_choice"
        } else if s.waiting_click {
            "wait_click"
        } else if s.waiting_input {
            "need_input"
        } else {
            "idle"
        };
        append_trace_input(
            s,
            "service_timers",
            serde_json::json!({ "max_steps": max_steps, "held_status": held }),
        );
        let mut text_batches = Vec::new();
        let mut scene_events = Vec::new();
        let mut blocked_reason = None;
        let mut steps = 0usize;
        let mut trace: Vec<String> = Vec::new();
        if held != "idle" {
            set_host_stub(true);
            set_scene_log(true);
            let _ = (
                drain_host_calls(),
                drain_missing_props(),
                drain_missing_set_targets(),
            );
            let svc = s.rt.run_timer_callbacks(max_steps as usize);
            steps = svc.steps;
            trace.push(format!(
                "fired={} steps={} waiting_in_callback={} truncated={} outcome={:?}",
                svc.fired, svc.steps, svc.waiting_in_callback, svc.truncated, svc.outcome
            ));
            if let Some(ProjectStepOutcome::Blocked { reason }) = svc.outcome {
                blocked_reason = Some(reason);
            }
            for ev in drain_scene_log() {
                scene_events.push(convert_scene_event(&s.rt, ev));
            }
            for rec in drain_text_log() {
                let text = decode_chars(&rec.chars);
                let events: Vec<String> = rec.events.iter().map(|e| sj(e)).collect();
                if text.is_empty() && events.is_empty() {
                    continue;
                }
                text_batches.push(TextBatch {
                    page: page_label(&s.rt, rec.page),
                    pc: rec.pc,
                    target: sj(&rec.target),
                    text,
                    events,
                    vars: rec.vars,
                    segs: build_segs(&s.rt, &rec.nodes),
                });
            }
        }
        flush_trace_frames(s);
        let cur_page =
            s.rt.current_page_index()
                .map(|i| page_label(&s.rt, i))
                .unwrap_or_default();
        let cur_pc = s.rt.pc().map(|p| p.0).unwrap_or(0);
        let report = StepSessionReport {
            terminated: s.rt.terminated(),
            status: held.to_string(),
            steps,
            total_executed: s.rt.total_executed(),
            page: cur_page,
            pc: cur_pc,
            resolved_host_vars: Vec::new(),
            dialogue: None,
            text_batches,
            scene_events,
            input_fields: Vec::new(),
            buttons: Vec::new(),
            menu_items: Vec::new(),
            trace,
            blocked_reason,
            save_screen: None,
            file_dialog: None,
        };
        serde_json::to_string(&report).map_err(|e| e.to_string())
    }

    /// 已触发的定时器回调累计次数。
    pub fn timer_fire_count(&self) -> u32 {
        self.session
            .as_ref()
            .map(|s| s.rt.timer_fire_count() as u32)
            .unwrap_or(0)
    }

    /// 确认当前等待点击（MESEND），置位 __メッセージ終了 后可继续 step_session。
    pub fn advance(&mut self) -> Result<(), String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        if !s.waiting_click {
            return Err("session is not waiting for advance()".to_string());
        }
        set_msg_end(&mut s.rt, &s.msg_end_var);
        s.waiting_click = false;
        append_trace_input(s, "advance_dialogue", JsonValue::Null);
        Ok(())
    }

    /// 注入菜单选项并解除选项等待。
    pub fn choose(&mut self, choice: &str) -> Result<(), String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        let val = enc(if choice.is_empty() {
            "はじめから"
        } else {
            choice
        });
        // 新机制：不再直接写「選択値」，而是记下选择，到 0087 PC 81 时按菜单回调分派（见 dispatch_title_menu）。
        s.choice = val;
        s.choice_injected = true;
        s.waiting_choice = false;
        let choice_text = sj(&s.choice);
        append_trace_input(s, "choose", serde_json::json!({ "choice": choice_text }));
        Ok(())
    }

    /// 在输入框等待态写入文本（PR_TEXT=50）并触发确认按钮（PR_ONNOTIFY 回调）。
    pub fn submit_input(&mut self, value: &str) -> Result<(), String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        let (edits, btns) = inspect_interactive_ui(&s.rt);
        let edit_name = edits
            .first()
            .map(|e| enc(&e.name))
            .ok_or_else(|| "no active edit field".to_string())?;
        s.rt.eval_context_mut()
            .set_object_property(&edit_name, 50, EvalValue::String(enc(value)));
        let btn = btns
            .iter()
            .find(|b| b.ends_with("OK"))
            .or_else(|| btns.first())
            .cloned()
            .ok_or_else(|| "no active action button".to_string())?;
        s.waiting_input = false;
        trigger_button(&mut s.rt, &enc(&btn))?;
        append_trace_input(
            s,
            "submit_input",
            serde_json::json!({ "value": value, "button": btn }),
        );
        Ok(())
    }

    /// 宿主左键：@LClick 置真一帧，并向命中的 `target` 派发 ONLBTNDOWN(36)/ONLBTNUP(37)。
    /// 命中测试由宿主按画面矩形完成。菜单等待 choose() 时忽略（菜单走 choose）。
    /// 证据 A：CrySirror `vm.rs:1902 pointer_target`。未实现：IGNOREMOUSE、悬停事件。
    pub fn left_click(&mut self, target: Option<String>) -> Result<bool, String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        if s.waiting_choice {
            return Ok(false);
        }
        s.rt.eval_context_mut()
            .set(b"@LClick".to_vec(), EvalValue::Bool(true));
        s.lclick_pulse = true;
        let mut fired = false;
        if let Some(name) = target.as_deref() {
            // 事件帧后进先出：先压 UP 再压 DOWN，执行顺序为 DOWN → UP。
            for prop in [37u8, 36] {
                fired |= s.rt.emit_event(&enc(name), prop, Vec::new())?;
            }
        }
        append_trace_input(
            s,
            "left_click",
            serde_json::json!({ "target": target, "fired": fired }),
        );
        Ok(fired)
    }

    /// 宿主右键：把 @RClick 置真一帧（脚本可直接读，例如 `■開始.lsb` 的回想等待），
    /// 并向 `target`（指针下的对象，可省略）派发 ONRBTNDOWN。返回是否触发了对象回调。
    /// 证据 A：CrySirror `vm.rs:1044`（@rclick 读当帧右键）、`2016`（ONRBTNDOWN）。
    /// 未实现：指针命中测试。
    pub fn right_click(&mut self, target: Option<String>) -> Result<bool, String> {
        const PR_ONRBTNDOWN: u8 = 38;
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        s.rt.eval_context_mut()
            .set(b"@RClick".to_vec(), EvalValue::Bool(true));
        s.rclick_pulse = true;
        // 等待中的菜单只有 PR_RCLICKSCRAP 为真才被右键销毁（CrySirror vm.rs:1796-1815，A 级）。
        // 销毁前触发 PR_ONCLOSING(76)，与 cancel_menu 一致；此时不再派发对象回调。
        const PR_RCLICKSCRAP: u8 = 73;
        let scrap = s.generic_menu.clone().filter(|menu| {
            s.rt.eval_context()
                .get_object_property_explicit(menu, PR_RCLICKSCRAP)
                .is_some_and(|v| v.truthy())
        });
        let fired = if let Some(menu) = scrap {
            let _ = s.rt.emit_event(&menu, 76, Vec::new());
            s.rt.eval_context_mut().delete_object(&menu);
            s.generic_menu = None;
            s.waiting_choice = false;
            s.choice_injected = false;
            true
        } else {
            match target.as_deref() {
                Some(name) => s.rt.emit_event(&enc(name), PR_ONRBTNDOWN, Vec::new())?,
                None => false,
            }
        };
        // 菜单仍在等 choose() 时不会再执行脚本：立即撤销脉冲，避免残留到选择之后。
        if !fired && s.waiting_choice {
            s.rt.eval_context_mut()
                .set(b"@RClick".to_vec(), EvalValue::Bool(false));
            s.rclick_pulse = false;
        }
        append_trace_input(
            s,
            "right_click",
            serde_json::json!({ "target": target, "fired": fired }),
        );
        Ok(fired)
    }

    /// 触发已注册按钮的 PR_ONNOTIFY(33) 回调（同时设置 @Sender）。
    pub fn click_button(&mut self, button_name: &str) -> Result<(), String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        s.waiting_input = false;
        trigger_button(&mut s.rt, &enc(button_name))?;
        append_trace_input(
            s,
            "click_button",
            serde_json::json!({ "button": button_name }),
        );
        Ok(())
    }

    /// 导出当前 EvalContext 中所有已注册对象及其属性快照（JSON）。
    /// 宿主提供可选显示模式（选项页的 GetDisplayMode 循环读取），并定义 `@DisplayModeCount`。
    /// 格式 `宽,高,位深,刷新率;...`，例如 `640,480,32,60;800,600,32,60`。必须在 start_session 之后调用。
    pub fn set_display_modes(&mut self, spec: &str) -> Result<(), String> {
        let modes = parse_display_modes(spec)?;
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        s.rt.set_display_modes(&modes);
        append_trace_input(
            s,
            "set_display_modes",
            serde_json::json!({ "modes": modes }),
        );
        Ok(())
    }

    /// 宿主提供图片尺寸表（JSON：`{"资源路径":[单帧宽,单帧高],...}`），路径分隔符 '/' 或 '\\' 均可。
    /// 必须在 start_session 之后、第一次 step_session 之前调用（0115/0116 创建并摆放对话框时就要读尺寸）。
    pub fn set_image_sizes(&mut self, json: &str) -> Result<(), String> {
        let map: std::collections::HashMap<String, [i64; 2]> =
            serde_json::from_str(json).map_err(|e| format!("image sizes json: {e}"))?;
        let list: Vec<(Vec<u8>, i64, i64)> = map
            .into_iter()
            .map(|(k, v)| (enc(&k), v[0], v[1]))
            .collect();
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        s.rt.set_image_sizes(&list);
        let mut sorted = list.clone();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        append_trace_input(
            s,
            "set_image_sizes",
            serde_json::json!({
                "items": sorted.iter().map(|(path, width, height)| {
                    serde_json::json!({ "path": sj(path), "width": width, "height": height })
                }).collect::<Vec<_>>()
            }),
        );
        Ok(())
    }

    /// primary 屏绘制列表 JSON：[{name, kind, alpha, priority}]，从后到前。
    pub fn render_list(&self) -> Result<String, String> {
        let s = self
            .session
            .as_ref()
            .ok_or_else(|| "session not started".to_string())?;
        let items: Vec<JsonValue> = s
            .rt
            .eval_context()
            .render_list()
            .iter()
            .map(|i| {
                serde_json::json!({"name": sj(&i.name), "kind": i.kind,
                    "alpha": i.alpha, "priority": i.priority, "x": i.x, "y": i.y, "parts": i.parts,
                    "repeat": i.repeat, "autoscrap": i.autoscrap, "fill": i.fill, "tf": i.transform, "br": i.brightness})
            })
            .collect();
        serde_json::to_string(&items).map_err(|e| e.to_string())
    }

    pub fn session_objects(&self) -> Result<String, String> {
        let s = self
            .session
            .as_ref()
            .ok_or_else(|| "session not started".to_string())?;
        let ctx = s.rt.eval_context();
        let mut out: BTreeMap<String, BTreeMap<String, JsonValue>> = BTreeMap::new();
        for obj in ctx.objects() {
            let mut props = BTreeMap::new();
            for id in 0u8..=0xAD {
                let key = prop_name(id)
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| format!("0x{:02X}", id));
                if id == 1 {
                    // PR_PARENT 是对象树的动态视图：Flip 完成后根对象可能从 primary 变为 back，反之亦然。
                    if let Ok(value) = ctx.get_prop_value(obj, 1) {
                        props.insert(key, eval_to_json(&value));
                    }
                } else if let Some(v) = ctx.get_object_property_explicit(obj, id) {
                    props.insert(key, eval_to_json(v));
                }
            }
            out.insert(sj(obj), props);
        }
        serde_json::to_string(&out).map_err(|e| e.to_string())
    }

    /// 宿主在一次性特效（爆炸等 Cinema）播完后删除对应对象，等价于脚本里的 ObjDel。
    /// 原版靠 PR_AUTOSCRAP 在播放结束时销毁；本 VM 没有播放时长模型，由宿主按 .lcm 总长来判断。
    /// 返回对象之前是否存在。   // l4-remove-object
    pub fn remove_object(&mut self, name: &str) -> Result<bool, String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        let key = enc(name);
        let existed = s.rt.eval_context().object_exists(&key);
        if existed {
            s.rt.eval_context_mut().delete_object(&key);
            append_trace_input(s, "remove_object", serde_json::json!({ "name": name }));
        }
        Ok(existed)
    }

    /// 宿主入口：像脚本 `Call` 一样从页面开头（PC 0）进入指定页面（如右键菜单、存档/读档页），
    /// 返回地址为当前位置。`path` 为项目内完整路径，反斜杠分隔，例如 `ノベルシステム\\■セーブ.lsb`。
    pub fn invoke_page(&mut self, path: &str) -> Result<(), String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        s.rt.invoke_event_target(&enc(path))?;
        s.waiting_click = false;
        s.waiting_choice = false;
        s.waiting_input = false;
        s.choice_injected = false;
        s.generic_menu = None;
        append_trace_input(s, "invoke_page", serde_json::json!({ "path": path }));
        Ok(())
    }

    /// 取消当前等待中的菜单（相当于游戏里对菜单点右键）：先触发它的 PR_ONCLOSING(76)（破棄時），再销毁该菜单对象，
    /// 让脚本里的 `Wait Exists(菜单)` 结束并返回上一级。证据：■セーブ.lsb pc33 `Wait Exists(セーブメニュー)` 之后
    /// 才 ObjDel メニュー背景并还原メッセージボックス右键回调；存档菜单里没有「閉じる」项，只能这样退出。
    /// 没有等待中的菜单时报错。
    pub fn cancel_menu(&mut self) -> Result<(), String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        let menu = s
            .generic_menu
            .take()
            .ok_or_else(|| "no menu is waiting".to_string())?;
        let _ = s.rt.emit_event(&menu, 76, Vec::new());
        s.rt.eval_context_mut().delete_object(&menu);
        s.waiting_choice = false;
        s.choice_injected = false;
        append_trace_input(s, "cancel_menu", serde_json::json!({ "menu": sj(&menu) }));
        Ok(())
    }

    /// 滑块控件（如音量调整里的 スライダー（BGM））：把 PR_VALUE 设为 `value`（限制在 PR_MIN..PR_MAX），
    /// 再触发它的 PR_ONNOTIFY(33)，新值（整数）放进 @ParamStr[0]。
    /// 推断：用整数而不是字符串——脚本把 @ParamStr[0] 直接存进 StatusBGMVolume，随后做 `BGMVolumePer[0] * 该变量 / 1000` 的算术（0000012E pc1280-1281），字符串会类型不符。
    /// 证据：0000012E `スライダー変更` 用 @Sender 区分滑块、`@ParamStr[0]` 取新值，随后设置 BGM/SE/VOICE 音频对象音量(属性 28)；
    /// 滑块属性 PR_MIN=0/PR_MAX=1000/PR_VALUE。对象不存在或没有通知回调时报错。
    pub fn set_slider(&mut self, name: &str, value: i64) -> Result<(), String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        let key = enc(name);
        let ctx = s.rt.eval_context_mut();
        // 属性号：PR_MIN=123, PR_MAX=124, PR_VALUE=125（prop_table）
        if ctx.get_object_property_explicit(&key, 125).is_none() {
            return Err(format!("{name}: not a slider (no PR_VALUE)"));
        }
        let lo = match ctx.get_object_property_explicit(&key, 123) {
            Some(EvalValue::Int(n)) => *n,
            _ => 0,
        };
        let hi = match ctx.get_object_property_explicit(&key, 124) {
            Some(EvalValue::Int(n)) => *n,
            _ => 1000,
        };
        let v = value.clamp(lo.min(hi), hi.max(lo));
        ctx.set_object_property(&key, 125, EvalValue::Int(v));
        let fired = s.rt.emit_event(&key, 33, vec![EvalValue::Int(v)])?;
        if !fired {
            return Err(format!("{name}: no PR_ONNOTIFY callback"));
        }
        s.waiting_choice = false;
        s.choice_injected = false;
        s.generic_menu = None;
        append_trace_input(
            s,
            "set_slider",
            serde_json::json!({ "name": name, "value": v }),
        );
        Ok(())
    }

    /// 宿主提供当前本地日期时间（浏览器传 new Date() 的各分量，月份 1-12）。存档标题用它拼 `YY/MM/DD hh:mm`。
    pub fn set_host_datetime(
        &mut self,
        year: i32,
        month: i32,
        day: i32,
        hour: i32,
        minute: i32,
        second: i32,
    ) -> Result<(), String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        s.host_datetime = Some([year, month, day, hour, minute, second].map(i64::from));
        append_trace_input(
            s,
            "set_host_datetime",
            serde_json::json!({
                "year": year, "month": month, "day": day,
                "hour": hour, "minute": minute, "second": second,
            }),
        );
        Ok(())
    }

    /// 诊断：追踪某页（文件名含 page 子串）pc ∈ [from, to] 内执行的每条命令（出现在 [SCENE] command 事件里）。
    /// page 为空串则关闭。需要 scene log 已打开。
    pub fn set_command_trace(&mut self, page: &str, from: u32, to: u32) {
        crate::vm_project::set_command_trace(page.as_bytes(), from as usize, to as usize);
    }

    /// 调试用：把一个已存在的布尔/整数变量设成给定值（UTF-8 名字，内部转 CP932）。
    /// 用于跳过剧情限制（如序章禁用菜单的 `メニューコマンド使用許可`）来验证后续流程；变量不存在时报错，不新建。
    pub fn debug_set_var(&mut self, name: &str, value: i64) -> Result<(), String> {
        let s = self
            .session
            .as_mut()
            .ok_or_else(|| "session not started".to_string())?;
        let key = enc(name);
        let new = match s.rt.eval_context().get(&key) {
            Some(EvalValue::Bool(_)) => EvalValue::Bool(value != 0),
            Some(EvalValue::Int(_)) => EvalValue::Int(value),
            Some(_) => return Err(format!("{name}: only Bool/Int variables can be set")),
            None => return Err(format!("{name}: variable does not exist")),
        };
        s.rt.eval_context_mut().set(key, new);
        append_trace_input(
            s,
            "debug_set_var",
            serde_json::json!({ "name": name, "value": value }),
        );
        Ok(())
    }

    /// 诊断用：按名字（UTF-8，内部转成 CP932）导出一个变量当前的值，JSON；不存在返回 "undefined"。
    pub fn session_var(&self, name: &str) -> Result<String, String> {
        let s = self
            .session
            .as_ref()
            .ok_or_else(|| "session not started".to_string())?;
        match s.rt.eval_context().get(&enc(name)) {
            Some(v) => serde_json::to_string(&eval_to_json(v)).map_err(|e| e.to_string()),
            None => Ok("\"undefined\"".to_string()),
        }
    }

    /// 探针式无头运行，直到第一条含文字的 TextIns。返回 JSON 字符串。
    pub fn run_to_first_dialogue(
        &mut self,
        entry_path_cp932: &[u8],
        menu_choice: &str,
        max_steps: u32,
    ) -> Result<String, String> {
        let choice = enc(if menu_choice.is_empty() {
            "はじめから"
        } else {
            menu_choice
        });
        let max = max_steps as usize;
        let mut host: BTreeMap<Vec<u8>, EvalValue> = BTreeMap::new();
        let mut restarts = 0usize;
        let mut last: Option<Attempt> = None;

        for _ in 0..80 {
            let a = self.attempt(entry_path_cp932, &choice, max, &host)?;
            if let Some(shown) = &a.unknown_var {
                let name = self
                    .candidates
                    .iter()
                    .find(|c| String::from_utf8_lossy(c) == shown.as_str())
                    .cloned()
                    .unwrap_or_else(|| shown.as_bytes().to_vec());
                if !host.contains_key(&name) {
                    let v = host_default(&name);
                    host.insert(name, v);
                    restarts += 1;
                    continue;
                }
            }
            last = Some(a);
            break;
        }

        let a = match last {
            Some(a) => a,
            None => self.attempt(entry_path_cp932, &choice, max, &host)?,
        };
        let out = RunResult {
            end: a.end,
            steps: a.steps,
            restarts,
            host_vars: host.keys().map(|k| sj(k)).collect(),
            pages: a.pages,
            dialogue: a.dialogue,
        };
        serde_json::to_string(&out).map_err(|e| e.to_string())
    }
}

/// 标题菜单的两段式选择分派（与 tests/e2e_start_trace.rs 的 maybe_dispatch_menu_choice 同一套逻辑）。
/// 在 0087「■選択実行」PC 81 处调用：stage 0 触发 OnSelect(72) 回调，stage 1 触发 OnPlayEnd(43) 回调。
/// 菜单项来自已注入的 .lpm 菜单源文件；找不到菜单项/回调时返回 2（放弃分派，由调用方报告卡住）。
fn dispatch_title_menu(rt: &mut VmProjectRuntime, menu: &[u8], choice: &[u8], stage: u8) -> u8 {
    const PR_ONPLAYEND: u8 = 43;
    const PR_ONSELECT: u8 = 72;
    let picked = rt.eval_context().menu_items(menu).ok().and_then(|items| {
        items
            .iter()
            .position(|n| n.as_slice() == choice)
            .map(|i| (items[i].clone(), i))
    });
    let prop = if stage == 0 {
        PR_ONSELECT
    } else {
        PR_ONPLAYEND
    };
    match picked {
        Some((name, index)) => {
            let params = vec![EvalValue::String(name), EvalValue::Int(index as i64)];
            match rt.emit_event(menu, prop, params) {
                Ok(true) => stage + 1,
                Ok(false) => {
                    // 第 1 阶段（PR_ONPLAYEND）没有回调是正常的；第 0 阶段没有 PR_ONSELECT 就选不了。
                    if stage == 0 {
                        rt.report_block(format!("menu {} has no PR_ONSELECT callback", sj(menu)));
                    }
                    2
                }
                Err(e) => {
                    rt.report_block(format!(
                        "menu {} callback failed at stage {stage}: {e}",
                        sj(menu)
                    ));
                    2
                }
            }
        }
        None => {
            // 第 1 阶段菜单已被 PR_AUTOSCRAP 销毁是正常的；第 0 阶段选项不存在才是错误。
            if stage == 0 {
                rt.report_block(format!(
                    "choice {} is not an item of menu {}",
                    sj(choice),
                    sj(menu)
                ));
            }
            2
        }
    }
}

/// 解析宿主传来的显示模式表：`宽,高,位深,刷新率;宽,高,位深,刷新率;...`（空串 = 空表）。
pub(crate) fn parse_display_modes(spec: &str) -> Result<Vec<(i64, i64, i64, i64)>, String> {
    let mut out = Vec::new();
    for (i, item) in spec
        .split(';')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .enumerate()
    {
        let nums: Vec<&str> = item.split(',').map(str::trim).collect();
        if nums.len() != 4 {
            return Err(format!("display mode #{i} needs 4 numbers: {item}"));
        }
        let mut v = [0i64; 4];
        for (k, n) in nums.iter().enumerate() {
            v[k] = n
                .parse::<i64>()
                .map_err(|_| format!("display mode #{i}: not a number: {n}"))?;
        }
        out.push((v[0], v[1], v[2], v[3]));
    }
    Ok(out)
}

fn inspect_interactive_ui(rt: &VmProjectRuntime) -> (Vec<InputFieldInfo>, Vec<String>) {
    let ctx = rt.eval_context();
    let mut edits = Vec::new();
    let mut notified = Vec::new();

    let mut names: Vec<Vec<u8>> = ctx.objects().iter().cloned().collect();
    names.sort();

    for obj in names {
        if rt.is_timer_object(&obj) {
            continue;
        }

        let notify = match ctx.get_object_property_explicit(&obj, 33) {
            Some(EvalValue::String(s)) if !s.is_empty() => s,
            _ => continue,
        };

        let label = notify.rsplit(|&b| b == b':').next().unwrap_or(&[]);
        if label == enc("キー押下").as_slice() {
            let default_text = match ctx.get_object_property_explicit(&obj, 50) {
                Some(EvalValue::String(t)) => sj(t),
                _ => String::new(),
            };

            edits.push(InputFieldInfo {
                name: sj(&obj),
                default_text,
            });
        }

        notified.push((obj, notify));
    }

    // 目前只有输入页的 OK 命名规则经过真实 E2E 验证。
    // 不将消息框、菜单等其他带 PR_ONNOTIFY 的对象误报为按钮。
    let buttons = if edits.is_empty() {
        // 例外（证据：■ダイアログ表示 pc3 的 `While Exists(ダイアログ土台) DoEvent` 循环，
        // 按钮 ダイアログOK/ダイアログCANCEL 的 PR_ONNOTIFY 都是 メッセージダイアログ\ボタン押下.lsc）：
        // 回调属于「メッセージダイアログ」页族的对象才是确认框按钮。
        let dialog_dir = enc("メッセージダイアログ\\");
        notified
            .iter()
            .filter(|(_, target)| {
                target
                    .windows(dialog_dir.len())
                    .any(|w| w == dialog_dir.as_slice())
            })
            .map(|(name, _)| sj(name))
            .collect()
    } else {
        notified
            .iter()
            .filter(|(name, _)| name.ends_with(b"OK"))
            .map(|(name, _)| sj(name))
            .collect()
    };

    (edits, buttons)
}

fn trigger_button(rt: &mut VmProjectRuntime, btn_name: &[u8]) -> Result<(), String> {
    const PR_ONNOTIFY: u8 = 33;
    if rt.emit_event(btn_name, PR_ONNOTIFY, Vec::new())? {
        Ok(())
    } else {
        Err(format!("button {} has no PR_ONNOTIFY", sj(btn_name)))
    }
}

fn set_msg_end(rt: &mut VmProjectRuntime, msg_end_var: &[u8]) {
    let v = match rt.eval_context().get(msg_end_var) {
        Some(EvalValue::Bool(_)) => EvalValue::Bool(true),
        _ => EvalValue::Int(1),
    };
    rt.eval_context_mut().set(msg_end_var.to_vec(), v);
}

fn convert_scene_event(rt: &VmProjectRuntime, ev: SceneEvent) -> JsSceneEvent {
    match ev {
        SceneEvent::ObjectCreate {
            page,
            pc,
            stack,
            command,
            name,
            props,
        } => {
            let mut map = BTreeMap::new();
            for (id, v) in props {
                let k = prop_name(id)
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| format!("0x{:02X}", id));
                map.insert(k, eval_to_json(&v));
            }
            JsSceneEvent::ObjectCreate {
                page: page_label(rt, page),
                pc,
                stack: stack
                    .iter()
                    .map(|(p, r)| format!("{}@{}", page_label(rt, *p), r))
                    .collect(),
                command,
                name: sj(&name),
                props: map,
            }
        }
        SceneEvent::SetProp {
            name,
            property,
            value,
            created,
        } => JsSceneEvent::SetProp {
            name: sj(&name),
            prop_id: property,
            prop: prop_name(property)
                .map(|n| n.to_string())
                .unwrap_or_else(|| format!("0x{:02X}", property)),
            value: eval_to_json(&value),
            created,
        },
        SceneEvent::ObjectDelete { name, pc, stack } => JsSceneEvent::ObjectDelete {
            name: sj(&name),
            pc,
            stack: stack
                .iter()
                .map(|(p, r)| format!("{}@{}", page_label(rt, *p), r))
                .collect(),
        },
        SceneEvent::Command { page, pc, command } => JsSceneEvent::Command {
            page: page_label(rt, page),
            pc,
            command,
        },
    }
}

impl LmVm {
    fn build_runtime(&self, entry: &[u8]) -> Result<VmProjectRuntime, String> {
        let mut scripts = Vec::with_capacity(self.files.len());
        for (p, b, d) in &self.files {
            let script = LsbScript::parse(d).map_err(|e| format!("parse {}: {}", sj(p), e))?;
            scripts.push((p.clone(), b.clone(), script));
        }
        let project = VmProject::from_scripts_with_basenames(scripts).map_err(|e| e.to_string())?;
        VmProjectRuntime::new(project, entry).map_err(|e| e.to_string())
    }

    fn attempt(
        &self,
        entry: &[u8],
        choice: &[u8],
        max: usize,
        host: &BTreeMap<Vec<u8>, EvalValue>,
    ) -> Result<Attempt, String> {
        set_host_stub(true);
        set_scene_log(false);
        let _ = (
            drain_text_log(),
            drain_scene_log(),
            drain_host_calls(),
            drain_missing_props(),
            drain_missing_set_targets(),
        );

        let mut rt = self.build_runtime(entry)?;
        for (k, v) in host {
            rt.eval_context_mut().set(k.clone(), v.clone());
        }

        // 0001 标题页（basename 0000003A.lsb）：PC 44 读取「選択値」前注入菜单选择。
        let title = rt
            .project()
            .pages()
            .iter()
            .position(|p| p.basename.as_slice() == &b"0000003A.lsb"[..]);
        let menu_var = enc("選択値");
        // 标题菜单的选择：0087「■選択実行」PC 81 处，两段式分派（先 OnSelect 回调，再 OnPlayEnd 回调），
        // 回调目标从菜单对象的属性里取，菜单项来自已注入的 .lpm 菜单源文件（EvalContext::menu_items）。
        // 与 tests/e2e_start_trace.rs 的 maybe_dispatch_menu_choice 同一套逻辑；旧的「選択値」注入保留作兜底。
        let select_exec = rt
            .project()
            .pages()
            .iter()
            .position(|p| p.basename.as_slice() == enc("■選択実行.lsb").as_slice());
        let title_menu = enc("選択メニュー");
        let mut menu_stage = 0u8;
        let msg_end = enc("__メッセージ終了");

        let mut pages: Vec<String> = Vec::new();
        let mut last_page = usize::MAX;
        let mut dialogue = None;
        let mut unknown_var = None;
        let mut end = "max_steps".to_string();
        let mut steps = 0usize;

        let mut pc_visits: BTreeMap<(String, usize), usize> = BTreeMap::new();
        let mut recent_trace: std::collections::VecDeque<String> =
            std::collections::VecDeque::new();

        for i in 0..max {
            let page = rt.current_page_index().unwrap_or(usize::MAX);
            let pc = rt.pc().map(|p| p.0).unwrap_or(usize::MAX);
            if page != last_page {
                last_page = page;
                if pages.len() < 400 {
                    pages.push(page_label(&rt, page));
                }
            }
            if Some(page) == title && pc == 44 {
                rt.eval_context_mut()
                    .set(menu_var.clone(), EvalValue::String(choice.to_vec()));
            }

            if menu_stage < 2 && Some(page) == select_exec && pc == 81 {
                menu_stage = dispatch_title_menu(&mut rt, &title_menu, choice, menu_stage);
            }

            let page_name = page_label(&rt, page);

            *pc_visits.entry((page_name.clone(), pc)).or_insert(0) += 1;

            let out = rt.step();
            steps = i + 1;

            if recent_trace.len() >= 30 {
                recent_trace.pop_front();
            }

            recent_trace.push_back(format!("#{:05} {}@{} => {:?}", i, page_name, pc, out));

            match out {
                ProjectStepOutcome::Blocked { reason } => {
                    unknown_var = reason
                        .split("unknown variable: ")
                        .nth(1)
                        .map(|s| s.trim().to_string());
                    end = format!("blocked: {}", reason);
                    break;
                }
                ProjectStepOutcome::Waiting { deadline_ms, .. } => {
                    // u64::MAX is the no-timeout sentinel, not a clock target.
                    // Never saturate now_ms: later finite Flip/Motion deadlines
                    // would then become unadvanceable.
                    let now_ms = rt.now_ms();
                    if deadline_ms == u64::MAX || now_ms == u64::MAX {
                        end = if now_ms == u64::MAX {
                            "clock_saturated".to_string()
                        } else {
                            "waiting_condition".to_string()
                        };
                        break;
                    }
                    let dt = deadline_ms.saturating_sub(now_ms);
                    rt.advance_time(dt);
                }
                ProjectStepOutcome::Halted | ProjectStepOutcome::HaltedByExit { .. } => {
                    end = "halted".to_string();
                    break;
                }
                ProjectStepOutcome::Executed { command_type, .. } => {
                    let n = format!("{:?}", command_type);
                    if matches!(n.as_str(), "DoEvent" | "IFDEF" | "IFNDEF" | "ENDIF") {
                        end = format!("stub:{}", n);
                        break;
                    }
                }
                _ => {}
            }

            for rec in drain_text_log() {
                if !rec.chars.is_empty() && dialogue.is_none() {
                    dialogue = Some(Dialogue {
                        page: page_label(&rt, rec.page),
                        pc: rec.pc,
                        step: i,
                        text: decode_chars(&rec.chars),
                    });
                }
                // 无头策略（假设）：MESEND 到达即视为消息结束。
                if rec.events.iter().any(|e| e.ends_with(b"MESEND")) {
                    set_msg_end(&mut rt, &msg_end);
                }
            }
            if dialogue.is_some() {
                end = "dialogue".to_string();
                break;
            }
        }

        eprintln!("========== DB TRACE SUMMARY ==========");
        eprintln!("end={} steps={} pages={}", end, steps, pages.len());

        eprintln!(
            "LAST POSITION: {}@{}",
            page_label(&rt, rt.current_page_index().unwrap_or(usize::MAX)),
            rt.pc().map(|p| p.0).unwrap_or(usize::MAX)
        );

        let mut hot: Vec<_> = pc_visits.iter().collect();
        hot.sort_by(|a, b| b.1.cmp(a.1));

        eprintln!("========== TOP 15 PAGE/PC ==========");
        for ((page, pc), count) in hot.iter().take(15) {
            eprintln!("{}@{} visits={}", page, pc, count);
        }

        eprintln!("========== RECENT 30 ==========");
        for line in &recent_trace {
            eprintln!("{}", line);
        }

        Ok(Attempt {
            end,
            steps,
            pages,
            dialogue,
            unknown_var,
        })
    }
}

#[cfg(test)]
mod add_file_tests {
    use super::*;

    #[test]
    fn add_file_utf8_is_visible_under_the_script_cp932_backslash_path() {
        let mut vm = LmVm::new();
        vm.add_file_utf8("グラフィック/タイトル/ボタン.lpm", b"<x/>");
        let script_path = enc("グラフィック\\タイトル\\ボタン.lpm");
        assert!(crate::memory_db::file_exists(&script_path));
        assert_eq!(
            crate::memory_db::get_file(&script_path),
            Some(b"<x/>".to_vec())
        );
    }
}

#[cfg(test)]
mod display_mode_tests {
    use super::parse_display_modes;

    #[test]
    fn parses_display_mode_table() {
        assert_eq!(
            parse_display_modes("640,480,32,60; 800,600,16,0;").unwrap(),
            vec![(640, 480, 32, 60), (800, 600, 16, 0)]
        );
        assert!(parse_display_modes("").unwrap().is_empty());
        assert!(parse_display_modes("640,480,32").is_err());
        assert!(parse_display_modes("a,b,c,d").is_err());
    }
}
