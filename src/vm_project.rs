use crate::lsb::{CommandFieldValue, CommandType, LiveParser, LsbScript, OpeDataType, ParamValue};
use crate::vm_eval::FileDialogRequest;
use crate::vm_eval::{
    evaluate, EvalContext, EvalContinuation, EvalProgress, EvalValue, LiveEvaluator,
    SaveScreenRequest,
};

use crate::vm_ir::{VmIrError, VmPc, VmProgram};

use std::collections::HashMap;
use std::fmt;

/// 一个完整页面及其 VM 程序。
#[derive(Debug, Clone)]
pub struct VmPage {
    /// VFF 中的原始完整页面路径，使用 CP932 编码。
    pub path: Vec<u8>,

    /// 从 VFF Unicode 路径提取 basename 后，再编码为 CP932。
    /// 不允许从 path 的 CP932 字节中自行截取。
    pub basename: Vec<u8>,

    /// LSB 原始组件属性位图，按 command type 索引。
    pub command_params: Vec<Vec<bool>>,

    pub program: VmProgram,
}

impl VmPage {
    pub fn find_label(&self, name: &[u8]) -> Option<usize> {
        for pc in 0..self.program.instruction_count() {
            if let Some(inst) = self.program.instruction(VmPc(pc)) {
                if inst.header.command_type == CommandType::Label {
                    for f in &inst.fields {
                        if f.name == "Name" {
                            if let CommandFieldValue::Bytes(n) = &f.value {
                                if n == name {
                                    return Some(pc);
                                }
                            }
                        }
                    }
                }
            }
        }
        None
    }
}

/// 多脚本项目。
///
/// page_index 使用完整 CP932 路径作为 key。
/// 不使用 basename 回退，避免同名页面跳错。
#[derive(Debug, Clone)]
pub struct VmProject {
    pages: Vec<VmPage>,
    page_index: HashMap<Vec<u8>, usize>,
}

impl VmProject {
    /// 兼容入口：适用于 path 本身就是 basename 的平面项目。
    ///
    /// 有目录层级的 VFF 项目应使用 from_scripts_with_basenames，
    /// 显式传入从原始 Unicode 路径提取的 basename。
    pub fn from_scripts(scripts: Vec<(Vec<u8>, LsbScript)>) -> Result<Self, VmProjectError> {
        let scripts = scripts
            .into_iter()
            .map(|(path, script)| (path.clone(), path, script))
            .collect();

        Self::from_scripts_with_basenames(scripts)
    }

    /// 从多个已解析的 LSB 脚本构建项目。
    ///
    /// 每项为：
    /// (完整 VFF 路径 CP932 bytes, basename CP932 bytes, LsbScript)
    pub fn from_scripts_with_basenames(
        scripts: Vec<(Vec<u8>, Vec<u8>, LsbScript)>,
    ) -> Result<Self, VmProjectError> {
        let mut pages = Vec::with_capacity(scripts.len());
        let mut page_index = HashMap::with_capacity(scripts.len());

        for (path, basename, script) in scripts {
            if path.is_empty() {
                return Err(VmProjectError("empty page path".to_string()));
            }

            if basename.is_empty() {
                return Err(VmProjectError(format!(
                    "empty page basename: {}",
                    hex_bytes(&path)
                )));
            }

            if page_index.contains_key(&path) {
                return Err(VmProjectError(format!(
                    "duplicate page path: {}",
                    hex_bytes(&path)
                )));
            }

            let commands = script.parse_commands().map_err(|e| {
                VmProjectError(format!(
                    "failed to parse commands for {}: {}",
                    hex_bytes(&path),
                    e
                ))
            })?;

            let program = VmProgram::from_commands(script.version, script.flags, &commands)
                .map_err(|e| {
                    VmProjectError(format!(
                        "failed to build VM IR for {}: {}",
                        hex_bytes(&path),
                        e
                    ))
                })?;

            let index = pages.len();
            page_index.insert(path.clone(), index);

            pages.push(VmPage {
                path,
                basename,
                command_params: script.command_params.clone(),
                program,
            });
        }

        Ok(Self { pages, page_index })
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn page(&self, index: usize) -> Option<&VmPage> {
        self.pages.get(index)
    }

    pub fn find_page(&self, path: &[u8]) -> Option<usize> {
        self.page_index.get(path).copied()
    }

    /// 按 LiveMaker Jump 的 Page 字段解析目标。
    ///
    /// 解析优先级：
    /// 1. Page 等于当前页面 basename：本地跳转。
    /// 2. Page 等于项目完整路径：精确路径匹配。
    /// 3. Page 等于某个 basename：仅在候选唯一时匹配。
    ///
    /// 不在 CP932 字节中拆分路径，避免 Shift-JIS 尾字节误判。
    pub fn resolve_jump_target(&self, current_page: usize, target: &[u8]) -> Result<usize, String> {
        let current = self
            .pages
            .get(current_page)
            .ok_or_else(|| format!("current page index out of range: {}", current_page))?;

        // LiveMaker 本地 Jump 使用当前页面名。
        if current.basename == target {
            return Ok(current_page);
        }

        // 完整 VFF 路径精确匹配。
        if let Some(index) = self.find_page(target) {
            return Ok(index);
        }

        // Page 只有 basename 时，必须保证唯一。
        let candidates: Vec<usize> = self
            .pages
            .iter()
            .enumerate()
            .filter_map(|(index, page)| {
                if page.basename == target {
                    Some(index)
                } else {
                    None
                }
            })
            .collect();

        match candidates.as_slice() {
            [only] => Ok(*only),
            [] => Err(format!("Jump target not found: {}", hex_bytes(target))),
            many => {
                let paths = many
                    .iter()
                    .map(|index| hex_bytes(&self.pages[*index].path))
                    .collect::<Vec<_>>()
                    .join(", ");

                Err(format!(
                    "ambiguous Jump basename {}: candidates [{}]",
                    hex_bytes(target),
                    paths
                ))
            }
        }
    }

    pub fn pages(&self) -> &[VmPage] {
        &self.pages
    }
}

#[derive(Debug, Clone)]
pub struct VmProjectError(pub String);

impl fmt::Display for VmProjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "VM project error: {}", self.0)
    }
}

impl std::error::Error for VmProjectError {}

impl From<VmIrError> for VmProjectError {
    fn from(value: VmIrError) -> Self {
        Self(value.to_string())
    }
}

/// Timer 命令的属性（由位图确认：PR_DELAY=26 间隔 ms、PR_PAUSED=27、PR_ONNOTIFY=33 回调目标、PR_AUTOSCRAP=71）。
/// 推断语义：PAUSED 为真时不计时（恢复后从恢复时刻重新计时）；AUTOSCRAP 为真时只触发一次，回调返回后销毁对象；
/// 其余为周期触发。证据：総プレイ時間カウント(1000ms)的回调只做 +1 然后 Exit，没有重新发 Timer，必须是周期；
/// 選択用カウントダウン 是语料里唯一 AUTOSCRAP=1 的，倒计时只需触发一次。
const TIMER_PR_DELAY: u8 = 26;
const TIMER_PR_PAUSED: u8 = 27;
const TIMER_PR_ONNOTIFY: u8 = 33;
const TIMER_PR_AUTOSCRAP: u8 = 71;

#[derive(Debug, Clone, Default)]
struct CinemaTask {
    source: Vec<u8>,
    elapsed_ms: u64,
    done: bool,
}

#[derive(Debug, Clone)]
struct TimerState {
    armed_at_ms: u64,
}

#[derive(Debug, Clone)]
struct TimerFire {
    name: Vec<u8>,
    /// 回调属性：定时器 PR_ONNOTIFY，动画 PR_ONPLAYEND。
    property: u8,
    auto_scrap: bool,
}

/// 是否为携带组件属性位图的创建命令。
fn is_component_creation_command(command_type: &CommandType) -> bool {
    matches!(
        command_type,
        CommandType::BoxNew
            | CommandType::ImgNew
            | CommandType::MesNew
            | CommandType::Timer
            | CommandType::Movie
            | CommandType::Cinema
            | CommandType::Caption
            | CommandType::Menu
            | CommandType::Button
            | CommandType::ParticleNew
            | CommandType::FireNew
            | CommandType::Sound
            | CommandType::EditNew
            | CommandType::MemoNew
            | CommandType::MapImgNew
            | CommandType::WaveNew
            | CommandType::TileNew
            | CommandType::SliderNew
            | CommandType::ScrollbarNew
            | CommandType::GaugeNew
            | CommandType::CGCaption
            | CommandType::PrevMenuNew
    )
}

/// 项目 Runtime 状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectVmStatus {
    Ready,
    Running,
    Waiting,
    Blocked,
    Halted,
}

/// Jump Calc 的第一版识别结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JumpCondition {
    False,
    True,
    Unsupported,
}

/// 一层普通脚本调用。
///
/// Params 保留原始 LiveParser，不在当前阶段求值。
/// Result 只保存目标变量名，尚未执行变量回写。
#[derive(Debug, Clone)]
pub struct VmCallFrame {
    pub caller_page: usize,
    pub return_pc: VmPc,

    /// 调用者指定的返回值目标变量；空字符串表示不接收返回值。
    pub result: Vec<u8>,

    /// 原始参数表达式，保留供诊断和调试。
    pub params: Vec<LiveParser>,

    /// 在调用者上下文中求值后的参数。
    pub param_values: Vec<EvalValue>,

    /// 调用前的特殊变量快照，用于嵌套调用恢复。
    pub previous_param_str: Option<EvalValue>,
    pub previous_param_count: Option<EvalValue>,
    pub previous_result: Option<EvalValue>,
}

/// 项目 Runtime 的单步结果。
#[derive(Debug, Clone, PartialEq)]
pub enum ProjectStepOutcome {
    SaveScreenRequested {
        request: SaveScreenRequest,
    },
    FileDialogRequested {
        request: FileDialogRequest,
    },
    Executed {
        page: usize,
        pc: VmPc,
        command_type: CommandType,
    },

    JumpedLocal {
        page: usize,
        from: VmPc,
        to: VmPc,
    },

    JumpedPage {
        from_page: usize,
        from: VmPc,
        to_page: usize,
        target: VmPc,
    },

    CallEntered {
        from_page: usize,
        from: VmPc,
        to_page: usize,
        target: VmPc,
    },

    Returned {
        from_page: usize,
        from: VmPc,
        to_page: usize,
        target: VmPc,
    },

    HaltedByExit {
        page: usize,
        pc: VmPc,
    },

    Waiting {
        page: usize,
        pc: VmPc,
        deadline_ms: u64,
        stop_event: bool,
    },

    Blocked {
        reason: String,
    },

    Halted,
}

/// 批量执行报告。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRunReport {
    pub executed: usize,
    pub status: ProjectVmStatus,
    pub page: Option<usize>,
    pub next_pc: Option<VmPc>,
    pub blocked_reason: Option<String>,
}

/// 尚未完成的 PropMotion 任务。
///
/// 每次 advance_time 按已用时间对数值属性做连续插值，到期提交精确终值。
/// 进度用累计 elapsed_ms 而不是绝对到期时间，这样暂停/恢复只需要停止/继续累计。
#[derive(Debug, Clone)]
struct MotionTask {
    name: Vec<u8>,
    object_name: Vec<u8>,
    property: u8,
    target_value: EvalValue,
    /// 任务创建时属性的显式值；属性从未设置时为 None（此时不插值，只在到期提交终值）。
    start_value: Option<EvalValue>,
    duration_ms: u64,
    elapsed_ms: u64,
    move_type: i64,
    paused: bool,
}

/// PropMotion 审计计数（语料里应当为 0 的项一旦非 0，说明出现了未验证的语义）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MotionStats {
    /// MoveType 不是 0/1/2 的次数（按线性处理）。
    pub unknown_move_types: u64,
    /// 创建任务时属性没有显式初值，因而不插值的次数。
    pub no_start_value: u64,
    /// 以 Paused != 0 创建的任务数（语料中恒为 0）。
    pub created_paused: u64,
    /// 目标/起点不是数值，因而只在到期提交的次数。
    pub non_numeric: u64,
}

/// MoveType 缓动曲线。0=线性，1=加速（ease-in），2=减速（ease-out）。
/// 推断依据（无官方文档）：语料里伤害数字上飘、缩略图放大用 2（先快后慢），缩回用 1。
/// 其它取值按线性并计入审计。曲线集中在这一处，方便按证据修改。
fn motion_ease(move_type: i64, t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    match move_type {
        1 => t * t,
        2 => 1.0 - (1.0 - t) * (1.0 - t),
        _ => t,
    }
}

/// 数值属性的插值。Int 目标按“起点 + 截断(差值×进度)”量化（整数步进，到期恰为终值）；
/// Float 目标保持浮点；非数值返回 None（保持起点，到期才提交）。
fn motion_value(
    start: &EvalValue,
    target: &EvalValue,
    move_type: i64,
    elapsed: u64,
    duration: u64,
) -> Option<EvalValue> {
    fn num(v: &EvalValue) -> Option<(f64, Option<i64>)> {
        match v {
            EvalValue::Int(i) => Some((*i as f64, Some(*i))),
            EvalValue::Bool(b) => Some((*b as i64 as f64, Some(*b as i64))),
            EvalValue::Float(f) => Some((*f, None)),
            _ => None,
        }
    }
    if duration == 0 {
        return Some(target.clone());
    }
    let e = motion_ease(move_type, elapsed as f64 / duration as f64);
    let (sf, si) = num(start)?;
    let (tf, ti) = num(target)?;
    match (&target, si, ti) {
        (EvalValue::Float(_), _, _) => Some(EvalValue::Float(sf + (tf - sf) * e)),
        (_, Some(s), Some(t)) => Some(EvalValue::Int(s + (((t - s) as f64) * e).trunc() as i64)),
        _ => Some(EvalValue::Int((sf + (tf - sf) * e).round() as i64)),
    }
}

/// 尚未完成的 Wait。Calc、Time 和 StopEvent 在 begin 阶段求值/捕获；
/// Calc 在每个 VM tick 重新求值，正 Time 首 tick 跳过一次后按 tick 间 dt 倒计时。
#[derive(Debug, Clone)]
struct PendingWait {
    page: usize,
    pc: VmPc,
    calc: Option<LiveParser>,
    /// 只有正 Time 才启用超时；0/负值表示无限等待 Calc 变假。
    has_timeout: bool,
    remaining_ms: u64,
    skip_ticks: u32,
    last_tick_ms: u64,
    stop_event: bool,
}

impl PendingWait {
    fn deadline_ms(&self) -> u64 {
        if !self.has_timeout {
            u64::MAX
        } else {
            self.last_tick_ms.saturating_add(self.remaining_ms)
        }
    }
}

/// 尚未完成的 Flip。只建模屏幕/对象树状态和虚拟时间；wipe 像素渲染属于后续宿主工作项。
#[derive(Debug, Clone)]
struct PendingFlip {
    page: usize,
    pc: VmPc,
    from_screen: u8,
    wipe: i64,
    duration_ms: u64,
    elapsed_ms: u64,
    reverse: bool,
    delete_outgoing: bool,
    params: [i64; 2],
    source: Vec<u8>,
    stop_event: bool,
}

/// 单步 Trace 快照。`frame` 是 VM step 序号，不冒充渲染器的显示帧号。
/// 当前 Runtime 的事件队列只有 TimerFire；后续统一事件队列接入时扩展 event_queue。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeTraceFrame {
    pub frame: u64,
    pub time_ms: u64,
    pub page: usize,
    pub pc: usize,
    pub next_page: Option<usize>,
    pub next_pc: Option<usize>,
    pub total_executed: u64,
    pub call_stack_depth: usize,
    pub primary_screen: u8,
    pub back_screen: u8,
    pub pending_type: String,
    pub pending_deadline_ms: Option<u64>,
    pub pending_stop_event: Option<bool>,
    pub pending_recheck: Option<bool>,
    pub suspended_wait_deadline_ms: Option<u64>,
    pub suspended_wait_stop_event: Option<bool>,
    pub suspended_wait_recheck: Option<bool>,
    pub flip_from_screen: Option<u8>,
    pub flip_wipe: Option<i64>,
    pub flip_elapsed_ms: Option<u64>,
    pub flip_duration_ms: Option<u64>,
    pub flip_reverse: Option<bool>,
    pub suspended_flip_from_screen: Option<u8>,
    pub suspended_flip_elapsed_ms: Option<u64>,
    pub suspended_flip_stop_event: Option<bool>,
    pub suspended_flip_count: usize,
    pub event_queue: Vec<(Vec<u8>, bool)>,
    pub object_count: usize,
    pub object_hash: u64,
    pub variable_hash: u64,
    pub outcome: String,
}

const TRACE_HASH_OFFSET: u64 = 0xcbf29ce484222325;
const TRACE_HASH_PRIME: u64 = 0x100000001b3;

fn trace_hash_raw(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= *byte as u64;
        *hash = hash.wrapping_mul(TRACE_HASH_PRIME);
    }
}

fn trace_hash_len(hash: &mut u64, len: usize) {
    trace_hash_raw(hash, &(len as u64).to_le_bytes());
}

fn trace_hash_bytes(hash: &mut u64, bytes: &[u8]) {
    trace_hash_len(hash, bytes.len());
    trace_hash_raw(hash, bytes);
}

fn trace_hash_value(hash: &mut u64, value: &EvalValue) {
    match value {
        EvalValue::Null => trace_hash_raw(hash, &[0]),
        EvalValue::Bool(value) => trace_hash_raw(hash, &[1, u8::from(*value)]),
        EvalValue::Int(value) => {
            trace_hash_raw(hash, &[2]);
            trace_hash_raw(hash, &value.to_le_bytes());
        }
        EvalValue::Float(value) => {
            trace_hash_raw(hash, &[3]);
            trace_hash_raw(hash, &value.to_bits().to_le_bytes());
        }
        EvalValue::String(value) => {
            trace_hash_raw(hash, &[4]);
            trace_hash_bytes(hash, value);
        }
        EvalValue::Array(values) => {
            trace_hash_raw(hash, &[5]);
            trace_hash_len(hash, values.len());
            for value in values {
                trace_hash_value(hash, value);
            }
        }
        EvalValue::Float80(value) => {
            trace_hash_raw(hash, &[6]);
            trace_hash_raw(hash, value);
        }
    }
}

/// 返回稳定的对象与变量摘要；显式属性也参与对象哈希，避免只比较对象数量。
fn trace_state_hashes(context: &EvalContext) -> (usize, u64, u64) {
    let mut object_names: Vec<&Vec<u8>> = context.objects().iter().collect();
    object_names.sort();

    let mut object_hash = TRACE_HASH_OFFSET;
    for name in &object_names {
        trace_hash_bytes(&mut object_hash, name);
        // 对象树是 Flip/Cabinet 的真实状态，不一定写入显式 PR_PARENT 字段。
        if let Ok(parent) = context.object_parent_name(name) {
            trace_hash_bytes(&mut object_hash, &parent);
        }
        for property in 0u8..=0xAD {
            if let Some(value) = context.get_object_property_explicit(name, property) {
                trace_hash_raw(&mut object_hash, &[property]);
                trace_hash_value(&mut object_hash, value);
            }
        }
    }

    let mut variables: Vec<(&Vec<u8>, &EvalValue)> = context.variables().iter().collect();
    variables.sort_by(|a, b| a.0.cmp(b.0));

    let mut variable_hash = TRACE_HASH_OFFSET;
    for (name, value) in variables {
        trace_hash_bytes(&mut variable_hash, name);
        trace_hash_value(&mut variable_hash, value);
    }

    (object_names.len(), object_hash, variable_hash)
}

/// 条件里 `Exists("常量名")` 查询的对象名。只认 `To() Str:常量 -> 临时变量` + `Func(Exists) Var:临时变量` 这种写法。
fn exists_targets(calc: &LiveParser) -> Vec<Vec<u8>> {
    const FUNC_EXISTS: u8 = 0x13;
    const PARAM_STR: u8 = 4;
    let mut constants: HashMap<Vec<u8>, Vec<u8>> = HashMap::new();
    let mut targets = Vec::new();
    for entry in &calc.entries {
        if entry.func.is_none()
            && entry.type_id == OpeDataType::To as u8
            && entry.operands.len() == 1
            && entry.operands[0].type_id == PARAM_STR
        {
            if let ParamValue::StringBytes(text) = &entry.operands[0].value {
                constants.insert(entry.name.clone(), text.clone());
            }
        }
        if entry.func == Some(FUNC_EXISTS) {
            if let Some(ParamValue::StringBytes(var)) = entry.operands.first().map(|p| &p.value) {
                if let Some(name) = constants.get(var) {
                    targets.push(name.clone());
                }
            }
        }
    }
    targets
}

/// Scope=2 遮蔽变量的恢复点：调用深度、名称、旧值、旧声明类型。
type LocalShadow = (usize, Vec<u8>, Option<EvalValue>, Option<u8>);

/// 一个游戏运行点的可恢复状态。
/// 不包含静态 VmProject、存档槽容器或宿主资源文件，避免递归快照和资源回滚。
#[derive(Debug, Clone)]
pub struct RuntimeSnapshot {
    project_identity: Vec<(Vec<u8>, Vec<u8>, u32, u8, usize)>,
    current_page: usize,
    pc: VmPc,
    status: ProjectVmStatus,
    total_executed: u64,
    blocked_reason: Option<String>,
    call_stack: Vec<VmCallFrame>,
    eval_context: EvalContext,
    cabinets: crate::cabinet::CabinetStore,
    now_ms: u64,
    motion_name_collisions: u64,
    motion_stats: MotionStats,
    local_shadows: Vec<LocalShadow>,
    timers: std::collections::BTreeMap<Vec<u8>, TimerState>,
    cinema_tasks: std::collections::BTreeMap<Vec<u8>, CinemaTask>,
    timer_fire_queue: std::collections::VecDeque<TimerFire>,
    timers_enabled: bool,
    timer_fires: u64,
    active_timer_depth: usize,
    active_timer_scrap: Option<Vec<u8>>,
    suspended_wait: Option<PendingWait>,
    active_timer_sender: Option<Option<EvalValue>>,
    scrap_on_return: Vec<(usize, Vec<u8>)>,
    /// 事件回调开始前的 @Sender，按调用深度记账；回调返回（调用栈变浅）时还原。None = 原来没有 @Sender。
    sender_restore: Vec<(usize, Option<EvalValue>)>,
    resume_waits: Vec<(usize, PendingWait)>,
    motion_tasks: HashMap<Vec<u8>, MotionTask>,
    pending_wait: Option<PendingWait>,
    pending_flip: Option<PendingFlip>,
    resume_flips: Vec<(usize, PendingFlip)>,
    database: crate::memory_db::RuntimeDbSnapshot,
    random_state: u64,
}

/// 一个 GameSave 槽位。槽位容器不属于 RuntimeSnapshot，读档不会递归回滚槽位。
#[derive(Debug, Clone)]
struct GameSaveSlot {
    snapshot: RuntimeSnapshot,
    caption: Vec<u8>,
}

/// 多页面 VM Runtime。
#[derive(Debug, Clone)]
pub struct VmProjectRuntime {
    project: VmProject,
    current_page: usize,
    pc: VmPc,
    status: ProjectVmStatus,
    total_executed: u64,
    blocked_reason: Option<String>,
    call_stack: Vec<VmCallFrame>,
    eval_context: EvalContext,
    cabinets: crate::cabinet::CabinetStore,
    now_ms: u64,
    motion_name_collisions: u64,
    motion_stats: MotionStats,
    /// Scope=2 局部变量的遮蔽记录，帧返回时同时恢复旧值和声明类型。
    local_shadows: Vec<LocalShadow>,
    /// Timer 命令创建的定时器调度状态（对象本身及其属性仍是普通对象）。
    timers: std::collections::BTreeMap<Vec<u8>, TimerState>,
    cinema_tasks: std::collections::BTreeMap<Vec<u8>, CinemaTask>,
    timer_fire_queue: std::collections::VecDeque<TimerFire>,
    timers_enabled: bool,
    timer_fires: u64,
    /// 上一个定时器回调结束时的 total_executed（间隔闸用）。
    timer_gap_mark: Option<u64>,
    /// 正在执行的定时器回调：调用栈深度（0 = 没有）；AUTOSCRAP 对象在回调返回后销毁。
    active_timer_depth: usize,
    active_timer_scrap: Option<Vec<u8>>,
    /// 在 Waiting 期间触发回调时挂起的等待（回调返回后恢复，截止时间不变）。
    suspended_wait: Option<PendingWait>,
    /// 定时器回调开始前的 @Sender（回调返回后还原；Some(None) 表示原来没有）。
    active_timer_sender: Option<Option<EvalValue>>,
    /// PR_AUTOSCRAP 为真的对象：事件回调返回（调用栈降到该深度以下）后销毁。(栈深度, 对象名)
    scrap_on_return: Vec<(usize, Vec<u8>)>,
    /// 事件回调开始前的 @Sender，按调用深度记账；回调返回（调用栈变浅）时还原。None = 原来没有 @Sender。
    sender_restore: Vec<(usize, Option<EvalValue>)>,
    /// 在 Waiting 期间触发了事件回调：(回调压栈后的调用栈深度, 被挂起的等待)。回调返回后恢复。
    resume_waits: Vec<(usize, PendingWait)>,
    motion_tasks: HashMap<Vec<u8>, MotionTask>,
    pending_wait: Option<PendingWait>,
    pending_flip: Option<PendingFlip>,
    /// 脚本执行过 Terminate：引擎已请求关闭（原版 0x19DBA8 投递 WM_CLOSE）。
    terminated: bool,
    /// LPB `exit_lsb`（由宿主配置）。Terminate 后先跑它再停机。
    exit_page: Option<usize>,
    /// 正在跑退出图：不再派发事件，图内再遇 Terminate 直接结束。
    closing: bool,
    /// Flip 期间触发事件回调时暂存，回调返回后恢复原 Flip。
    resume_flips: Vec<(usize, PendingFlip)>,
    save_screen_continuation: Option<EvalContinuation>,
    pending_save_screen: Option<SaveScreenRequest>,
    file_dialog_continuation: Option<EvalContinuation>,
    pending_file_dialog: Option<FileDialogRequest>,
    /// Some(None) 表示已完成并取消；Some(Some(path)) 表示选择成功。
    file_dialog_response: Option<Option<Vec<u8>>>,

    /// 当前 Runtime 自己持有的游戏存档，不参与 RuntimeSnapshot。
    save_slots: std::collections::BTreeMap<i64, GameSaveSlot>,
    /// 成功执行 GameLoad 时递增，供 WASM Session 清理宿主临时等待状态。
    load_generation: u64,
    /// 可选的单步 Trace；关闭时不计算变量/对象摘要。
    trace_enabled: bool,
    trace_frame: u64,
    trace_frames: Vec<RuntimeTraceFrame>,
}

/// 两个定时器回调之间，主流程至少执行的命令数。
const TIMER_MAIN_GAP: u64 = 256;

impl ProjectStepOutcome {
    /// 正常推进的结局（不是等待/阻塞/暂停）。step() 在 Call/Return/Jump 上返回的也是这些，不是 Executed。
    pub fn is_progress(&self) -> bool {
        matches!(
            self,
            ProjectStepOutcome::Executed { .. }
                | ProjectStepOutcome::JumpedLocal { .. }
                | ProjectStepOutcome::JumpedPage { .. }
                | ProjectStepOutcome::CallEntered { .. }
                | ProjectStepOutcome::Returned { .. }
        )
    }
}

/// run_timer_callbacks 的结果。
#[derive(Debug, Default)]
pub struct TimerService {
    /// 本轮新派发的回调数。
    pub fired: usize,
    /// 本轮执行的 VM 步数（派发 + 回调内命令）。
    pub steps: usize,
    /// 回调内部进入了 Wait（下次再调用继续）。
    pub waiting_in_callback: bool,
    /// 步数用完时还有回调没跑完/队列没清空。
    pub truncated: bool,
    /// 非 Executed 的结局（Blocked / SaveScreenRequested 等）。
    pub outcome: Option<ProjectStepOutcome>,
}

// Runtime 创建时注册宿主内置对象，确保 Calc / If 等提前返回路径
// 第一次求值前也能正确识别它们。
fn new_runtime_eval_context() -> EvalContext {
    let mut context = EvalContext::new();
    context.register_object(Vec::<u8>::new());
    context.register_object(vec![1u8]);
    context
}

impl VmProjectRuntime {
    /// 从项目和入口页面创建 Runtime。
    pub fn new(project: VmProject, entry_page: &[u8]) -> Result<Self, VmProjectError> {
        let page = project.find_page(entry_page).ok_or_else(|| {
            VmProjectError(format!("entry page not found: {}", hex_bytes(entry_page)))
        })?;

        let program = &project.pages[page].program;

        // This VM owns an empty in-memory save_slots map; do not expose captions from a previous VM.
        crate::memory_db::clear_save_captions();
        let status = if program.instruction_count() == 0 {
            ProjectVmStatus::Halted
        } else {
            ProjectVmStatus::Ready
        };

        Ok(Self {
            project,
            current_page: page,
            pc: VmPc(0),
            status,
            total_executed: 0,
            blocked_reason: None,
            call_stack: Vec::new(),
            eval_context: new_runtime_eval_context(),
            cabinets: crate::cabinet::CabinetStore::new(),
            now_ms: 0,
            motion_name_collisions: 0,
            motion_stats: MotionStats::default(),
            local_shadows: Vec::new(),
            timers: std::collections::BTreeMap::new(),
            cinema_tasks: std::collections::BTreeMap::new(),
            timer_fire_queue: std::collections::VecDeque::new(),
            timers_enabled: false,
            timer_fires: 0,
            timer_gap_mark: None,
            active_timer_depth: 0,
            active_timer_scrap: None,
            suspended_wait: None,
            active_timer_sender: None,
            scrap_on_return: Vec::new(),
            sender_restore: Vec::new(),
            resume_waits: Vec::new(),
            motion_tasks: HashMap::new(),
            pending_wait: None,
            pending_flip: None,
            terminated: false,
            exit_page: None,
            closing: false,
            resume_flips: Vec::new(),
            save_screen_continuation: None,
            pending_save_screen: None,
            file_dialog_continuation: None,
            pending_file_dialog: None,
            file_dialog_response: None,
            save_slots: std::collections::BTreeMap::new(),
            load_generation: 0,
            trace_enabled: false,
            trace_frame: 0,
            trace_frames: Vec::new(),
        })
    }

    /// 从指定页面和 PC 创建 Runtime。
    ///
    /// 用于断点恢复、测试指定指令以及从存档位置继续执行。
    /// start_pc 必须指向页面中的有效指令。
    pub fn new_at(
        project: VmProject,
        entry_page: &[u8],
        start_pc: usize,
    ) -> Result<Self, VmProjectError> {
        let page = project.find_page(entry_page).ok_or_else(|| {
            VmProjectError(format!("entry page not found: {}", hex_bytes(entry_page)))
        })?;

        let program = &project.pages[page].program;
        let instruction_count = program.instruction_count();

        if start_pc >= instruction_count {
            return Err(VmProjectError(format!(
                "entry PC out of range: page={} pc={} instruction_count={}",
                hex_bytes(entry_page),
                start_pc,
                instruction_count
            )));
        }

        // This VM owns an empty in-memory save_slots map; do not expose captions from a previous VM.
        crate::memory_db::clear_save_captions();
        Ok(Self {
            project,
            current_page: page,
            pc: VmPc(start_pc),
            status: ProjectVmStatus::Ready,
            total_executed: 0,
            blocked_reason: None,
            call_stack: Vec::new(),
            eval_context: new_runtime_eval_context(),
            cabinets: crate::cabinet::CabinetStore::new(),
            now_ms: 0,
            motion_name_collisions: 0,
            motion_stats: MotionStats::default(),
            local_shadows: Vec::new(),
            timers: std::collections::BTreeMap::new(),
            cinema_tasks: std::collections::BTreeMap::new(),
            timer_fire_queue: std::collections::VecDeque::new(),
            timers_enabled: false,
            timer_fires: 0,
            timer_gap_mark: None,
            active_timer_depth: 0,
            active_timer_scrap: None,
            suspended_wait: None,
            active_timer_sender: None,
            scrap_on_return: Vec::new(),
            sender_restore: Vec::new(),
            resume_waits: Vec::new(),
            motion_tasks: HashMap::new(),
            pending_wait: None,
            pending_flip: None,
            terminated: false,
            exit_page: None,
            closing: false,
            resume_flips: Vec::new(),
            save_screen_continuation: None,
            pending_save_screen: None,
            file_dialog_continuation: None,
            pending_file_dialog: None,
            file_dialog_response: None,
            save_slots: std::collections::BTreeMap::new(),
            load_generation: 0,
            trace_enabled: false,
            trace_frame: 0,
            trace_frames: Vec::new(),
        })
    }

    pub fn status(&self) -> ProjectVmStatus {
        self.status
    }

    /// 脚本是否执行过 Terminate（引擎已请求关闭，VM 随即 Halted）。
    /// 配置退出页（LPB `exit_lsb` 的 VFF 路径，CP932）。页面不存在时返回 false。
    pub fn set_exit_page(&mut self, path: &[u8]) -> bool {
        self.exit_page = self.project.find_page(path);
        self.exit_page.is_some()
    }

    pub fn terminated(&self) -> bool {
        self.terminated
    }

    /// 成功读档次数。宿主用它识别 VM 状态是否被 GameLoad 替换。
    pub(crate) fn load_generation(&self) -> u64 {
        self.load_generation
    }

    /// 捕获可恢复的游戏运行状态。静态脚本项目和宿主资源不进入快照。
    pub fn snapshot(&self) -> RuntimeSnapshot {
        RuntimeSnapshot {
            project_identity: self
                .project
                .pages
                .iter()
                .map(|page| {
                    (
                        page.path.clone(),
                        page.basename.clone(),
                        page.program.version,
                        page.program.flags,
                        page.program.instruction_count(),
                    )
                })
                .collect(),
            current_page: self.current_page,
            pc: self.pc,
            status: self.status,
            total_executed: self.total_executed,
            blocked_reason: self.blocked_reason.clone(),
            call_stack: self.call_stack.clone(),
            eval_context: self.eval_context.clone(),
            cabinets: self.cabinets.clone(),
            now_ms: self.now_ms,
            motion_name_collisions: self.motion_name_collisions,
            motion_stats: self.motion_stats,
            local_shadows: self.local_shadows.clone(),
            timers: self.timers.clone(),
            cinema_tasks: self.cinema_tasks.clone(),
            timer_fire_queue: self.timer_fire_queue.clone(),
            timers_enabled: self.timers_enabled,
            timer_fires: self.timer_fires,
            active_timer_depth: self.active_timer_depth,
            active_timer_scrap: self.active_timer_scrap.clone(),
            suspended_wait: self.suspended_wait.clone(),
            active_timer_sender: self.active_timer_sender.clone(),
            scrap_on_return: self.scrap_on_return.clone(),
            sender_restore: self.sender_restore.clone(),
            resume_waits: self.resume_waits.clone(),
            motion_tasks: self.motion_tasks.clone(),
            pending_wait: self.pending_wait.clone(),
            pending_flip: self.pending_flip.clone(),
            resume_flips: self.resume_flips.clone(),
            database: crate::memory_db::snapshot_runtime_state(),
            random_state: crate::vm_eval::snapshot_random_state(),
        }
    }

    /// 恢复快照。拒绝不同页面布局或越界的执行位置，且在校验完成前不修改当前 Runtime。
    pub fn restore_snapshot(&mut self, snapshot: RuntimeSnapshot) -> Result<(), VmProjectError> {
        if self.save_screen_continuation.is_some()
            || self.pending_save_screen.is_some()
            || self.file_dialog_continuation.is_some()
            || self.pending_file_dialog.is_some()
            || self.file_dialog_response.is_some()
        {
            return Err(VmProjectError(
                "cannot restore snapshot while a host request is pending".into(),
            ));
        }
        let current_identity: Vec<(Vec<u8>, Vec<u8>, u32, u8, usize)> = self
            .project
            .pages
            .iter()
            .map(|page| {
                (
                    page.path.clone(),
                    page.basename.clone(),
                    page.program.version,
                    page.program.flags,
                    page.program.instruction_count(),
                )
            })
            .collect();
        if snapshot.project_identity != current_identity {
            return Err(VmProjectError(
                "runtime snapshot belongs to a different project layout".into(),
            ));
        }

        let valid_pc = |page: usize, pc: usize, allow_end: bool| -> bool {
            let Some(page) = self.project.pages.get(page) else {
                return false;
            };
            if allow_end {
                pc <= page.program.instruction_count()
            } else {
                pc < page.program.instruction_count()
            }
        };
        if snapshot.current_page >= self.project.pages.len() {
            return Err(VmProjectError(format!(
                "snapshot current page out of range: {}",
                snapshot.current_page
            )));
        }
        if snapshot.status != ProjectVmStatus::Halted
            && !valid_pc(snapshot.current_page, snapshot.pc.0, false)
        {
            return Err(VmProjectError(format!(
                "snapshot current PC out of range: page={} pc={}",
                snapshot.current_page, snapshot.pc.0
            )));
        }
        for frame in &snapshot.call_stack {
            if !valid_pc(frame.caller_page, frame.return_pc.0, true) {
                return Err(VmProjectError(format!(
                    "snapshot call return out of range: page={} pc={}",
                    frame.caller_page, frame.return_pc.0
                )));
            }
        }
        let valid_wait = |wait: &PendingWait| valid_pc(wait.page, wait.pc.0, false);
        if snapshot
            .pending_wait
            .as_ref()
            .is_some_and(|wait| !valid_wait(wait))
            || snapshot
                .suspended_wait
                .as_ref()
                .is_some_and(|wait| !valid_wait(wait))
            || snapshot
                .resume_waits
                .iter()
                .any(|(_, wait)| !valid_wait(wait))
        {
            return Err(VmProjectError(
                "snapshot contains an invalid pending wait location".into(),
            ));
        }
        if snapshot
            .pending_flip
            .as_ref()
            .is_some_and(|flip| !valid_pc(flip.page, flip.pc.0, false))
        {
            return Err(VmProjectError(
                "snapshot contains an invalid pending flip location".into(),
            ));
        }
        if snapshot
            .resume_flips
            .iter()
            .any(|(_, flip)| !valid_pc(flip.page, flip.pc.0, false))
        {
            return Err(VmProjectError(
                "snapshot contains an invalid suspended flip location".into(),
            ));
        }

        self.current_page = snapshot.current_page;
        self.pc = snapshot.pc;
        self.status = snapshot.status;
        self.total_executed = snapshot.total_executed;
        self.blocked_reason = snapshot.blocked_reason;
        self.call_stack = snapshot.call_stack;
        self.eval_context = snapshot.eval_context;
        self.cabinets = snapshot.cabinets;
        self.now_ms = snapshot.now_ms;
        self.motion_name_collisions = snapshot.motion_name_collisions;
        self.motion_stats = snapshot.motion_stats;
        self.local_shadows = snapshot.local_shadows;
        self.timers = snapshot.timers;
        self.timer_fire_queue = snapshot.timer_fire_queue;
        self.timers_enabled = snapshot.timers_enabled;
        self.timer_fires = snapshot.timer_fires;
        self.active_timer_depth = snapshot.active_timer_depth;
        self.active_timer_scrap = snapshot.active_timer_scrap;
        self.suspended_wait = snapshot.suspended_wait;
        self.active_timer_sender = snapshot.active_timer_sender;
        self.scrap_on_return = snapshot.scrap_on_return;
        self.sender_restore = snapshot.sender_restore;
        self.resume_waits = snapshot.resume_waits;
        self.motion_tasks = snapshot.motion_tasks;
        self.cinema_tasks = snapshot.cinema_tasks;
        self.pending_wait = snapshot.pending_wait;
        self.pending_flip = snapshot.pending_flip;
        self.resume_flips = snapshot.resume_flips;
        crate::memory_db::restore_runtime_state(snapshot.database);
        crate::vm_eval::restore_random_state(snapshot.random_state);
        Ok(())
    }

    pub fn current_page_index(&self) -> Option<usize> {
        if self.status == ProjectVmStatus::Halted {
            None
        } else {
            Some(self.current_page)
        }
    }

    pub fn current_page_path(&self) -> Option<&[u8]> {
        if self.status == ProjectVmStatus::Halted {
            return None;
        }

        self.project
            .page(self.current_page)
            .map(|page| page.path.as_slice())
    }

    pub fn pc(&self) -> Option<VmPc> {
        if matches!(
            self.status,
            ProjectVmStatus::Halted | ProjectVmStatus::Blocked
        ) {
            None
        } else {
            Some(self.pc)
        }
    }

    pub fn total_executed(&self) -> u64 {
        self.total_executed
    }

    /// 开启/关闭单步 Trace。首次开启时从 frame 0 开始，不改变 VM 的执行状态。
    pub fn set_trace_enabled(&mut self, enabled: bool) {
        if enabled && !self.trace_enabled {
            self.trace_frame = 0;
            self.trace_frames.clear();
        }
        self.trace_enabled = enabled;
    }

    /// 当前 Trace 的下一个 VM step 序号，可用于给宿主输入记录标记位置。
    pub fn trace_frame(&self) -> u64 {
        self.trace_frame
    }

    /// 取走已经收集的 Trace 行，避免长时间运行时持续占用内存。
    pub fn take_trace_frames(&mut self) -> Vec<RuntimeTraceFrame> {
        std::mem::take(&mut self.trace_frames)
    }

    fn capture_trace_frame(&mut self, page: usize, pc: usize, outcome: &ProjectStepOutcome) {
        let (object_count, object_hash, variable_hash) = trace_state_hashes(&self.eval_context);
        let pending_type = if self.pending_save_screen.is_some() {
            "save_screen"
        } else if self.pending_file_dialog.is_some() {
            "file_dialog"
        } else if self.pending_flip.is_some() {
            "flip"
        } else if self.pending_wait.is_some() {
            "wait"
        } else if self.suspended_wait.is_some() || !self.resume_waits.is_empty() {
            "suspended_wait"
        } else if !self.resume_flips.is_empty() {
            "suspended_flip"
        } else {
            "none"
        };
        let event_queue = self
            .timer_fire_queue
            .iter()
            .map(|fire| (fire.name.clone(), fire.auto_scrap))
            .collect();

        self.trace_frames.push(RuntimeTraceFrame {
            frame: self.trace_frame,
            time_ms: self.now_ms,
            page,
            pc,
            next_page: self.current_page_index(),
            next_pc: self.pc().map(|pc| pc.0),
            total_executed: self.total_executed,
            call_stack_depth: self.call_stack.len(),
            primary_screen: self.eval_context.primary_screen(),
            back_screen: self.eval_context.back_screen(),
            pending_type: pending_type.to_string(),
            pending_deadline_ms: self
                .pending_wait
                .as_ref()
                .map(PendingWait::deadline_ms)
                .or_else(|| {
                    self.pending_flip.as_ref().map(|flip| {
                        self.now_ms
                            .saturating_add(flip.duration_ms.saturating_sub(flip.elapsed_ms))
                    })
                }),
            pending_stop_event: self
                .pending_wait
                .as_ref()
                .map(|wait| wait.stop_event)
                .or_else(|| self.pending_flip.as_ref().map(|flip| flip.stop_event)),
            pending_recheck: self.pending_wait.as_ref().map(|wait| wait.calc.is_some()),
            suspended_wait_deadline_ms: self
                .resume_waits
                .last()
                .map(|(_, wait)| wait.deadline_ms())
                .or_else(|| self.suspended_wait.as_ref().map(PendingWait::deadline_ms)),
            suspended_wait_stop_event: self
                .resume_waits
                .last()
                .map(|(_, wait)| wait.stop_event)
                .or_else(|| self.suspended_wait.as_ref().map(|wait| wait.stop_event)),
            suspended_wait_recheck: self
                .resume_waits
                .last()
                .map(|(_, wait)| wait.calc.is_some())
                .or_else(|| self.suspended_wait.as_ref().map(|wait| wait.calc.is_some())),
            flip_from_screen: self.pending_flip.as_ref().map(|flip| flip.from_screen),
            flip_wipe: self.pending_flip.as_ref().map(|flip| flip.wipe),
            flip_elapsed_ms: self.pending_flip.as_ref().map(|flip| flip.elapsed_ms),
            flip_duration_ms: self.pending_flip.as_ref().map(|flip| flip.duration_ms),
            flip_reverse: self.pending_flip.as_ref().map(|flip| flip.reverse),
            suspended_flip_from_screen: self.resume_flips.last().map(|(_, flip)| flip.from_screen),
            suspended_flip_elapsed_ms: self.resume_flips.last().map(|(_, flip)| flip.elapsed_ms),
            suspended_flip_stop_event: self.resume_flips.last().map(|(_, flip)| flip.stop_event),
            suspended_flip_count: self.resume_flips.len(),
            event_queue,
            object_count,
            object_hash,
            variable_hash,
            outcome: format!("{outcome:?}"),
        });
        self.trace_frame = self.trace_frame.saturating_add(1);
    }

    /// 虚拟时钟（毫秒）。只由宿主通过 advance_time 推进，VM 内部不读真实时间，保证可确定性重放。
    pub fn now_ms(&self) -> u64 {
        self.now_ms
    }

    /// 推进确定性虚拟时钟：运动中的任务按已用时间连续插值，到期的任务提交精确终值。
    /// 暂停的任务不累计时间。任务按名字排序处理，保证重放确定性。
    pub fn advance_time(&mut self, dt_ms: u64) {
        self.now_ms = self.now_ms.saturating_add(dt_ms);
        if let Some(flip) = self.pending_flip.as_mut() {
            flip.elapsed_ms = flip.elapsed_ms.saturating_add(dt_ms);
        }
        // StopEvent=false 允许事件回调在 Flip 期间运行；Flip 是引擎级转场，
        // 不因回调暂时占用 VM 调用栈而停止计时。
        for (_, flip) in &mut self.resume_flips {
            flip.elapsed_ms = flip.elapsed_ms.saturating_add(dt_ms);
        }

        let mut names: Vec<Vec<u8>> = self.motion_tasks.keys().cloned().collect();
        names.sort();

        for name in names {
            let Some(task) = self.motion_tasks.get_mut(&name) else {
                continue;
            };
            if task.paused {
                continue;
            }
            task.elapsed_ms = task.elapsed_ms.saturating_add(dt_ms);

            if task.elapsed_ms >= task.duration_ms {
                if let Some(task) = self.motion_tasks.remove(&name) {
                    self.finish_motion_task(task);
                }
                continue;
            }

            let (object, property, value) = {
                let t = &self.motion_tasks[&name];
                let v = t.start_value.as_ref().and_then(|start| {
                    motion_value(
                        start,
                        &t.target_value,
                        t.move_type,
                        t.elapsed_ms,
                        t.duration_ms,
                    )
                });
                (t.object_name.clone(), t.property, v)
            };
            if !self.eval_context.object_exists(&object) {
                // 对象在动画期间被删除：结束任务，不复活对象。
                if let Some(task) = self.motion_tasks.remove(&name) {
                    self.finish_motion_task(task);
                }
                continue;
            }
            if let Some(value) = value {
                self.eval_context
                    .set_object_property(&object, property, value);
            }
        }

        self.schedule_timers();
        self.advance_cinemas(dt_ms);
        self.eval_context.tick_gauges(dt_ms);
    }

    /// 当前帧号；-1 = 不是动画或长度未知，-2 = 对象已不存在。
    pub fn cinema_position(&self, name: &[u8]) -> i64 {
        if !self.eval_context.object_exists(name) {
            return -2;
        }
        self.cinema_tasks
            .get(name)
            .map_or(-1, |t| (t.elapsed_ms * 60 / 1000) as i64)
    }

    fn advance_cinemas(&mut self, dt_ms: u64) {
        let objects = self.eval_context.objects_with_source();
        self.cinema_tasks
            .retain(|name, _| self.eval_context.object_exists(name));
        for (name, source) in objects {
            let Some(frames) = crate::memory_db::get_cinema_length(&source) else {
                continue;
            };
            let flag = |p: u8| {
                self.eval_context
                    .get_object_property_explicit(&name, p)
                    .map(EvalValue::truthy)
            };
            // PR_PAUSED=27、PR_PLAYING=138、PR_REPEAT=29、PR_AUTOSCRAP=71。
            let (paused, playing, repeat) = (flag(27), flag(138), flag(29) == Some(true));
            let auto_scrap = flag(71) == Some(true);
            let task = self.cinema_tasks.entry(name.clone()).or_default();
            if task.source != source {
                *task = CinemaTask {
                    source,
                    ..CinemaTask::default()
                };
            }
            if task.done || paused == Some(true) || playing == Some(false) {
                continue;
            }
            task.elapsed_ms = task.elapsed_ms.saturating_add(dt_ms);
            let length_ms = frames * 1000 / 60;
            if task.elapsed_ms < length_ms {
                continue;
            }
            if repeat && length_ms > 0 {
                task.elapsed_ms %= length_ms;
                continue;
            }
            task.done = true;
            self.eval_context
                .set_object_property(&name, 138, EvalValue::Bool(false));
            // 没有播完回调(43)就当场删除：脚本常用 Wait Exists(名) 等它消失，
            // 而事件派发可能正被 StopEvent 或外层回调挡着。
            let has_handler = self
                .eval_context
                .get_object_property_explicit(&name, 43)
                .is_some_and(EvalValue::truthy);
            if has_handler {
                self.timer_fire_queue.push_back(TimerFire {
                    name,
                    property: 43,
                    auto_scrap,
                });
            } else if auto_scrap {
                self.eval_context.delete_object(&name);
            }
        }
    }

    /// 暂停/恢复一个运动任务（按任务名）。返回任务是否存在。
    /// 语料中没有任何脚本使用这条路径（Paused 恒为 0，运动名只被 Exists 查询），所以这里只提供生命周期，
    /// 不在 SetProp 上臆造触发方式。
    pub fn set_motion_paused(&mut self, name: &[u8], paused: bool) -> bool {
        match self.motion_tasks.get_mut(name) {
            Some(task) => {
                task.paused = paused;
                true
            }
            None => false,
        }
    }

    /// 活动运动任务数（含暂停的）。宿主据此决定是否每帧刷新对象。
    pub fn motion_active_count(&self) -> usize {
        self.motion_tasks.len()
    }

    /// 正在推进（未暂停）的运动任务数。
    pub fn motion_running_count(&self) -> usize {
        self.motion_tasks.values().filter(|t| !t.paused).count()
    }

    /// PropMotion 审计计数。
    pub fn motion_stats(&self) -> MotionStats {
        self.motion_stats
    }

    /// 结束一个运动任务：注销名字并提交终值。对象在动画期间可能已被删除，此时只结束任务，不复活对象。
    fn finish_motion_task(&mut self, task: MotionTask) {
        self.eval_context.unregister_motion_name(&task.name);

        if !self.eval_context.object_exists(&task.object_name) {
            return;
        }

        self.eval_context.set_object_property(
            &task.object_name,
            task.property,
            task.target_value.clone(),
        );

        if scene_log_enabled() {
            log_scene_event(SceneEvent::SetProp {
                name: task.object_name,
                property: task.property,
                value: task.target_value,
                created: true,
            });
        }
    }

    /// VM 正停在一个“等菜单消失”的 Wait 上时，返回这个菜单的名字（需要宿主选择）。
    pub fn waiting_menu(&self) -> Option<Vec<u8>> {
        if self.status != ProjectVmStatus::Waiting {
            return None;
        }
        let calc = self.pending_wait.as_ref()?.calc.as_ref()?;
        exists_targets(calc).into_iter().find(|name| {
            self.eval_context.menu_kind(name).is_some() && self.eval_context.object_exists(name)
        })
    }

    /// 当前顶层等待是否禁止事件派发。StopEvent 只门控事件，不暂停脚本时钟。
    fn event_delivery_stopped(&self) -> bool {
        self.pending_wait
            .as_ref()
            .is_some_and(|wait| wait.stop_event)
            || self
                .pending_flip
                .as_ref()
                .is_some_and(|flip| flip.stop_event)
    }

    /// 开启/关闭定时器调度（默认关闭：触发会执行回调脚本，真实路线上的缺口要在 L5 验证）。
    pub fn set_timers_enabled(&mut self, on: bool) {
        self.timers_enabled = on;
        if !on {
            self.timer_fire_queue.clear();
        }
    }

    /// 对象是否是（仍在调度的、等待触发的或正在回调的）定时器；定时器有 PR_ONNOTIFY，但不是可点击按钮。
    pub fn is_timer_object(&self, name: &[u8]) -> bool {
        self.timers.contains_key(name)
            || self.active_timer_scrap.as_deref() == Some(name)
            || self.timer_fire_queue.iter().any(|f| f.name == name)
    }

    /// 已触发的定时器回调累计次数（审计用）。
    pub fn timer_fire_count(&self) -> u64 {
        self.timer_fires
    }

    fn timer_flag(&self, name: &[u8], prop: u8) -> bool {
        match self.eval_context.get_object_property(name, prop) {
            Some(EvalValue::Bool(b)) => *b,
            Some(EvalValue::Int(n)) => *n != 0,
            _ => false,
        }
    }

    /// 按虚拟时钟登记到期的定时器；每个定时器一次最多登记 64 次（避免时钟大跳变时洪泛）。
    fn schedule_timers(&mut self) {
        let names: Vec<Vec<u8>> = self.timers.keys().cloned().collect();
        let now = self.now_ms;
        for name in names {
            if !self.eval_context.object_exists(&name) {
                self.timers.remove(&name);
                continue;
            }
            if !self.timers_enabled {
                if let Some(state) = self.timers.get_mut(&name) {
                    state.armed_at_ms = now;
                }
                continue;
            }
            let paused = self.timer_flag(&name, TIMER_PR_PAUSED);
            let auto_scrap = self.timer_flag(&name, TIMER_PR_AUTOSCRAP);
            let delay = match self.eval_context.get_object_property(&name, TIMER_PR_DELAY) {
                Some(EvalValue::Int(n)) => *n,
                Some(EvalValue::Float(f)) => *f as i64,
                _ => 0,
            };
            let Some(state) = self.timers.get_mut(&name) else {
                continue;
            };
            if paused || delay <= 0 {
                state.armed_at_ms = now;
                continue;
            }
            let delay = delay as u64;
            let mut fired = 0usize;
            if delay <= 16 {
                // 间隔不到一帧（如 ステータス画面 的 Timer "プレイ時間計算呼び出し" 间隔 1ms）：
                // 真实引擎里一个定时器同一时刻最多挂一次回调、不补触发。否则虚拟时钟会把积压的触发
                // 一次排满，回调一个接一个执行，主流程（比如选「閉じる」之后的清理）被饿死。
                if now >= state.armed_at_ms.saturating_add(delay) {
                    state.armed_at_ms = now;
                    if !self.timer_fire_queue.iter().any(|f| f.name == name) {
                        self.timer_fire_queue.push_back(TimerFire {
                            name: name.clone(),
                            property: TIMER_PR_ONNOTIFY,
                            auto_scrap,
                        });
                        fired = 1;
                    }
                }
            }
            while delay > 16 && now >= state.armed_at_ms.saturating_add(delay) && fired < 64 {
                state.armed_at_ms = state.armed_at_ms.saturating_add(delay);
                self.timer_fire_queue.push_back(TimerFire {
                    name: name.clone(),
                    property: TIMER_PR_ONNOTIFY,
                    auto_scrap,
                });
                fired += 1;
                if auto_scrap {
                    break;
                }
            }
            if auto_scrap && fired > 0 {
                self.timers.remove(&name);
            }
        }
    }

    /// 定时器回调已经返回（调用栈比派发时浅）时的收尾：清 AutoScrap 对象、还原 @Sender、恢复被挂起的 Wait。
    fn finish_returned_timer_callback(&mut self) {
        if self.active_timer_depth != 0 && self.call_stack.len() < self.active_timer_depth {
            self.active_timer_depth = 0;
            self.timer_gap_mark = Some(self.total_executed);
            if let Some(name) = self.active_timer_scrap.take() {
                self.eval_context.delete_object(&name);
            }
            // @Sender 只在回调执行期间有效：还原成回调之前的值（否则会破坏正在进行的菜单事件上下文）。
            if let Some(previous) = self.active_timer_sender.take() {
                match previous {
                    Some(value) => self.eval_context.set(b"@Sender".to_vec(), value),
                    None => {
                        self.eval_context.remove(b"@Sender");
                    }
                }
            }
            // 回调在 Waiting 期间触发：恢复原来的等待（返回地址就是 Wait 命令本身，不能重新执行它）。
            if let Some(wait) = self.suspended_wait.take() {
                self.pending_wait = Some(wait);
                self.status = ProjectVmStatus::Waiting;
            }
        }
    }

    /// F2：宿主正持有一个交互等待（need_choice / wait_click / need_input）时，让到期的定时器回调照常执行。
    /// 与 step() 的区别：回调一返回就停下，绝不去执行宿主正持有的那条命令
    /// （比如 ■選択実行 的 While 头，执行它会把菜单循环体走一遍，替宿主做了选择）。
    /// 状态画面的文字就是这样出来的：Timer「プレイ時間計算呼び出し」(1ms) 的回调 ObjDel/MesNew/TextIns，
    /// 而紧接着的「閉じる」菜单是宿主等待。回调若自己进入 Wait，就停在回调里，下次再调用继续。
    pub fn run_timer_callbacks(&mut self, max_steps: usize) -> TimerService {
        let mut svc = TimerService::default();
        if !self.timers_enabled || self.event_delivery_stopped() {
            return svc;
        }
        loop {
            self.finish_returned_timer_callback();
            if svc.steps >= max_steps {
                svc.truncated = self.active_timer_depth != 0 || !self.timer_fire_queue.is_empty();
                break;
            }
            if self.active_timer_depth == 0 {
                if self.timer_fire_queue.is_empty() {
                    break;
                }
                match self.dispatch_due_timer(false) {
                    Some(out) if out.is_progress() => {
                        svc.fired += 1;
                        svc.steps += 1;
                    }
                    Some(other) => {
                        svc.outcome = Some(other);
                        break;
                    }
                    // 队首的定时器对象已不存在 / 事件没有回调：队列少了一项，继续看下一项。
                    None => {}
                }
            } else {
                let out = self.step();
                svc.steps += 1;
                match out {
                    // 正常推进（Executed / 局部跳转 / 跨页跳转 / Call 进入 / Return）都要继续，直到回调返回。
                    o if o.is_progress() => {}
                    ProjectStepOutcome::Waiting { .. } => {
                        svc.waiting_in_callback = true;
                        break;
                    }
                    other => {
                        svc.outcome = Some(other);
                        break;
                    }
                }
            }
        }
        svc
    }

    /// 在命令边界触发一个到期的定时器回调（只在 Running 时调用；回调执行期间不再触发下一个）。
    fn dispatch_due_timer(&mut self, gated: bool) -> Option<ProjectStepOutcome> {
        self.finish_returned_timer_callback();
        if self.closing || self.active_timer_depth != 0 || self.event_delivery_stopped() {
            return None;
        }
        // 间隔闸：上一个回调结束后，主流程至少要执行 TIMER_MAIN_GAP 条命令，才派发下一个回调。
        // 否则 1ms 定时器（状态画面）在宿主每帧 advance_time 的节奏下每次一进 step 就再次触发，
        // 主流程被饿死（点「閉じる」后 0000032D 的清理永远走不到，状态框一直留着）。
        // 只对间隔不到一帧（≤16ms）的定时器生效：长间隔的定时器积压的触发要照常依次派发。
        if gated {
            if let Some(mark) = self.timer_gap_mark {
                let sub_frame = match self.timer_fire_queue.front() {
                    Some(f) => match self
                        .eval_context
                        .get_object_property(&f.name, TIMER_PR_DELAY)
                    {
                        Some(EvalValue::Int(n)) => *n <= 16,
                        Some(EvalValue::Float(x)) => *x <= 16.0,
                        _ => false,
                    },
                    None => false,
                };
                if sub_frame && self.total_executed.saturating_sub(mark) < TIMER_MAIN_GAP {
                    return None;
                }
            }
        }
        let fire = self.timer_fire_queue.pop_front()?;
        if !self.eval_context.object_exists(&fire.name) {
            return None;
        }
        let was_waiting = self.status == ProjectVmStatus::Waiting;
        let previous_sender = self.eval_context.get(b"@Sender").cloned();
        match self.emit_event(&fire.name, fire.property, Vec::new()) {
            Ok(true) => {
                if was_waiting {
                    self.suspended_wait = self.pending_wait.take();
                }
                self.active_timer_sender = Some(previous_sender);
                self.timer_fires = self.timer_fires.saturating_add(1);
                self.active_timer_depth = self.call_stack.len();
                if fire.auto_scrap {
                    self.active_timer_scrap = Some(fire.name);
                }
                Some(ProjectStepOutcome::Executed {
                    page: self.current_page,
                    pc: self.pc,
                    command_type: CommandType::Timer,
                })
            }
            Ok(false) => {
                if fire.auto_scrap {
                    self.eval_context.delete_object(&fire.name);
                }
                None
            }
            Err(e) => Some(self.block(format!("Timer callback failed: {e}"))),
        }
    }

    /// 同名 PropMotion 在旧任务未到期时再次发出的累计次数（审计用，推断语义见 execute_prop_motion）。
    pub fn motion_name_collisions(&self) -> u64 {
        self.motion_name_collisions
    }

    /// 当前普通脚本调用深度。
    pub fn call_depth(&self) -> usize {
        self.call_stack.len()
    }

    /// 当前调用栈，只读访问。
    pub fn call_stack(&self) -> &[VmCallFrame] {
        &self.call_stack
    }

    pub fn project(&self) -> &VmProject {
        &self.project
    }

    /// 宿主注入显示模式表 (宽, 高, 位深, 刷新率)，并定义脚本读取的 `@DisplayModeCount`。
    pub fn set_display_modes(&mut self, modes: &[(i64, i64, i64, i64)]) {
        crate::memory_db::set_display_modes(modes);
        self.eval_context.set(
            b"@DisplayModeCount".to_vec(),
            EvalValue::Int(modes.len() as i64),
        );
    }

    /// 宿主注入图片尺寸表（资源路径, 单帧宽, 单帧高），GetProp 的 PR_WIDTH/PR_HEIGHT 用它回答。
    pub fn set_image_sizes(&mut self, sizes: &[(Vec<u8>, i64, i64)]) {
        crate::memory_db::set_image_sizes(sizes);
    }

    /// 把调用栈深度同步到脚本变量 `@StackCount`。
    /// 依据：0078 `If @StackCount >= 5` -> `DeleteStack(4)` -> `PCReset`，看起来是在限制调用栈深度；
    /// 取值=当前调用帧数是推断，未对照引擎验证。
    fn sync_stack_count(&mut self) {
        self.eval_context.set(
            b"@StackCount".to_vec(),
            EvalValue::Int(self.call_stack.len() as i64),
        );
    }

    /// 统一运行时表达式入口：允许表达式排队请求调用栈操作，并在表达式完成后提交。
    fn evaluate_runtime(
        &mut self,
        parser: &LiveParser,
    ) -> Result<EvalValue, crate::vm_eval::EvalError> {
        self.eval_context.set_delete_stack_enabled(true);
        let result = evaluate(parser, &mut self.eval_context);
        self.eval_context.set_delete_stack_enabled(false);
        self.apply_pending_delete_stack_requests();
        result
    }

    fn apply_pending_delete_stack_requests(&mut self) {
        let requests = self.eval_context.take_delete_stack_requests();
        for index in requests {
            // 函数分发时已按 @StackCount 校验；这里仍保留二次边界检查。
            let _ = self.delete_stack_frame(index);
        }
    }

    /// DeleteStack(index)：脚本层 index 从 1 起算；本项目 call_stack 不包含 CrySirror 的根帧，
    /// 所以表达式分发时已减一。内部 index 为 0-based；当前活动帧不能删除。
    fn delete_stack_frame(&mut self, index: usize) -> bool {
        if index >= self.call_stack.len().saturating_sub(1) {
            return false;
        }

        let removed = self.call_stack.remove(index);
        let deleted_depth = index + 1;
        let successor = &mut self.call_stack[index];
        successor.caller_page = removed.caller_page;
        successor.return_pc = removed.return_pc;
        successor.result = removed.result;
        successor.previous_param_str = removed.previous_param_str;
        successor.previous_param_count = removed.previous_param_count;
        successor.previous_result = removed.previous_result;

        // 将被删除帧的局部变量恢复点向下传递给最近的后继同名局部变量；
        // 若后面没有同名遮蔽，则立即恢复调用前的值。
        let removed_positions: Vec<usize> = self
            .local_shadows
            .iter()
            .enumerate()
            .filter_map(|(i, (depth, _, _, _))| (*depth == deleted_depth).then_some(i))
            .collect();
        for pos in removed_positions.into_iter().rev() {
            let (name, previous, previous_type) = {
                let (_, name, previous, previous_type) = &self.local_shadows[pos];
                (name.clone(), previous.clone(), *previous_type)
            };
            let next_shadow = ((pos + 1)..self.local_shadows.len()).find(|&next| {
                self.local_shadows[next].0 > deleted_depth && self.local_shadows[next].1 == name
            });
            if let Some(next) = next_shadow {
                self.local_shadows[next].2 = previous;
                self.local_shadows[next].3 = previous_type;
            } else {
                match previous {
                    Some(value) => self.eval_context.set(name.clone(), value),
                    None => {
                        self.eval_context.remove(&name);
                    }
                }
                self.eval_context
                    .restore_declared_type(&name, previous_type);
            }
        }
        self.local_shadows
            .retain(|(depth, _, _, _)| *depth != deleted_depth);
        for (depth, _, _, _) in &mut self.local_shadows {
            if *depth > deleted_depth {
                *depth -= 1;
            }
        }

        // 深度大于被删帧的记录属于更深层，随栈压缩减一；等于被删深度的记录
        // 保持原深度，使下一轮 step 的返回收尾逻辑识别它已经到期。
        for (depth, _) in &mut self.scrap_on_return {
            if *depth > deleted_depth {
                *depth -= 1;
            }
        }
        for (depth, _) in &mut self.sender_restore {
            if *depth > deleted_depth {
                *depth -= 1;
            }
        }
        for (depth, _) in &mut self.resume_waits {
            if *depth > deleted_depth {
                *depth -= 1;
            }
        }
        for (depth, _) in &mut self.resume_flips {
            if *depth > deleted_depth {
                *depth -= 1;
            }
        }
        if self.active_timer_depth > deleted_depth {
            self.active_timer_depth -= 1;
        }

        self.sync_stack_count();
        // 若被删帧本身就是定时器回调帧，立即完成其 AutoScrap/@Sender/Wait 收尾。
        self.finish_returned_timer_callback();
        true
    }

    pub fn eval_context(&self) -> &EvalContext {
        &self.eval_context
    }

    pub fn eval_context_mut(&mut self) -> &mut EvalContext {
        &mut self.eval_context
    }

    pub fn blocked_reason(&self) -> Option<&str> {
        self.blocked_reason.as_deref()
    }

    /// If 链（按缩进块结构）：依次求值 If / Elseif，命中分支后把 pc 设到分支体首条；
    /// 无命中则跳到整条链之后。Else 视为条件恒真。
    fn execute_if_chain(&mut self, page: usize, pc: VmPc) -> ProjectStepOutcome {
        let count = self.project.pages[page].program.instruction_count();
        let base_indent = match self.project.pages[page].program.instruction(pc) {
            Some(i) => i.header.indent,
            None => return self.block(format!("If missing at page {} PC {}", page, pc.0)),
        };

        let mut k = pc.0;
        let target: usize;
        loop {
            let (ty, calc) = {
                let ins = self.project.pages[page]
                    .program
                    .instruction(VmPc(k))
                    .unwrap();
                let calc = ins.fields.iter().find_map(|f| match &f.value {
                    CommandFieldValue::LiveParser(v) if f.name == "Calc" => Some(v.clone()),
                    _ => None,
                });
                (ins.header.command_type.clone(), calc)
            };

            let cond = if ty == CommandType::Else {
                true
            } else {
                let calc = match calc {
                    Some(c) => c,
                    None => {
                        return self
                            .block(format!("If/Elseif missing Calc at page {} PC {}", page, k))
                    }
                };
                match self
                    .evaluate_runtime(&calc)
                    .and_then(|value| value.as_bool())
                {
                    Ok(v) => v,
                    Err(e) => {
                        return self.block(format!(
                            "If condition failed at page {} PC {}: {}",
                            page, k, e
                        ))
                    }
                }
            };

            if cond {
                target = k + 1;
                break;
            }

            // 条件假：找同缩进的下一个兄弟（Elseif/Else）或链尾。
            let mut j = k + 1;
            while j < count
                && self.project.pages[page]
                    .program
                    .instruction(VmPc(j))
                    .unwrap()
                    .header
                    .indent
                    > base_indent
            {
                j += 1;
            }
            if j >= count {
                target = count;
                break;
            }
            let (jt, jind) = {
                let i = self.project.pages[page]
                    .program
                    .instruction(VmPc(j))
                    .unwrap();
                (i.header.command_type.clone(), i.header.indent)
            };
            if jind == base_indent && matches!(jt, CommandType::Elseif | CommandType::Else) {
                k = j;
                continue;
            }
            target = j;
            break;
        }

        self.total_executed = self.total_executed.saturating_add(1);
        // target >= 1 恒成立：借 advance_sequential 统一处理页尾/调用返回。
        self.pc = VmPc(target - 1);
        self.advance_sequential(page);

        ProjectStepOutcome::Executed {
            page,
            pc,
            command_type: CommandType::If,
        }
    }

    /// 顺序执行流到达 Elseif / Else，说明前一分支已执行完：跳过整条 If 链的剩余分支。
    fn execute_skip_chain(&mut self, page: usize, pc: VmPc) -> ProjectStepOutcome {
        let count = self.project.pages[page].program.instruction_count();
        let (base_indent, ty) = match self.project.pages[page].program.instruction(pc) {
            Some(i) => (i.header.indent, i.header.command_type.clone()),
            None => return self.block(format!("Else missing at page {} PC {}", page, pc.0)),
        };

        let mut j = pc.0 + 1;
        loop {
            while j < count
                && self.project.pages[page]
                    .program
                    .instruction(VmPc(j))
                    .unwrap()
                    .header
                    .indent
                    > base_indent
            {
                j += 1;
            }
            if j < count {
                let i = self.project.pages[page]
                    .program
                    .instruction(VmPc(j))
                    .unwrap();
                if i.header.indent == base_indent
                    && matches!(
                        i.header.command_type,
                        CommandType::Elseif | CommandType::Else
                    )
                {
                    j += 1;
                    continue;
                }
            }
            break;
        }

        self.total_executed = self.total_executed.saturating_add(1);
        self.pc = VmPc(j - 1);
        self.advance_sequential(page);

        ProjectStepOutcome::Executed {
            page,
            pc,
            command_type: ty,
        }
    }

    // ---- While 系列（按缩进配对；语义为推断，见 docs/function-matrix）----
    fn instr_meta(&self, page: usize, i: usize) -> Option<(CommandType, u32)> {
        self.project.pages[page]
            .program
            .instruction(VmPc(i))
            .map(|x| (x.header.command_type.clone(), x.header.indent))
    }

    /// While 在 w 处时，与之配对的 WhileLoop 下标。
    fn while_loop_of(&self, page: usize, w: usize) -> Option<usize> {
        let (_, ind) = self.instr_meta(page, w)?;
        let count = self.project.pages[page].program.instruction_count();
        (w + 1..count).find(
            |&j| matches!(self.instr_meta(page, j), Some((CommandType::WhileLoop, i)) if i == ind),
        )
    }

    /// WhileLoop 在 l 处时，与之配对的 While 下标。
    fn while_of_loop(&self, page: usize, l: usize) -> Option<usize> {
        let (_, ind) = self.instr_meta(page, l)?;
        (0..l).rev().find(
            |&j| matches!(self.instr_meta(page, j), Some((CommandType::While, i)) if i == ind),
        )
    }

    /// Break/Continue 所在的最内层 (While 下标, WhileLoop 下标)。
    fn enclosing_while(&self, page: usize, pc: usize) -> Option<(usize, usize)> {
        let (_, ind) = self.instr_meta(page, pc)?;
        (0..pc).rev().find_map(|j| match self.instr_meta(page, j) {
            Some((CommandType::While, i)) if i < ind => {
                let l = self.while_loop_of(page, j)?;
                if l > pc {
                    Some((j, l))
                } else {
                    None
                }
            }
            _ => None,
        })
    }

    fn goto_pc(
        &mut self,
        page: usize,
        from: VmPc,
        target: usize,
        ty: CommandType,
    ) -> ProjectStepOutcome {
        self.total_executed = self.total_executed.saturating_add(1);
        if target == 0 {
            self.pc = VmPc(0);
            self.status = ProjectVmStatus::Running;
        } else {
            self.pc = VmPc(target - 1);
            self.advance_sequential(page);
        }
        ProjectStepOutcome::Executed {
            page,
            pc: from,
            command_type: ty,
        }
    }

    fn eval_save_slot(
        &mut self,
        fields: &[crate::lsb::CommandField],
        command: &str,
        page: usize,
        pc: VmPc,
    ) -> Result<i64, String> {
        let parser = fields
            .iter()
            .find_map(|field| {
                if field.name == "No" {
                    if let CommandFieldValue::LiveParser(parser) = &field.value {
                        return Some(parser);
                    }
                }
                None
            })
            .ok_or_else(|| {
                format!(
                    "{} command has no valid No field at page {} PC {}",
                    command, page, pc.0
                )
            })?;

        if parser.entries.is_empty() {
            return Err(format!(
                "{} No expression is empty at page {} PC {}",
                command, page, pc.0
            ));
        }

        let value = self.evaluate_runtime(parser).map_err(|error| {
            format!(
                "{} No evaluation failed at page {} PC {}: {}",
                command, page, pc.0, error
            )
        })?;

        value.as_int().map_err(|error| {
            format!(
                "{} No must evaluate to Int at page {} PC {}: {}",
                command, page, pc.0, error
            )
        })
    }

    fn execute_game_save(
        &mut self,
        page: usize,
        pc: VmPc,
        fields: &[crate::lsb::CommandField],
    ) -> ProjectStepOutcome {
        if self.save_screen_continuation.is_some()
            || self.pending_save_screen.is_some()
            || self.file_dialog_continuation.is_some()
            || self.pending_file_dialog.is_some()
            || self.file_dialog_response.is_some()
        {
            return self.block("GameSave cannot snapshot a pending host request".into());
        }
        let slot = match self.eval_save_slot(fields, "GameSave", page, pc) {
            Ok(value) => value,
            Err(reason) => return self.block(reason),
        };

        let target_path = match fields.iter().find_map(|field| {
            if field.name == "Page" {
                if let CommandFieldValue::Bytes(value) = &field.value {
                    return Some(value.clone());
                }
            }
            None
        }) {
            Some(value) if !value.is_empty() => value,
            _ => {
                return self.block(format!(
                    "GameSave has no valid Page field at page {} PC {}",
                    page, pc.0
                ))
            }
        };

        // Page 必须按完整 CP932 路径精确查找，不允许 basename 回退。
        let target_page = match self.project.find_page(&target_path) {
            Some(value) => value,
            None => {
                return self.block(format!(
                    "GameSave target page not found: {}",
                    hex_bytes(&target_path)
                ))
            }
        };

        let version = self.project.pages[page].program.version;
        let label = fields.iter().find_map(|field| {
            if field.name == "Label" {
                if let CommandFieldValue::U32(value) = &field.value {
                    return Some(*value as usize);
                }
            }
            None
        });

        let target_pc = if version > 104 {
            match label {
                Some(value) => value,
                None => {
                    return self.block(format!(
                        "GameSave Label missing for script version {} at page {} PC {}",
                        version, page, pc.0
                    ))
                }
            }
        } else {
            // v104 及更早格式没有 Label 字段，按页面入口恢复。
            label.unwrap_or(0)
        };

        let target_count = self.project.pages[target_page].program.instruction_count();
        if target_pc >= target_count {
            return self.block(format!(
                "GameSave target PC out of range: page={} pc={} instruction_count={}",
                hex_bytes(&target_path),
                target_pc,
                target_count
            ));
        }

        let caption_parser = fields.iter().find_map(|field| {
            if field.name == "Caption" {
                if let CommandFieldValue::LiveParser(parser) = &field.value {
                    return Some(parser);
                }
            }
            None
        });

        let caption = match caption_parser {
            Some(parser) if !parser.entries.is_empty() => match self.evaluate_runtime(parser) {
                Ok(EvalValue::String(value)) => value,
                Ok(EvalValue::Null) => Vec::new(),
                Ok(other) => {
                    return self.block(format!(
                        "GameSave Caption must evaluate to String, got {:?} at page {} PC {}",
                        other, page, pc.0
                    ))
                }
                Err(error) => {
                    return self.block(format!(
                        "GameSave Caption evaluation failed at page {} PC {}: {}",
                        page, pc.0, error
                    ))
                }
            },
            _ => Vec::new(),
        };

        // 目标页和 PC 已验证后才创建快照，避免无效存档污染槽位。
        let mut snapshot = self.snapshot();
        snapshot.current_page = target_page;
        snapshot.pc = VmPc(target_pc);
        snapshot.status = ProjectVmStatus::Running;
        snapshot.blocked_reason = None;
        // 存档命令本身也计入恢复后的执行计数。
        snapshot.total_executed = self.total_executed.saturating_add(1);

        self.save_slots.insert(
            slot,
            GameSaveSlot {
                snapshot,
                caption: caption.clone(),
            },
        );
        crate::memory_db::set_save_caption(slot, &caption);

        self.total_executed = self.total_executed.saturating_add(1);
        self.advance_sequential(page);

        ProjectStepOutcome::Executed {
            page,
            pc,
            command_type: CommandType::GameSave,
        }
    }

    fn execute_game_load(
        &mut self,
        page: usize,
        pc: VmPc,
        fields: &[crate::lsb::CommandField],
    ) -> ProjectStepOutcome {
        let slot = match self.eval_save_slot(fields, "GameLoad", page, pc) {
            Ok(value) => value,
            Err(reason) => return self.block(reason),
        };

        let saved = match self.save_slots.get(&slot).cloned() {
            Some(value) => value,
            None => return self.block(format!("GameLoad slot {} does not exist", slot)),
        };

        // restore_snapshot 会先完成项目布局、页面、PC、调用帧及等待状态校验，
        // 校验失败时不会部分恢复 Runtime。
        if let Err(error) = self.restore_snapshot(saved.snapshot) {
            return self.block(format!("GameLoad slot {} restore failed: {}", slot, error));
        }

        // 标题和存档槽容器不属于 RuntimeSnapshot，读档后重新同步标题。
        crate::memory_db::set_save_caption(slot, &saved.caption);

        self.load_generation = self.load_generation.saturating_add(1);

        // 不执行普通顺序推进：PC 已由快照恢复到 GameSave 指定的 Label。
        ProjectStepOutcome::Executed {
            page,
            pc,
            command_type: CommandType::GameLoad,
        }
    }

    fn eval_calc_field(
        &mut self,
        fields: &[crate::lsb::CommandField],
        what: &str,
        page: usize,
        pc: VmPc,
    ) -> Result<Option<EvalValue>, String> {
        let calc = fields.iter().find_map(|f| match &f.value {
            CommandFieldValue::LiveParser(v) if f.name == "Calc" => Some(v),
            _ => None,
        });
        match calc {
            Some(c) if !c.entries.is_empty() => self.evaluate_runtime(c).map(Some).map_err(|e| {
                format!(
                    "{} evaluation failed at page {} PC {}: {}",
                    what, page, pc.0, e
                )
            }),
            _ => Ok(None),
        }
    }

    fn execute_while_init(
        &mut self,
        page: usize,
        pc: VmPc,
        fields: &[crate::lsb::CommandField],
    ) -> ProjectStepOutcome {
        if let Err(e) = self.eval_calc_field(fields, "WhileInit", page, pc) {
            return self.block(e);
        }
        self.goto_pc(page, pc, pc.0 + 1, CommandType::WhileInit)
    }

    fn execute_while(
        &mut self,
        page: usize,
        pc: VmPc,
        fields: &[crate::lsb::CommandField],
    ) -> ProjectStepOutcome {
        let cond = match self.eval_calc_field(fields, "While", page, pc) {
            Ok(Some(v)) => match v.as_bool() {
                Ok(b) => b,
                Err(e) => {
                    return self.block(format!(
                        "While condition not boolean at page {} PC {}: {}",
                        page, pc.0, e
                    ))
                }
            },
            Ok(None) => true,
            Err(e) => return self.block(e),
        };
        if cond {
            return self.goto_pc(page, pc, pc.0 + 1, CommandType::While);
        }
        match self.while_loop_of(page, pc.0) {
            Some(l) => self.goto_pc(page, pc, l + 1, CommandType::While),
            None => self.block(format!(
                "While without WhileLoop at page {} PC {}",
                page, pc.0
            )),
        }
    }

    fn execute_while_loop(
        &mut self,
        page: usize,
        pc: VmPc,
        fields: &[crate::lsb::CommandField],
    ) -> ProjectStepOutcome {
        if let Err(e) = self.eval_calc_field(fields, "WhileLoop", page, pc) {
            return self.block(e);
        }
        match self.while_of_loop(page, pc.0) {
            Some(w) => self.goto_pc(page, pc, w, CommandType::WhileLoop),
            None => self.block(format!(
                "WhileLoop without While at page {} PC {}",
                page, pc.0
            )),
        }
    }

    fn execute_break_continue(
        &mut self,
        page: usize,
        pc: VmPc,
        ty: CommandType,
    ) -> ProjectStepOutcome {
        match self.enclosing_while(page, pc.0) {
            Some((_, l)) => {
                let target = if ty == CommandType::Break { l + 1 } else { l };
                self.goto_pc(page, pc, target, ty)
            }
            None => self.block(format!(
                "{:?} outside While at page {} PC {}",
                ty, page, pc.0
            )),
        }
    }

    /// TextIns：无头阶段只把 TpWord 节点记入文本日志；真实排版和显示属于 L4。
    fn execute_text_ins(
        &mut self,
        page: usize,
        pc: VmPc,
        fields: &[crate::lsb::CommandField],
    ) -> ProjectStepOutcome {
        let mut tp = None;
        let mut target = None;
        for f in fields {
            match (f.name, &f.value) {
                ("Text", CommandFieldValue::TpWord(t)) => tp = Some(t),
                ("Target", CommandFieldValue::LiveParser(p)) => target = Some(p),
                _ => {}
            }
        }
        let tp = match tp {
            Some(t) => t,
            None => {
                return self.block(format!("TextIns without Text at page {} PC {}", page, pc.0))
            }
        };
        let target_name = match target {
            Some(p) => match self.evaluate_object_name(p) {
                Ok(n) => n,
                Err(e) => {
                    return self.block(format!(
                        "TextIns target failed at page {} PC {}: {}",
                        page, pc.0, e
                    ))
                }
            },
            None => Vec::new(),
        };

        let mut rec = TextRecord {
            page,
            pc: pc.0,
            target: target_name,
            chars: Vec::new(),
            events: Vec::new(),
            returns: 0,
            vars: 0,
            nodes: Vec::new(),
        };
        for node in &tp.body {
            match node {
                crate::tpword::Node::Char { ch, .. } => {
                    rec.chars.push(*ch);
                    rec.nodes.push(TextNode::Char(*ch));
                }
                crate::tpword::Node::Event { event, .. } => {
                    rec.events.push(event.clone());
                    rec.nodes.push(TextNode::Event(event.clone()));
                }
                crate::tpword::Node::Return { .. } => {
                    rec.returns += 1;
                    rec.nodes.push(TextNode::Return);
                }
                crate::tpword::Node::Var { var_name, .. } => {
                    rec.vars += 1;
                    rec.nodes
                        .push(TextNode::Var(var_name.clone().unwrap_or_default()));
                }
                crate::tpword::Node::Unknown(_) => {}
            }
        }
        TEXT_LOG.with(|l| l.borrow_mut().push(rec));

        self.total_executed = self.total_executed.saturating_add(1);
        self.advance_sequential(page);
        ProjectStepOutcome::Executed {
            page,
            pc,
            command_type: CommandType::TextIns,
        }
    }

    fn evaluate_object_name(&mut self, parser: &LiveParser) -> Result<Vec<u8>, String> {
        // 空 ObjName 表达式 = 引擎内置宿主对象（语料中仅 0034 PC10 出现）。
        if parser.entries.is_empty() {
            return Ok(Vec::new());
        }
        match self
            .evaluate_runtime(parser)
            .map_err(|e| format!("object name evaluation failed: {e}"))?
        {
            EvalValue::String(name) => Ok(name),
            other => Err(format!(
                "object name must evaluate to String, got {:?}",
                other
            )),
        }
    }

    fn execute_component_creation(
        &mut self,
        page_index: usize,
        cmd: &CommandType,
        command_type: usize,
        fields: &[crate::lsb::CommandField],
    ) -> Result<(), String> {
        let bitmap = self
            .project
            .pages
            .get(page_index)
            .and_then(|page| page.command_params.get(command_type))
            .ok_or_else(|| {
                format!("component bitmap missing: page={page_index}, command_type={command_type}")
            })?
            .clone();

        // PR_NAME == property 1.
        if !bitmap.first().copied().unwrap_or(false) {
            return Ok(());
        }

        let components = fields
            .iter()
            .find_map(|field| {
                if field.name == "components" {
                    if let CommandFieldValue::LiveParserArray(values) = &field.value {
                        return Some(values.clone());
                    }
                }
                None
            })
            .ok_or_else(|| "component command has no components array".to_string())?;

        let expected_count = bitmap.iter().filter(|enabled| **enabled).count();

        if components.len() != expected_count {
            return Err(format!(
                "component property count mismatch: bitmap={expected_count}, components={}",
                components.len()
            ));
        }

        // Property 1 must be evaluated first because it identifies the
        // object whose remaining properties are being initialized.
        let name_parser = components
            .first()
            .ok_or_else(|| "component array is empty".to_string())?;

        let name_value = self
            .evaluate_runtime(name_parser)
            .map_err(|e| format!("component PR_NAME evaluation failed: {e}"))?;

        let object_name = match name_value {
            EvalValue::String(name) => name,
            other => {
                return Err(format!(
                    "component PR_NAME must evaluate to String, got {other:?}"
                ));
            }
        };

        self.eval_context
            .register_object_with_kind(object_name.clone(), *cmd as u8);
        if *cmd == CommandType::Timer {
            self.timers.insert(
                object_name.clone(),
                TimerState {
                    armed_at_ms: self.now_ms,
                },
            );
        }
        self.eval_context.set_object_property(
            &object_name,
            0,
            EvalValue::String(object_name.clone()),
        );
        // PR_PRIORITY(12) 默认 0，脚本位图里的值稍后覆盖（见 patch_default_priority.py 说明）。
        self.eval_context
            .set_object_property(&object_name, 12, EvalValue::Int(0));
        // 同名对象被重新创建为非菜单组件时，要清掉旧的菜单种类。
        self.eval_context.set_menu_kind(
            &object_name,
            match cmd {
                CommandType::PrevMenuNew => Some(crate::menu_items::MenuKind::Prev),
                CommandType::Menu => Some(crate::menu_items::MenuKind::Text),
                _ => None,
            },
        );
        let mut logged_props = if scene_log_enabled() {
            vec![(0u8, EvalValue::String(object_name.clone()))]
        } else {
            Vec::new()
        };

        // Build the pending property list in the original bitmap order.
        //
        // A property may refer to a later property of this same object.
        // Such a property is deferred and retried after other properties
        // have had a chance to initialize their values.
        let mut pending: Vec<(u8, crate::lsb::LiveParser)> = Vec::new();
        let mut component_index = 0usize;

        for (bit_index, enabled) in bitmap.iter().enumerate() {
            if !enabled {
                continue;
            }

            let property_id = u8::try_from(bit_index)
                .map_err(|_| format!("invalid component property ID: {}", bit_index))?;

            let parser = components
                .get(component_index)
                .ok_or_else(|| "component array ended unexpectedly".to_string())?;

            if property_id != 0 {
                if property_id == 2 {
                    self.cinema_tasks.remove(&object_name); // 重新创建：从头播放
                    self.eval_context.reset_gauge(&object_name);
                }
                // 空参数 = 脚本没填。PARENT(1) 与 PRIORITY(12) 仍走原路径（挂当前屏 / 0）。
                if parser.entries.is_empty() && !matches!(property_id, 1 | 12) {
                    // 同名重建时顺带清掉旧值。
                    self.eval_context.remove_object_property(&object_name, property_id);
                } else {
                    pending.push((property_id, parser.clone()));
                }
            }

            component_index += 1;
        }

        if component_index != components.len() {
            return Err(format!(
                "component array consumption mismatch: consumed={component_index}, actual={}",
                components.len()
            ));
        }

        // Dependency-aware evaluation:
        //
        // Pass 1 evaluates properties in bitmap order.
        // If a property references a not-yet-initialized property, retain
        // it and retry after the other properties have been evaluated.
        //
        // Every successful value is committed immediately. This preserves
        // the existing behavior for ordinary backward references.
        //
        // If a complete pass makes no progress, return the original
        // evaluation error instead of silently inventing a default value.
        while !pending.is_empty() {
            let mut next_pending: Vec<(u8, crate::lsb::LiveParser, String)> = Vec::new();
            let mut made_progress = false;

            for (property_id, parser) in pending {
                match self.evaluate_runtime(&parser) {
                    Ok(value) => {
                        let value = if property_id == 12 && matches!(value, EvalValue::Null) {
                            EvalValue::Int(0)
                        } else if property_id == 1 && !matches!(value, EvalValue::String(_)) {
                            // 组件创建时 PR_PARENT 按字符串取值（CrySirror vm.rs:2802，A 级）：
                            // 非字符串查不到同名对象，挂到当前屏。回想缩略图即如此；
                            // 否则它们成为 Invalid，Flip Delete 永远回收不到。
                            EvalValue::String(Vec::new())
                        } else {
                            value
                        };
                        if scene_log_enabled() {
                            logged_props.push((property_id, value.clone()));
                        }
                        self.eval_context
                            .set_object_property(&object_name, property_id, value);
                        made_progress = true;
                    }
                    Err(error) => {
                        next_pending.push((property_id, parser, error.to_string()));
                    }
                }
            }

            if next_pending.is_empty() {
                break;
            }

            if !made_progress {
                let (property_id, _, error) = &next_pending[0];

                return Err(format!(
                    "component property {property_id:#04x} evaluation failed after dependency retries: {error}"
                ));
            }

            pending = next_pending
                .into_iter()
                .map(|(property_id, parser, _error)| (property_id, parser))
                .collect();
        }

        if scene_log_enabled() {
            log_scene_event(SceneEvent::ObjectCreate {
                page: page_index,
                pc: self.pc().map(|p| p.0).unwrap_or(usize::MAX),
                stack: self
                    .call_stack
                    .iter()
                    .map(|f| (f.caller_page, f.return_pc.0))
                    .collect(),
                command: format!("{:?}", cmd),
                name: object_name,
                props: logged_props,
            });
        }

        Ok(())
    }

    /// 执行 Wait。依据：原版 TComWait begin/tick（0x1983D0 / 0x198428），
    /// StopEvent 取值位于 0x19849C；Calc 在 tick 时重新求值，正 Time 跳过首 tick。
    /// CrySirror `tick_pending`（Wait 分支，原版 0x198428）：重算 Calc；为假则结束。
    /// 有正 Time 时先跳过一个 tick，之后按两个 tick 之间的虚拟 dt 倒计时；Time=0 不超时。
    ///
    /// 调用时机（证据 A：CrySirror `vm.rs:2078 run()` 的 2109–2118 行与 2158 行转述）：
    /// ① Wait 开始（begin，0x1983D0）后在同一次 run 循环内立刻 tick 一次，
    ///    所以 Calc 在开始时已为假的 Wait 不会产生 Waiting；
    /// ② 之后每个 VM tick（每次 `step`）tick 一次。
    fn tick_pending_wait(&mut self, mut wait: PendingWait) -> ProjectStepOutcome {
        let condition = match wait.calc.as_ref() {
            Some(calc) => match self.evaluate_runtime(calc).map(|value| value.truthy()) {
                Ok(value) => value,
                Err(error) => {
                    return self.block(format!(
                        "Wait Calc re-evaluation failed at page {} PC {}: {}",
                        wait.page, wait.pc.0, error
                    ));
                }
            },
            // CrySirror truthy_or(calc, true)：无 Calc 相当于 true。
            None => true,
        };

        if !condition {
            self.pending_wait = None;
            self.status = ProjectVmStatus::Running;
            self.total_executed = self.total_executed.saturating_add(1);
            self.advance_sequential(wait.page);
            return ProjectStepOutcome::Executed {
                page: wait.page,
                pc: wait.pc,
                command_type: CommandType::Wait,
            };
        }

        let now = self.now_ms;
        if wait.skip_ticks > 0 {
            wait.skip_ticks -= 1;
            wait.last_tick_ms = now;
        } else if wait.has_timeout && wait.remaining_ms > 0 {
            let dt = now.saturating_sub(wait.last_tick_ms);
            wait.remaining_ms = wait.remaining_ms.saturating_sub(dt);
            wait.last_tick_ms = now;
        }

        if wait.has_timeout && wait.remaining_ms == 0 && wait.skip_ticks == 0 {
            self.pending_wait = None;
            self.status = ProjectVmStatus::Running;
            self.total_executed = self.total_executed.saturating_add(1);
            self.advance_sequential(wait.page);
            return ProjectStepOutcome::Executed {
                page: wait.page,
                pc: wait.pc,
                command_type: CommandType::Wait,
            };
        }

        let deadline_ms = if !wait.has_timeout {
            u64::MAX
        } else {
            // 给宿主一个确定性的下一推进目标；首 tick 的 skip 由下一次 VM step 消耗。
            wait.last_tick_ms.saturating_add(wait.remaining_ms)
        };
        let out = ProjectStepOutcome::Waiting {
            page: wait.page,
            pc: wait.pc,
            deadline_ms,
            stop_event: wait.stop_event,
        };
        self.pending_wait = Some(wait);
        return out;
    }

    fn execute_wait(
        &mut self,
        page: usize,
        pc: VmPc,
        fields: &[crate::lsb::CommandField],
    ) -> ProjectStepOutcome {
        let parser_for = |field_name: &str| {
            fields.iter().find_map(|field| {
                if field.name == field_name {
                    if let CommandFieldValue::LiveParser(value) = &field.value {
                        return Some(value.clone());
                    }
                }
                None
            })
        };

        // CrySirror begin：Time 与 StopEvent 只在进入 Wait 时求值一次。
        let duration = match parser_for("Time") {
            Some(parser) => match self
                .evaluate_runtime(&parser)
                .and_then(|value| value.as_int())
            {
                Ok(value) => value.max(0) as u64,
                Err(error) => {
                    return self.block(format!(
                        "Wait Time evaluation failed at page {} PC {}: {}",
                        page, pc.0, error
                    ));
                }
            },
            None => {
                return self.block(format!(
                    "Wait has no Time LiveParser at page {} PC {}",
                    page, pc.0
                ));
            }
        };

        let stop_event = match parser_for("StopEvent") {
            Some(parser) if !parser.entries.is_empty() => {
                match self.evaluate_runtime(&parser).map(|value| value.truthy()) {
                    Ok(value) => value,
                    Err(error) => {
                        return self.block(format!(
                            "Wait StopEvent evaluation failed at page {} PC {}: {}",
                            page, pc.0, error
                        ));
                    }
                }
            }
            _ => false,
        };

        let calc = parser_for("Calc").filter(|parser| !parser.entries.is_empty());
        let wait = PendingWait {
            page,
            pc,
            calc,
            has_timeout: duration > 0,
            remaining_ms: duration,
            skip_ticks: u32::from(duration > 0),
            last_tick_ms: self.now_ms,
            stop_event,
        };
        self.pending_wait = Some(wait.clone());
        self.status = ProjectVmStatus::Waiting;

        // begin 之后立即 tick 一次（见 tick_pending_wait 的证据说明）。
        self.tick_pending_wait(wait)
    }

    /// PropMotion：创建有期限的任务；运动期间按 MoveType 连续插值，到期提交精确终值。
    /// Paused != 0 时任务以暂停状态创建（不累计时间，直到 set_motion_paused(false)）。
    fn execute_prop_motion(&mut self, fields: &[crate::lsb::CommandField]) -> Result<(), String> {
        let parser_for = |field_name: &str| {
            fields.iter().find_map(|field| {
                if field.name == field_name {
                    if let CommandFieldValue::LiveParser(value) = &field.value {
                        return Some(value.clone());
                    }
                }
                None
            })
        };

        let time_parser = parser_for("Time")
            .ok_or_else(|| "PropMotion command has no Time LiveParser".to_string())?;

        let duration_value = self
            .evaluate_runtime(&time_parser)
            .map_err(|e| format!("PropMotion Time evaluation failed: {e}"))?;

        let duration = duration_value
            .as_int()
            .map_err(|e| format!("PropMotion Time must be Int: {e}"))?;

        if duration < 0 {
            return Err(format!("PropMotion Time must be non-negative: {duration}"));
        }

        // 零时长没有活动生命周期，完全沿用 SetProp 的既有行为。
        if duration == 0 {
            return self.execute_set_prop(fields);
        }

        let name_parser = parser_for("Name")
            .ok_or_else(|| "PropMotion command has no Name LiveParser".to_string())?;
        // 匿名运动：Name 是空表达式（求值为 Null）。语料 4 处，全在 サムネイル準備（0032/0085），
        // 不能被 Exists 查询。推断：只播动画，不注册名字。
        let name_opt: Option<Vec<u8>> = match self
            .evaluate_runtime(&name_parser)
            .map_err(|e| format!("PropMotion Name evaluation failed: {e}"))?
        {
            EvalValue::String(value) => Some(value),
            EvalValue::Null => None,
            other => {
                return Err(format!("PropMotion Name must be String, got {:?}", other));
            }
        };

        let object_parser = parser_for("ObjName")
            .ok_or_else(|| "PropMotion command has no ObjName LiveParser".to_string())?;
        let property_parser = parser_for("ObjProp")
            .ok_or_else(|| "PropMotion command has no ObjProp LiveParser".to_string())?;
        let value_parser = parser_for("Value")
            .ok_or_else(|| "PropMotion command has no Value LiveParser".to_string())?;

        let object_name = self.evaluate_object_name(&object_parser)?;

        let property_value = self
            .evaluate_runtime(&property_parser)
            .map_err(|e| format!("PropMotion ObjProp evaluation failed: {e}"))?;
        let property_number = property_value
            .as_int()
            .map_err(|e| format!("PropMotion ObjProp must be Int: {e}"))?;
        let property = u8::try_from(property_number)
            .map_err(|_| format!("PropMotion ObjProp out of u8 range: {property_number}"))?;

        // 任务键：有名字用名字；匿名用 对象+属性（同一对象同一属性上的匿名运动互相覆盖）。
        let key: Vec<u8> = match &name_opt {
            Some(n) => n.clone(),
            None => {
                let mut k = b"\x00anon:".to_vec();
                k.extend_from_slice(&object_name);
                k.push(b':');
                k.extend_from_slice(property.to_string().as_bytes());
                k
            }
        };

        // 推断：同名任务仍在运行时，旧任务立即提交终值，再开始新任务（不丢写入，不阻塞）。
        // 依据：右移 PropMotion 前后没有 Wait，按住方向键时主循环会在运动期间再次发出同名任务。
        if let Some(old) = self.motion_tasks.remove(&key) {
            self.motion_name_collisions = self.motion_name_collisions.saturating_add(1);
            self.finish_motion_task(old);
        }

        let target_value = self
            .evaluate_runtime(&value_parser)
            .map_err(|e| format!("PropMotion Value evaluation failed: {e}"))?;

        if !self.eval_context.object_exists(&object_name) {
            if crate::vm_eval::host_stub_active() {
                crate::vm_eval::log_missing_set_target(&object_name, property);
                return Ok(());
            }
            return Err(format!(
                "PropMotion target object does not exist: {:?}",
                object_name
            ));
        }

        let move_type = match parser_for("MoveType") {
            Some(p) => self
                .evaluate_runtime(&p)
                .map_err(|e| format!("PropMotion MoveType evaluation failed: {e}"))?
                .as_int()
                .map_err(|e| format!("PropMotion MoveType must be Int: {e}"))?,
            None => 0,
        };
        // 旧版脚本（<= 0x6B）没有 Paused 字段：缺省为不暂停。
        let paused = match parser_for("Paused") {
            Some(p) => match self
                .evaluate_runtime(&p)
                .map_err(|e| format!("PropMotion Paused evaluation failed: {e}"))?
            {
                EvalValue::Bool(b) => b,
                EvalValue::Int(i) => i != 0,
                EvalValue::Null => false,
                other => {
                    return Err(format!(
                        "PropMotion Paused must be Bool/Int, got {:?}",
                        other
                    ))
                }
            },
            None => false,
        };
        if !(0..=2).contains(&move_type) {
            self.motion_stats.unknown_move_types += 1;
        }
        if paused {
            self.motion_stats.created_paused += 1;
        }
        let start_value = self
            .eval_context
            .get_object_property_explicit(&object_name, property)
            .cloned();
        match &start_value {
            None => self.motion_stats.no_start_value += 1,
            Some(v) if motion_value(v, &target_value, 0, 1, 2).is_none() => {
                self.motion_stats.non_numeric += 1
            }
            _ => {}
        }

        if name_opt.is_some() {
            self.eval_context.register_motion_name(key.clone());
        }
        self.motion_tasks.insert(
            key.clone(),
            MotionTask {
                name: key,
                object_name,
                property,
                target_value,
                start_value,
                duration_ms: duration as u64,
                elapsed_ms: 0,
                move_type,
                paused,
            },
        );

        Ok(())
    }

    /// GetProp 命令：ObjName/ObjProp 求值后，把属性当前值（含上游缺省值）存入 VarName。
    fn execute_get_prop(&mut self, fields: &[crate::lsb::CommandField]) -> Result<(), String> {
        let parser_for = |field_name: &str| {
            fields.iter().find_map(|field| {
                if field.name == field_name {
                    if let CommandFieldValue::LiveParser(value) = &field.value {
                        return Some(value.clone());
                    }
                }
                None
            })
        };
        let object_parser = parser_for("ObjName")
            .ok_or_else(|| "GetProp command has no ObjName LiveParser".to_string())?;
        let property_parser = parser_for("ObjProp")
            .ok_or_else(|| "GetProp command has no ObjProp LiveParser".to_string())?;
        let var_name = fields
            .iter()
            .find_map(|field| match (&field.name[..], &field.value) {
                ("VarName", CommandFieldValue::Bytes(b)) => Some(b.clone()),
                _ => None,
            })
            .ok_or_else(|| "GetProp command has no VarName".to_string())?;

        let object_name = self.evaluate_object_name(&object_parser)?;
        let property_number = self
            .evaluate_runtime(&property_parser)
            .map_err(|e| format!("GetProp ObjProp evaluation failed: {e}"))?
            .as_int()
            .map_err(|e| format!("GetProp ObjProp must be an integer: {e}"))?;
        let value = self
            .eval_context
            .get_prop_value(&object_name, property_number)
            .map_err(|e| format!("GetProp failed: {e}"))?;

        let value = self.eval_context.coerce_for_declared(&var_name, value);
        // 保留本地已验证的目标变量类型兼容转换。
        let value = match (self.eval_context.get(&var_name), value) {
            (Some(EvalValue::Bool(_)), EvalValue::String(s)) => EvalValue::Bool(!s.is_empty()),
            (Some(EvalValue::Bool(_)), EvalValue::Int(n)) => EvalValue::Bool(n != 0),
            (Some(EvalValue::Int(_)), EvalValue::Bool(b)) => EvalValue::Int(b as i64),
            (_, v) => v,
        };
        self.eval_context.set(var_name, value);
        Ok(())
    }

    fn execute_set_prop(&mut self, fields: &[crate::lsb::CommandField]) -> Result<(), String> {
        let parser_for = |field_name: &str| {
            fields.iter().find_map(|field| {
                if field.name == field_name {
                    if let CommandFieldValue::LiveParser(value) = &field.value {
                        return Some(value.clone());
                    }
                }
                None
            })
        };

        let object_parser = parser_for("ObjName")
            .ok_or_else(|| "SetProp command has no ObjName LiveParser".to_string())?;
        let property_parser = parser_for("ObjProp")
            .ok_or_else(|| "SetProp command has no ObjProp LiveParser".to_string())?;
        let value_parser = parser_for("Value")
            .ok_or_else(|| "SetProp command has no Value LiveParser".to_string())?;

        // 按脚本字段顺序求值：对象名、属性 ID、属性值。
        let object_name = self.evaluate_object_name(&object_parser)?;

        let property_value = self
            .evaluate_runtime(&property_parser)
            .map_err(|e| format!("SetProp ObjProp evaluation failed: {e}"))?;

        let property_number = property_value
            .as_int()
            .map_err(|e| format!("SetProp ObjProp must be an integer: {e}"))?;

        let property = u8::try_from(property_number)
            .map_err(|_| format!("SetProp property ID out of u8 range: {property_number}"))?;

        let value = self
            .evaluate_runtime(&value_parser)
            .map_err(|e| format!("SetProp Value evaluation failed: {e}"))?;

        if !self.eval_context.object_exists(&object_name) {
            // 探针模式：语料中约 30% 的 SetProp 目标从未由脚本创建（系统菜单、战斗 HUD 等），
            // 其创建者尚不明。这里记录并放行，不改变默认（非探针）行为。
            if crate::vm_eval::host_stub_active() {
                crate::vm_eval::log_missing_set_target(&object_name, property);
                if scene_log_enabled() {
                    log_scene_event(SceneEvent::SetProp {
                        name: object_name,
                        property,
                        value,
                        created: false,
                    });
                }
                return Ok(());
            }
            return Err(format!(
                "SetProp target object does not exist: {:?}",
                object_name
            ));
        }

        if scene_log_enabled() {
            log_scene_event(SceneEvent::SetProp {
                name: object_name.clone(),
                property,
                value: value.clone(),
                created: true,
            });
        }

        self.eval_context
            .set_object_property(&object_name, property, value);

        Ok(())
    }

    /// 完成 Flip：来屏成为 primary；Delete 时递归释放旧屏根对象，但保留 SaveCabinet。
    fn finish_flip(&mut self, flip: PendingFlip) -> ProjectStepOutcome {
        let incoming = flip.from_screen ^ 1;
        self.eval_context.set_primary_screen(incoming);

        if flip.delete_outgoing {
            let outgoing_roots = self.eval_context.objects_on_screen(flip.from_screen);
            for name in outgoing_roots {
                if self.eval_context.is_save_cabinet(&name) {
                    continue;
                }
                self.eval_context.delete_object_recursive(&name);
            }
        }

        self.status = ProjectVmStatus::Running;
        self.total_executed = self.total_executed.saturating_add(1);
        self.advance_sequential(flip.page);
        ProjectStepOutcome::Executed {
            page: flip.page,
            pc: flip.pc,
            command_type: CommandType::Flip,
        }
    }

    /// Flip begin：按 Act/Targets 移动 primary 根对象到 back，并创建虚拟时间中的 PendingFlip。
    /// 原版依据：0x19B124 开始、0x19AFF0 对象迁移、0x19B638 完成；wipe 绘制暂留给 W10。
    fn execute_flip(
        &mut self,
        page: usize,
        pc: VmPc,
        fields: &[crate::lsb::CommandField],
    ) -> ProjectStepOutcome {
        let parser_for = |field_name: &str| {
            fields
                .iter()
                .find_map(|field| match (&field.name[..], &field.value) {
                    (name, CommandFieldValue::LiveParser(parser)) if name == field_name => {
                        Some(parser.clone())
                    }
                    _ => None,
                })
        };
        let parsers_for = |field_name: &str| {
            fields
                .iter()
                .find_map(|field| match (&field.name[..], &field.value) {
                    (name, CommandFieldValue::LiveParserArray(parsers)) if name == field_name => {
                        Some(parsers.clone())
                    }
                    _ => None,
                })
        };

        let eval_int = |runtime: &mut Self, name: &str, default: i64| -> Result<i64, String> {
            match parser_for(name) {
                Some(parser) if !parser.entries.is_empty() => runtime
                    .evaluate_runtime(&parser)
                    .and_then(|value| value.as_int())
                    .map_err(|error| format!("Flip {name} evaluation failed: {error}")),
                _ => Ok(default),
            }
        };
        let eval_flag = |runtime: &mut Self, name: &str, default: bool| -> Result<bool, String> {
            match parser_for(name) {
                Some(parser) if !parser.entries.is_empty() => runtime
                    .evaluate_runtime(&parser)
                    .map(|value| value.truthy())
                    .map_err(|error| format!("Flip {name} evaluation failed: {error}")),
                _ => Ok(default),
            }
        };

        let result = (|| -> Result<PendingFlip, String> {
            let mut wipe = eval_int(self, "Wipe", 0)?;
            if !(0..=0x26).contains(&wipe) {
                wipe = 0;
            }
            let time_ms = eval_int(self, "Time", 1)?.max(1) as u64;
            let reverse = eval_flag(self, "Reverse", false)?;
            let act = eval_int(self, "Act", 0)?;
            let delete_outgoing = eval_flag(self, "Delete", false)?;
            let stop_event = eval_flag(self, "StopEvent", false)?;

            let mut targets = Vec::new();
            for parser in parsers_for("Targets").unwrap_or_default() {
                if parser.entries.is_empty() {
                    continue;
                }
                let value = self
                    .evaluate_runtime(&parser)
                    .map_err(|error| format!("Flip Targets evaluation failed: {error}"))?;
                let EvalValue::String(bytes) = value else {
                    return Err(format!(
                        "Flip Targets must evaluate to String, got {value:?}"
                    ));
                };
                targets.extend(
                    bytes
                        .split(|byte| *byte == b'\n')
                        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
                        .filter(|line| !line.is_empty())
                        .map(|line| line.to_vec()),
                );
            }

            let mut params = [0i64; 2];
            for (index, parser) in parsers_for("Param")
                .unwrap_or_default()
                .iter()
                .take(2)
                .enumerate()
            {
                if !parser.entries.is_empty() {
                    params[index] = self
                        .evaluate_runtime(parser)
                        .and_then(|value| value.as_int())
                        .map_err(|error| {
                            format!("Flip Param[{index}] evaluation failed: {error}")
                        })?;
                }
            }
            let source = match parser_for("Source") {
                Some(parser) if !parser.entries.is_empty() => match self
                    .evaluate_runtime(&parser)
                    .map_err(|error| {
                    format!("Flip Source evaluation failed: {error}")
                })? {
                    EvalValue::String(value) => value,
                    other => return Err(format!("Flip Source must be String, got {other:?}")),
                },
                _ => Vec::new(),
            };
            if wipe == 19 && source.is_empty() {
                return Err("Flip Shadow wipe (19) requires a non-empty Source mask".into());
            }

            let from_screen = self.eval_context.primary_screen();
            if act == 0 || act == 1 {
                let movers = self
                    .eval_context
                    .objects_on_screen(from_screen)
                    .into_iter()
                    .filter(|name| {
                        let listed = targets.iter().any(|target| target == name);
                        if act == 1 {
                            listed
                        } else {
                            !listed
                        }
                    })
                    .collect::<Vec<_>>();
                for name in movers {
                    self.eval_context
                        .move_object_to_screen(&name, from_screen ^ 1);
                }
            }

            Ok(PendingFlip {
                page,
                pc,
                from_screen,
                wipe,
                duration_ms: if wipe == 0 { 0 } else { time_ms },
                elapsed_ms: 0,
                reverse,
                delete_outgoing,
                params,
                source,
                stop_event,
            })
        })();

        let flip = match result {
            Ok(flip) => flip,
            Err(reason) => return self.block(format!("Flip at page {page} PC {}: {reason}", pc.0)),
        };
        let deadline_ms = self.now_ms.saturating_add(flip.duration_ms);
        let stop_event = flip.stop_event;
        self.pending_flip = Some(flip);
        self.status = ProjectVmStatus::Waiting;
        ProjectStepOutcome::Waiting {
            page,
            pc,
            deadline_ms,
            stop_event,
        }
    }

    /// SaveCabinet / LoadCabinet：components[0] = 存放柜名，Act，Targets。语义见 src/cabinet.rs。
    fn execute_cabinet(
        &mut self,
        save: bool,
        fields: &[crate::lsb::CommandField],
    ) -> Result<(), String> {
        let components = fields
            .iter()
            .find_map(|f| match (&f.name[..], &f.value) {
                ("components", CommandFieldValue::LiveParserArray(v)) => Some(v.clone()),
                _ => None,
            })
            .ok_or_else(|| "Cabinet command has no components array".to_string())?;
        let name_parser = components
            .first()
            .ok_or_else(|| "Cabinet command components empty".to_string())?;
        let cabinet = self.evaluate_object_name(name_parser)?;

        let act_parser = fields
            .iter()
            .find_map(|f| match (&f.name[..], &f.value) {
                ("Act", CommandFieldValue::LiveParser(p)) => Some(p.clone()),
                _ => None,
            })
            .ok_or_else(|| "Cabinet command has no Act".to_string())?;
        let act = match self
            .evaluate_runtime(&act_parser)
            .map_err(|e| format!("Cabinet Act evaluation failed: {e}"))?
        {
            EvalValue::Bool(b) => b,
            EvalValue::Int(i) => i != 0,
            other => return Err(format!("Cabinet Act must be Bool/Int, got {:?}", other)),
        };

        let target_parsers = fields
            .iter()
            .find_map(|f| match (&f.name[..], &f.value) {
                ("Targets", CommandFieldValue::LiveParserArray(v)) => Some(v.clone()),
                _ => None,
            })
            .ok_or_else(|| "Cabinet command has no Targets".to_string())?;
        let mut targets: Vec<Vec<u8>> = Vec::new();
        for p in &target_parsers {
            targets.push(self.evaluate_object_name(p)?);
        }

        let moved = if save {
            self.cabinets
                .save(&mut self.eval_context, &cabinet, act, &targets)?
        } else {
            self.cabinets
                .load(&mut self.eval_context, &cabinet, act, &targets)?
        };
        if scene_log_enabled() {
            log_scene_event(SceneEvent::Command {
                page: 0,
                pc: 0,
                command: format!(
                    "{}Cabinet {} act={} moved={}",
                    if save { "Save" } else { "Load" },
                    String::from_utf8_lossy(&cabinet),
                    act,
                    moved.len()
                ),
            });
        }
        Ok(())
    }

    fn execute_object_delete(&mut self, fields: &[crate::lsb::CommandField]) -> Result<(), String> {
        let parser = fields
            .iter()
            .find_map(|field| {
                if field.name == "Name" {
                    if let CommandFieldValue::LiveParser(value) = &field.value {
                        return Some(value.clone());
                    }
                }
                None
            })
            .ok_or_else(|| "ObjDel command has no Name LiveParser".to_string())?;

        let name = self.evaluate_object_name(&parser)?;
        let mut to_delete = vec![name];
        let mut idx = 0usize;
        while idx < to_delete.len() {
            let parent = to_delete[idx].clone();
            idx += 1;
            let children: Vec<Vec<u8>> = self
                .eval_context
                .object_children(&parent)
                .into_iter()
                .filter(|child| !to_delete.contains(child))
                .collect();
            to_delete.extend(children);
        }
        for obj in to_delete {
            if self.eval_context.delete_object(&obj) && scene_log_enabled() {
                let pc = self.pc().map(|p| p.0).unwrap_or(usize::MAX);
                let stack = self
                    .call_stack
                    .iter()
                    .map(|f| (f.caller_page, f.return_pc.0))
                    .collect();
                log_scene_event(SceneEvent::ObjectDelete {
                    name: obj,
                    pc,
                    stack,
                });
            }
        }
        Ok(())
    }

    /// 按组件事件回调字符串（如 `path\page.lsc:ラベル`）压入调用栈并跳转到目标标签。
    pub fn invoke_event_target(&mut self, target_spec: &[u8]) -> Result<(), String> {
        self.invoke_event_target_with_params(target_spec, Vec::new())
    }

    /// 通用事件入口：对象 `object` 的回调属性 `prop`（PR_ON*）有目标时，设置 @Sender 并压帧跳转到目标标签。
    /// Ok(true) = 已触发；Ok(false) = 该对象没有这个回调（属性缺失或为空）；Err = 目标无法解析。
    pub fn emit_event(
        &mut self,
        object: &[u8],
        prop: u8,
        params: Vec<EvalValue>,
    ) -> Result<bool, String> {
        if self.closing {
            return Ok(false);
        }
        if self.event_delivery_stopped() {
            return Err("event delivery is paused by the active Wait StopEvent flag".into());
        }
        let target = match self.eval_context.get_object_property(object, prop) {
            Some(EvalValue::String(t)) if !t.is_empty() => t.clone(),
            _ => return Ok(false),
        };
        let sender_before = self.eval_context.get(b"@Sender").cloned();
        self.eval_context
            .set(b"@Sender".to_vec(), EvalValue::String(object.to_vec()));
        let was_waiting = self.status == ProjectVmStatus::Waiting;
        if let Err(e) = self.invoke_event_target_with_params(&target, params) {
            match sender_before {
                Some(v) => self.eval_context.set(b"@Sender".to_vec(), v),
                None => {
                    self.eval_context.remove(b"@Sender");
                }
            }
            return Err(e);
        }
        // 推断：@Sender 只在回调执行期间有效。证据：存档确认框的按钮回调（ボタン押下）返回后，
        // セーブ.lsb pc34/37/40 仍把 @Sender 当作 セーブメニュー 读写 PR_TEXT/选中项。
        self.sender_restore
            .push((self.call_stack.len(), sender_before));
        // 在 Waiting 期间触发的回调：挂起等待，回调返回后恢复（返回地址就是 Wait 命令本身，不能重新执行它）。
        if was_waiting {
            if let Some(wait) = self.pending_wait.take() {
                self.resume_waits.push((self.call_stack.len(), wait));
            } else if let Some(flip) = self.pending_flip.take() {
                self.resume_flips.push((self.call_stack.len(), flip));
            }
        }
        // 推断：PR_AUTOSCRAP 为真的对象在事件回调返回后自行销毁。
        // 证据：0108 ■選択実行 pc23/25 创建 選択メニュー 时 PR_AUTOSCRAP(71)=Flag 1，而它的 ONSELECT 回调（決定）
        // 只写 選択値/選択番号 不删菜单；脚本的 `While Exists("選択メニュー")` 必须靠菜单自己消失才能结束。
        if self.timer_flag(object, TIMER_PR_AUTOSCRAP) {
            self.scrap_on_return
                .push((self.call_stack.len(), object.to_vec()));
        }
        Ok(true)
    }

    /// 与 invoke_event_target 相同，但把 params 作为回调的 @ParamStr（@ParamCount = 个数）。
    pub fn invoke_event_target_with_params(
        &mut self,
        target_spec: &[u8],
        params: Vec<EvalValue>,
    ) -> Result<(), String> {
        let mut colon = None;
        let mut i = 0usize;
        while i < target_spec.len() {
            let b = target_spec[i];
            if matches!(b, 0x81..=0x9F | 0xE0..=0xFC) && i + 1 < target_spec.len() {
                i += 2;
                continue;
            }
            if b == b':' {
                colon = Some(i);
            }
            i += 1;
        }
        // 推断：没有 ':' 的目标是整页路径，从页首（PC 0）执行。
        // 证据：0108 ■選択実行 pc23/25 创建 選択メニュー 时 PR_ONSELECT 是 "ノベルシステム\\選択メニュー\\選択.lsc"（没有标签），
        // 真实游戏里该菜单能正常选择；按钮的 PR_ONNOTIFY 也有同样写法。
        let (mut page_path, label_part): (Vec<u8>, &[u8]) = match colon {
            Some(c) => (target_spec[..c].to_vec(), &target_spec[c + 1..]),
            None => (target_spec.to_vec(), &b"0"[..]),
        };
        if page_path.len() >= 4 && page_path[page_path.len() - 4..].eq_ignore_ascii_case(b".lsc") {
            let n = page_path.len();
            page_path[n - 1] = b'b';
        }
        let to_page = if page_path.is_empty() {
            self.current_page
        } else {
            self.project
                .resolve_jump_target(self.current_page, &page_path)?
        };
        // 先按标签名查找：标签名是 8 位十六进制，可能全由数字组成（如 00000443），
        // 不能当十进制 pc 解析（旧实现会把 "00000443" 当成 pc 443，回调落到无关代码，
        // 例如敌方血量框的“删除”定时器回调跳进回復弹字分派）。
        // 只有标签不存在时才把纯数字当作 pc（没有 ':' 的整页目标用 "0"，即页首）。
        let target_pc = match self.project.pages[to_page].find_label(label_part) {
            Some(pc) => pc,
            None => match std::str::from_utf8(label_part)
                .ok()
                .and_then(|s| s.parse::<usize>().ok())
            {
                Some(n) => n,
                None => {
                    return Err(format!("event label not found: {}", hex_bytes(label_part)));
                }
            },
        };
        let count = self.project.pages[to_page].program.instruction_count();
        if target_pc >= count {
            return Err(format!("event target PC out of range: {}", target_pc));
        }

        let previous_param_str = self.eval_context.get(b"@ParamStr").cloned();
        let previous_param_count = self.eval_context.get(b"@ParamCount").cloned();
        let previous_result = self.eval_context.get(b"@Result").cloned();
        let param_count = params.len() as i64;
        self.eval_context
            .set(b"@ParamStr".to_vec(), EvalValue::Array(params));
        self.eval_context
            .set(b"@ParamCount".to_vec(), EvalValue::Int(param_count));
        self.eval_context.set(b"@Result".to_vec(), EvalValue::Null);

        self.call_stack.push(VmCallFrame {
            caller_page: self.current_page,
            return_pc: self.pc,
            result: Vec::new(),
            params: Vec::new(),
            param_values: Vec::new(),
            previous_param_str,
            previous_param_count,
            previous_result,
        });
        self.sync_stack_count();
        self.current_page = to_page;
        self.pc = VmPc(target_pc);
        self.status = ProjectVmStatus::Running;
        self.blocked_reason = None;
        Ok(())
    }

    /// 宿主侧发现无法继续时（例如菜单回调无法分派）把 VM 标成阻塞，让原因出现在 blocked 报告里，而不是空转。
    pub fn report_block(&mut self, reason: String) {
        self.status = ProjectVmStatus::Blocked;
        self.blocked_reason = Some(reason);
    }

    pub fn clear_block(&mut self) {
        if self.status == ProjectVmStatus::Blocked {
            self.status = ProjectVmStatus::Running;
            self.blocked_reason = None;
        }
    }

    fn block(&mut self, reason: String) -> ProjectStepOutcome {
        self.status = ProjectVmStatus::Blocked;
        self.blocked_reason = Some(reason.clone());

        ProjectStepOutcome::Blocked { reason }
    }

    fn advance_sequential(&mut self, page: usize) {
        let count = self.project.pages[page].program.instruction_count();
        let next = self.pc.0.saturating_add(1);

        if next >= count {
            if self.call_stack.is_empty() {
                self.status = ProjectVmStatus::Halted;
            } else {
                let from_pc = self.pc;
                let _ = self.restore_call_frame(page, from_pc);
            }
        } else {
            self.pc = VmPc(next);
            self.status = ProjectVmStatus::Running;
        }
    }

    fn restore_call_frame(
        &mut self,
        from_page: usize,
        from_pc: VmPc,
    ) -> Option<ProjectStepOutcome> {
        let returned_value = self
            .eval_context
            .get(b"@Result")
            .cloned()
            .unwrap_or(EvalValue::Null);

        let frame = self.call_stack.pop()?;
        self.sync_stack_count();

        match frame.previous_param_str {
            Some(value) => self.eval_context.set(b"@ParamStr".to_vec(), value),
            None => {
                self.eval_context.remove(b"@ParamStr");
            }
        }

        match frame.previous_param_count {
            Some(value) => self.eval_context.set(b"@ParamCount".to_vec(), value),
            None => {
                self.eval_context.remove(b"@ParamCount");
            }
        }

        match frame.previous_result {
            Some(value) => self.eval_context.set(b"@Result".to_vec(), value),
            None => {
                self.eval_context.remove(b"@Result");
            }
        }

        // 被弹出帧的深度 = 弹出后的长度 + 1：先恢复它声明过的局部变量，再把返回值写进调用者的变量。
        let popped_depth = self.call_stack.len() + 1;
        while self
            .local_shadows
            .last()
            .is_some_and(|(depth, _, _, _)| *depth >= popped_depth)
        {
            if let Some((_, name, previous, previous_type)) = self.local_shadows.pop() {
                match previous {
                    Some(value) => self.eval_context.set(name.clone(), value),
                    None => {
                        self.eval_context.remove(&name);
                    }
                }
                self.eval_context
                    .restore_declared_type(&name, previous_type);
            }
        }

        if !frame.result.is_empty() {
            self.eval_context.set(frame.result, returned_value);
        }

        let to_page = frame.caller_page;
        let target = frame.return_pc;
        let caller_count = self.project.pages[to_page].program.instruction_count();

        self.current_page = to_page;
        self.pc = target;
        self.status = if target.0 >= caller_count {
            ProjectVmStatus::Halted
        } else {
            ProjectVmStatus::Running
        };

        Some(ProjectStepOutcome::Returned {
            from_page,
            from: from_pc,
            to_page,
            target,
        })
    }

    /// 执行一条指令。
    ///
    /// 当前只实现：
    /// - 普通指令顺序推进
    /// - Jump Calc=0
    /// - Jump Calc=1
    /// - 本地 Jump
    /// - 跨页面 Jump
    ///
    /// 未识别的条件表达式会阻塞，不会猜测执行分支。
    pub fn step(&mut self) -> ProjectStepOutcome {
        let trace_page = self.current_page;
        let trace_pc = self.pc.0;
        let outcome = self.step_inner();
        if self.trace_enabled {
            self.capture_trace_frame(trace_page, trace_pc, &outcome);
        }
        outcome
    }

    fn step_inner(&mut self) -> ProjectStepOutcome {
        if let Some(request) = self.pending_save_screen.clone() {
            return ProjectStepOutcome::SaveScreenRequested { request };
        }
        if let Some(request) = self.pending_file_dialog.clone() {
            return ProjectStepOutcome::FileDialogRequested { request };
        }
        if self.status == ProjectVmStatus::Halted {
            return ProjectStepOutcome::Halted;
        }

        if self.status == ProjectVmStatus::Blocked {
            return ProjectStepOutcome::Blocked {
                reason: self
                    .blocked_reason
                    .clone()
                    .unwrap_or_else(|| "runtime blocked".to_string()),
            };
        }

        while self
            .resume_waits
            .last()
            .is_some_and(|(depth, _)| self.call_stack.len() < *depth)
        {
            if let Some((_, wait)) = self.resume_waits.pop() {
                self.pending_wait = Some(wait);
                self.status = ProjectVmStatus::Waiting;
            }
        }

        while self
            .resume_flips
            .last()
            .is_some_and(|(depth, _)| self.call_stack.len() < *depth)
        {
            if let Some((_, flip)) = self.resume_flips.pop() {
                self.pending_flip = Some(flip);
                self.status = ProjectVmStatus::Waiting;
            }
        }

        while self
            .sender_restore
            .last()
            .is_some_and(|(depth, _)| self.call_stack.len() < *depth)
        {
            if let Some((_, previous)) = self.sender_restore.pop() {
                match previous {
                    Some(value) => self.eval_context.set(b"@Sender".to_vec(), value),
                    None => {
                        self.eval_context.remove(b"@Sender");
                    }
                }
            }
        }

        while self
            .scrap_on_return
            .last()
            .is_some_and(|(depth, _)| self.call_stack.len() < *depth)
        {
            if let Some((_, name)) = self.scrap_on_return.pop() {
                self.eval_context.delete_object(&name);
            }
        }

        if self.timers_enabled
            && (self.status == ProjectVmStatus::Running
                || (self.status == ProjectVmStatus::Waiting && !self.timer_fire_queue.is_empty()))
        {
            if let Some(outcome) = self.dispatch_due_timer(true) {
                return outcome;
            }
        }

        // Pending::Flip：advance_time 推进 elapsed；到期 tick 执行 finish_flip。
        if self.status == ProjectVmStatus::Waiting {
            if let Some(flip) = self.pending_flip.clone() {
                if flip.elapsed_ms >= flip.duration_ms {
                    self.pending_flip = None;
                    return self.finish_flip(flip);
                }
                return ProjectStepOutcome::Waiting {
                    page: flip.page,
                    pc: flip.pc,
                    deadline_ms: self
                        .now_ms
                        .saturating_add(flip.duration_ms.saturating_sub(flip.elapsed_ms)),
                    stop_event: flip.stop_event,
                };
            }
        }

        // CrySirror tick_pending：每个 VM tick 都重算 Calc；正 Time 先跳过一个 tick，
        // 之后只扣除两个 Wait tick 之间的虚拟 dt。Time=0 不做超时判断。
        if self.status == ProjectVmStatus::Waiting {
            if let Some(wait) = self.pending_wait.clone() {
                return self.tick_pending_wait(wait);
            }

            // 防御性恢复：Waiting 不应在没有 PendingWait 时出现。
            self.status = ProjectVmStatus::Running;
        }

        let page_index = self.current_page;
        let executed_pc = self.pc;

        let instruction = match self.project.pages[page_index].program.instruction(self.pc) {
            Some(instruction) => instruction.clone(),
            None => {
                self.status = ProjectVmStatus::Halted;
                return ProjectStepOutcome::Halted;
            }
        };

        let command_type = instruction.header.command_type.clone();

        if scene_log_enabled()
            && command_trace_hit(&self.project.pages[page_index].basename, executed_pc.0)
        {
            log_scene_event(SceneEvent::Command {
                page: page_index,
                pc: executed_pc.0,
                command: format!("{:?}", command_type),
            });
        }

        if command_type == CommandType::Jump {
            return self.execute_jump(page_index, executed_pc, &instruction.fields);
        }

        if command_type == CommandType::Call {
            return self.execute_call(page_index, executed_pc, &instruction.fields);
        }

        if command_type == CommandType::Terminate {
            return self.execute_terminate(page_index, executed_pc);
        }

        if command_type == CommandType::Exit {
            return self.execute_exit(page_index, executed_pc, &instruction.fields);
        }

        if command_type == CommandType::Flip {
            return self.execute_flip(page_index, executed_pc, &instruction.fields);
        }

        if command_type == CommandType::VarNew {
            return self.execute_var_new(page_index, executed_pc, &instruction.fields);
        }

        if command_type == CommandType::VarDel {
            return self.execute_var_del(page_index, executed_pc, &instruction.fields);
        }

        if command_type == CommandType::Calc {
            return self.execute_calc(page_index, executed_pc, &instruction.fields);
        }

        if command_type == CommandType::If {
            return self.execute_if_chain(page_index, executed_pc);
        }

        if matches!(command_type, CommandType::Elseif | CommandType::Else) {
            return self.execute_skip_chain(page_index, executed_pc);
        }

        if command_type == CommandType::Wait {
            return self.execute_wait(page_index, executed_pc, &instruction.fields);
        }

        if command_type == CommandType::GameSave {
            return self.execute_game_save(page_index, executed_pc, &instruction.fields);
        }

        if command_type == CommandType::GameLoad {
            return self.execute_game_load(page_index, executed_pc, &instruction.fields);
        }

        match command_type {
            CommandType::TextIns => {
                return self.execute_text_ins(page_index, executed_pc, &instruction.fields)
            }
            CommandType::WhileInit => {
                return self.execute_while_init(page_index, executed_pc, &instruction.fields)
            }
            CommandType::While => {
                return self.execute_while(page_index, executed_pc, &instruction.fields)
            }
            CommandType::WhileLoop => {
                return self.execute_while_loop(page_index, executed_pc, &instruction.fields)
            }
            CommandType::Break | CommandType::Continue => {
                return self.execute_break_continue(page_index, executed_pc, command_type)
            }
            _ => {}
        }

        if command_type == CommandType::CallHist {
            return self.block(format!(
                "CallHist requires history UI support at page {} PC {}",
                page_index, executed_pc.0
            ));
        }

        // 组件创建和 ObjDel 共享同一个项目级对象注册表。
        // 宿主内置对象：空名 与 \x01（语义未知，仅保证 SetProp 可写入）。
        for host_obj in [Vec::new(), vec![1u8]] {
            if !self.eval_context.object_exists(&host_obj) {
                self.eval_context.register_object(host_obj);
            }
        }

        let lifecycle_result = match command_type {
            CommandType::ObjDel => self.execute_object_delete(&instruction.fields),
            CommandType::SetProp => self.execute_set_prop(&instruction.fields),
            CommandType::GetProp => self.execute_get_prop(&instruction.fields),
            // PropMotion：把对象属性在 Time 毫秒内渐变到 Value。本 VM 没有时间/动画模型，
            // 所以直接把终值一次写入（字段 ObjName/ObjProp/Value 与 SetProp 相同；语料 417 处，Paused 全是 0 或缺省，
            // 即都是立即开始）。Time/MoveType/Name 暂不使用：成对的往返动画（如画面抖动）最终状态一致，
            // 但中间帧、以及“等动画结束”的时序没有模拟。以前这条命令是静默空操作，主人公的 PR_LEFT/TOP 因此永远不更新。
            CommandType::PropMotion => self.execute_prop_motion(&instruction.fields),
            CommandType::SaveCabinet | CommandType::LoadCabinet => self.execute_cabinet(
                command_type == CommandType::SaveCabinet,
                &instruction.fields,
            ),
            _ if is_component_creation_command(&command_type) => self.execute_component_creation(
                page_index,
                &command_type,
                instruction.header.type_id as usize,
                &instruction.fields,
            ),
            _ => {
                if scene_log_enabled()
                    && matches!(
                        command_type,
                        CommandType::Flip
                            | CommandType::TextClr
                            | CommandType::MenuClose
                            | CommandType::MediaPlay
                            | CommandType::MovieStop
                    )
                {
                    log_scene_event(SceneEvent::Command {
                        page: page_index,
                        pc: executed_pc.0,
                        command: format!("{:?}", command_type),
                    });
                }
                Ok(())
            }
        };

        if let Err(reason) = lifecycle_result {
            return self.block(reason);
        }

        self.total_executed = self.total_executed.saturating_add(1);

        self.advance_sequential(page_index);

        ProjectStepOutcome::Executed {
            page: page_index,
            pc: executed_pc,
            command_type,
        }
    }

    /// 执行普通脚本调用。
    ///
    /// 当前只支持已识别的常量 Calc=0 / Calc=1。
    /// 参数表达式暂时原样保存在调用帧中。
    /// 执行普通脚本调用。
    ///
    /// 参数在调用者上下文中求值。
    /// 被调用脚本通过 @ParamStr[n] 读取参数，通过 @Result 返回结果。
    /// 执行变量声明。
    /// Scope 生命周期暂不推断。
    fn execute_var_new(
        &mut self,
        page: usize,
        pc: VmPc,
        fields: &[crate::lsb::CommandField],
    ) -> ProjectStepOutcome {
        let mut name: Option<Vec<u8>> = None;
        let mut type_id: Option<u8> = None;
        let mut init: Option<&LiveParser> = None;
        let mut scope: Option<u8> = None;

        for field in fields {
            match (field.name, &field.value) {
                ("Name", CommandFieldValue::Bytes(value)) => name = Some(value.clone()),
                ("Type", CommandFieldValue::U8(value)) => type_id = Some(*value),
                ("InitVal", CommandFieldValue::LiveParser(value)) => init = Some(value),
                ("Scope", CommandFieldValue::U8(value)) => scope = Some(*value),
                _ => {}
            }
        }

        let name = match name {
            Some(value) if !value.is_empty() => value,
            _ => return self.block(format!("VarNew missing Name at page {} PC {}", page, pc.0)),
        };

        let type_id = match type_id {
            Some(value) => value,
            None => return self.block(format!("VarNew missing Type at page {} PC {}", page, pc.0)),
        };

        let default_value = match type_id {
            0 => EvalValue::Null,
            1 => EvalValue::Int(0),
            2 => EvalValue::Float80([0; 10]),
            3 => EvalValue::Bool(false),
            4 => EvalValue::String(Vec::new()),
            other => {
                return self.block(format!(
                    "VarNew unsupported Type {} at page {} PC {}",
                    other, page, pc.0
                ))
            }
        };

        let value = match init {
            Some(parser) if !parser.entries.is_empty() => match self.evaluate_runtime(parser) {
                Ok(value) => value,
                Err(error) => {
                    return self.block(format!(
                        "VarNew initializer failed at page {} PC {}: {}",
                        page, pc.0, error
                    ))
                }
            },
            _ => default_value,
        };

        // Save the caller's declaration type before the local declaration shadows it.
        let previous_declared_type = self.eval_context.declared_type(&name);
        self.eval_context.declare_type(&name, type_id);
        let value = crate::vm_eval::coerce_float_for_type(type_id, value);
        // 推断：Scope=2 是例程内的局部变量，随调用帧返回恢复成进入前的值（见本文件 local_shadows）。
        if scope == Some(2) {
            let depth = self.call_stack.len();
            if depth > 0
                && !self
                    .local_shadows
                    .iter()
                    .any(|(d, n, _, _)| *d == depth && *n == name)
            {
                let previous = self.eval_context.get(&name).cloned();
                self.local_shadows
                    .push((depth, name.clone(), previous, previous_declared_type));
            }
        }
        self.eval_context.set(name, value);
        self.total_executed = self.total_executed.saturating_add(1);
        self.advance_sequential(page);

        ProjectStepOutcome::Executed {
            page,
            pc,
            command_type: CommandType::VarNew,
        }
    }

    /// 删除变量绑定。
    fn execute_var_del(
        &mut self,
        page: usize,
        pc: VmPc,
        fields: &[crate::lsb::CommandField],
    ) -> ProjectStepOutcome {
        let name = fields.iter().find_map(|field| {
            if field.name == "Name" {
                if let CommandFieldValue::Bytes(value) = &field.value {
                    return Some(value.clone());
                }
            }
            None
        });

        let name = match name {
            Some(value) if !value.is_empty() => value,
            _ => return self.block(format!("VarDel missing Name at page {} PC {}", page, pc.0)),
        };

        self.eval_context.remove(&name);
        self.total_executed = self.total_executed.saturating_add(1);
        self.advance_sequential(page);

        ProjectStepOutcome::Executed {
            page,
            pc,
            command_type: CommandType::VarDel,
        }
    }

    /// 执行表达式命令。
    fn execute_calc(
        &mut self,
        page: usize,
        pc: VmPc,
        fields: &[crate::lsb::CommandField],
    ) -> ProjectStepOutcome {
        let calc = fields.iter().find_map(|field| {
            if field.name == "Calc" {
                if let CommandFieldValue::LiveParser(value) = &field.value {
                    return Some(value.clone());
                }
            }
            None
        });

        let calc = match calc {
            Some(value) => value,
            None => {
                return self.block(format!(
                    "Calc missing expression at page {} PC {}",
                    page, pc.0
                ))
            }
        };

        let file_dialog_resume = self
            .file_dialog_continuation
            .take()
            .map(|continuation| (continuation, self.file_dialog_response.take()));
        let file_dialog_resume = match file_dialog_resume {
            Some((continuation, Some(selected_path))) => Some((continuation, selected_path)),
            Some((continuation, None)) => {
                self.file_dialog_continuation = Some(continuation);
                return self.block("file dialog continuation has no host response".into());
            }
            None => None,
        };
        let continuation = self.save_screen_continuation.take();
        self.eval_context.set_delete_stack_enabled(true);
        let progress = {
            let mut evaluator = LiveEvaluator::new(&mut self.eval_context);
            match file_dialog_resume {
                Some((continuation, selected_path)) => {
                    evaluator.evaluate_resumable_file_dialog(&calc, continuation, selected_path)
                }
                None => evaluator.evaluate_resumable(
                    &calc,
                    continuation,
                    self.pending_save_screen.is_none(),
                ),
            }
        };
        self.eval_context.set_delete_stack_enabled(false);
        self.apply_pending_delete_stack_requests();

        match progress {
            Ok(EvalProgress::HostRequest {
                request,
                continuation,
            }) => {
                self.save_screen_continuation = Some(continuation);
                self.pending_save_screen = Some(request.clone());
                ProjectStepOutcome::SaveScreenRequested { request }
            }
            Ok(EvalProgress::FileDialogRequested {
                request,
                continuation,
            }) => {
                self.file_dialog_continuation = Some(continuation);
                self.pending_file_dialog = Some(request.clone());
                ProjectStepOutcome::FileDialogRequested { request }
            }
            Ok(EvalProgress::Complete(_)) => {
                self.pending_save_screen = None;
                self.save_screen_continuation = None;
                self.file_dialog_continuation = None;
                self.pending_file_dialog = None;
                self.file_dialog_response = None;
                self.total_executed = self.total_executed.saturating_add(1);
                self.advance_sequential(page);
                ProjectStepOutcome::Executed {
                    page,
                    pc,
                    command_type: CommandType::Calc,
                }
            }
            Err(error) => self.block(format!(
                "Calc evaluation failed at page {} PC {}: {}",
                page, pc.0, error
            )),
        }
    }

    /// 完成当前 SaveScreen 宿主请求。截图字节按脚本提供的 CP932 路径写入虚拟文件系统。
    /// 完成后下一次 step() 会从原 Calc 的 SaveScreen 之后继续。
    pub fn complete_save_screen(&mut self, data: &[u8]) -> Result<(), VmProjectError> {
        let request = self
            .pending_save_screen
            .take()
            .ok_or_else(|| VmProjectError("no pending SaveScreen request".into()))?;
        if self.save_screen_continuation.is_none() {
            self.pending_save_screen = Some(request);
            return Err(VmProjectError("SaveScreen continuation is missing".into()));
        }
        crate::memory_db::add_file(&request.path, data);
        Ok(())
    }

    pub fn pending_save_screen(&self) -> Option<&SaveScreenRequest> {
        self.pending_save_screen.as_ref()
    }

    /// 完成当前 SelectOpenFile / SelectSaveFile / SelectDirectory 请求；None 表示取消。
    pub fn complete_file_dialog(
        &mut self,
        selected_path: Option<Vec<u8>>,
    ) -> Result<(), VmProjectError> {
        let request = self
            .pending_file_dialog
            .take()
            .ok_or_else(|| VmProjectError("no pending file dialog request".into()))?;
        if self.file_dialog_continuation.is_none() {
            self.pending_file_dialog = Some(request);
            return Err(VmProjectError("file dialog continuation is missing".into()));
        }
        if self.file_dialog_response.is_some() {
            self.pending_file_dialog = Some(request);
            return Err(VmProjectError(
                "file dialog response is already pending".into(),
            ));
        }
        self.file_dialog_response = Some(selected_path);
        Ok(())
    }

    pub fn pending_file_dialog(&self) -> Option<&FileDialogRequest> {
        self.pending_file_dialog.as_ref()
    }

    fn execute_call(
        &mut self,
        from_page: usize,
        from_pc: VmPc,
        fields: &[crate::lsb::CommandField],
    ) -> ProjectStepOutcome {
        let mut target_path: Option<Vec<u8>> = None;
        let mut target_label: Option<u32> = None;
        let mut result: Option<Vec<u8>> = None;
        let mut calc: Option<&LiveParser> = None;
        let mut params: Option<Vec<LiveParser>> = None;

        for field in fields {
            match (field.name, &field.value) {
                ("Page", CommandFieldValue::Bytes(value)) => {
                    target_path = Some(value.clone());
                }
                ("Label", CommandFieldValue::U32(value)) => {
                    target_label = Some(*value);
                }
                ("Result", CommandFieldValue::Bytes(value)) => {
                    result = Some(value.clone());
                }
                ("Calc", CommandFieldValue::LiveParser(value)) => {
                    calc = Some(value);
                }
                ("Params", CommandFieldValue::LiveParserArray(value)) => {
                    params = Some(value.clone());
                }
                _ => {}
            }
        }

        let target_path = match target_path {
            Some(value) => value,
            None => return self.block("Call command has no valid Page field".into()),
        };

        let target_label = match target_label {
            Some(value) => value,
            None => return self.block("Call command has no valid Label field".into()),
        };

        let result = match result {
            Some(value) => value,
            None => return self.block("Call command has no valid Result field".into()),
        };

        let calc = match calc {
            Some(value) => value,
            None => return self.block("Call command has no valid Calc field".into()),
        };

        let params = match params {
            Some(value) => value,
            None => return self.block("Call command has no valid Params field".into()),
        };

        // Call.Calc 在调用者环境中求值。
        let should_call = match self
            .evaluate_runtime(calc)
            .and_then(|value| value.as_bool())
        {
            Ok(value) => value,
            Err(error) => {
                return self.block(format!(
                    "Call condition evaluation failed at page {} PC {}: {}",
                    from_page, from_pc.0, error
                ));
            }
        };

        if !should_call {
            self.total_executed = self.total_executed.saturating_add(1);
            self.advance_sequential(from_page);

            return ProjectStepOutcome::Executed {
                page: from_page,
                pc: from_pc,
                command_type: CommandType::Call,
            };
        }

        let to_page = match self.project.resolve_jump_target(from_page, &target_path) {
            Ok(index) => index,
            Err(reason) => return self.block(reason),
        };

        let target = match usize::try_from(target_label) {
            Ok(value) => value,
            Err(_) => {
                return self.block(format!("Call label cannot fit usize: {}", target_label));
            }
        };

        let target_program = &self.project.pages[to_page].program;

        if target >= target_program.instruction_count() {
            return self.block(format!(
                "Call target label out of range: page={} label={} instruction_count={}",
                hex_bytes(&target_path),
                target,
                target_program.instruction_count()
            ));
        }

        let return_pc = match from_pc.0.checked_add(1) {
            Some(value) => VmPc(value),
            None => return self.block("Call return PC overflow".into()),
        };

        // 必须在调用者环境求值，参数可能引用调用者局部变量。
        let mut param_values = Vec::with_capacity(params.len());

        for (index, param) in params.iter().enumerate() {
            match self.evaluate_runtime(param) {
                Ok(value) => param_values.push(value),
                Err(error) => {
                    return self.block(format!(
                        "Call parameter {} evaluation failed at page {} PC {}: {}",
                        index, from_page, from_pc.0, error
                    ));
                }
            }
        }

        // 保存外层调用的特殊变量，支持嵌套调用。
        let previous_param_str = self.eval_context.get(b"@ParamStr").cloned();
        let previous_param_count = self.eval_context.get(b"@ParamCount").cloned();
        let previous_result = self.eval_context.get(b"@Result").cloned();

        // 为当前被调用脚本设置参数数组和返回槽。
        self.eval_context.set(
            b"@ParamStr".to_vec(),
            EvalValue::Array(param_values.clone()),
        );
        self.eval_context.set(
            b"@ParamCount".to_vec(),
            EvalValue::Int(param_values.len() as i64),
        );
        self.eval_context.set(b"@Result".to_vec(), EvalValue::Null);

        self.call_stack.push(VmCallFrame {
            caller_page: from_page,
            return_pc,
            result,
            params,
            param_values,
            previous_param_str,
            previous_param_count,
            previous_result,
        });
        self.sync_stack_count();

        self.total_executed = self.total_executed.saturating_add(1);
        self.current_page = to_page;
        self.pc = VmPc(target);
        self.status = ProjectVmStatus::Running;

        ProjectStepOutcome::CallEntered {
            from_page,
            from: from_pc,
            to_page,
            target: VmPc(target),
        }
    }

    /// 执行条件返回。
    ///
    /// Exit.Calc 为真时返回调用者；没有调用帧时结束入口脚本。
    /// Exit.Calc 为假时继续执行当前脚本。
    /// Terminate（0x2D）：请求关闭引擎。CrySirror `vm.rs:2406`（A 级）：`close()`，
    /// 之后引擎析构跑 LPB 退出图（0x1964B8→0x195054）；退出图内再遇 Terminate 才结束。
    /// 这里只建模“请求关闭 → VM 停机”，退出图本身尚未实现（见 runtime-matrix-D）。
    fn execute_terminate(&mut self, page: usize, pc: VmPc) -> ProjectStepOutcome {
        self.total_executed = self.total_executed.saturating_add(1);
        self.terminated = true;
        self.pending_wait = None;
        self.pending_flip = None;
        match self.exit_page.filter(|_| !self.closing) {
            // CrySirror vm.rs:2082-2100（A 级）：清帧与事件队列，压入退出图。
            Some(exit) => {
                self.closing = true;
                self.call_stack.clear();
                self.resume_waits.clear();
                self.resume_flips.clear();
                self.sender_restore.clear();
                self.scrap_on_return.clear();
                self.suspended_wait = None;
                self.timer_fire_queue.clear();
                self.active_timer_depth = 0;
                self.active_timer_sender = None;
                self.current_page = exit;
                self.pc = VmPc(0);
                self.status = ProjectVmStatus::Running;
            }
            None => self.status = ProjectVmStatus::Halted,
        }
        ProjectStepOutcome::Executed {
            page,
            pc,
            command_type: CommandType::Terminate,
        }
    }

    fn execute_exit(
        &mut self,
        from_page: usize,
        from_pc: VmPc,
        fields: &[crate::lsb::CommandField],
    ) -> ProjectStepOutcome {
        let calc = fields.iter().find_map(|field| {
            if field.name == "Calc" {
                if let CommandFieldValue::LiveParser(value) = &field.value {
                    return Some(value);
                }
            }
            None
        });

        let calc = match calc {
            Some(value) => value,
            None => return self.block("Exit command has no valid Calc field".into()),
        };

        // Exit.Calc 是退出条件，不是返回值。
        let should_return = match self
            .evaluate_runtime(calc)
            .and_then(|value| value.as_bool())
        {
            Ok(value) => value,
            Err(error) => {
                return self.block(format!(
                    "Exit condition evaluation failed at page {} PC {}: {}",
                    from_page, from_pc.0, error
                ));
            }
        };

        if !should_return {
            self.total_executed = self.total_executed.saturating_add(1);
            self.advance_sequential(from_page);

            return ProjectStepOutcome::Executed {
                page: from_page,
                pc: from_pc,
                command_type: CommandType::Exit,
            };
        }

        self.total_executed = self.total_executed.saturating_add(1);

        match self.restore_call_frame(from_page, from_pc) {
            Some(outcome) => outcome,
            None => {
                self.status = ProjectVmStatus::Halted;
                ProjectStepOutcome::HaltedByExit {
                    page: from_page,
                    pc: from_pc,
                }
            }
        }
    }

    fn execute_jump(
        &mut self,
        from_page: usize,
        from_pc: VmPc,
        fields: &[crate::lsb::CommandField],
    ) -> ProjectStepOutcome {
        let mut target_path: Option<Vec<u8>> = None;
        let mut target_label: Option<u32> = None;
        let mut calc: Option<&crate::lsb::LiveParser> = None;

        for field in fields {
            match (field.name, &field.value) {
                ("Page", CommandFieldValue::Bytes(value)) => {
                    target_path = Some(value.clone());
                }
                ("Label", CommandFieldValue::U32(value)) => {
                    target_label = Some(*value);
                }
                ("Calc", CommandFieldValue::LiveParser(value)) => {
                    calc = Some(value);
                }
                _ => {}
            }
        }

        let target_path = match target_path {
            Some(value) => value,
            None => {
                return self.block("Jump command has no valid Page field".to_string());
            }
        };

        let target_label = match target_label {
            Some(value) => value,
            None => {
                return self.block("Jump command has no valid Label field".to_string());
            }
        };

        let calc = match calc {
            Some(value) => value,
            None => {
                return self.block("Jump command has no valid Calc field".to_string());
            }
        };

        // 常量条件走快速路径；其余按通用表达式求值（例如 $ロゴスキップ == 1）。
        let jump_condition = match classify_jump_condition(calc) {
            JumpCondition::Unsupported => {
                match self
                    .evaluate_runtime(calc)
                    .and_then(|value| value.as_bool())
                {
                    Ok(true) => JumpCondition::True,
                    Ok(false) => JumpCondition::False,
                    Err(error) => {
                        return self.block(format!(
                            "Jump condition evaluation failed at page {} PC {}: {}",
                            from_page, from_pc.0, error
                        ));
                    }
                }
            }
            other => other,
        };

        match jump_condition {
            JumpCondition::False => {
                self.total_executed = self.total_executed.saturating_add(1);

                self.advance_sequential(from_page);

                ProjectStepOutcome::Executed {
                    page: from_page,
                    pc: from_pc,
                    command_type: CommandType::Jump,
                }
            }

            JumpCondition::Unsupported => self.block(format!(
                "unsupported Jump condition at page {} PC {}",
                from_page, from_pc.0
            )),

            JumpCondition::True => {
                let to_page = match self.project.resolve_jump_target(from_page, &target_path) {
                    Ok(index) => index,
                    Err(reason) => {
                        return self.block(reason);
                    }
                };

                let target = match usize::try_from(target_label) {
                    Ok(value) => value,
                    Err(_) => {
                        return self
                            .block(format!("Jump label cannot fit usize: {}", target_label));
                    }
                };

                let target_program = &self.project.pages[to_page].program;

                if target >= target_program.instruction_count() {
                    return self.block(format!(
                        "Jump target label out of range: page={} label={} instruction_count={}",
                        hex_bytes(&target_path),
                        target,
                        target_program.instruction_count()
                    ));
                }

                self.total_executed = self.total_executed.saturating_add(1);

                self.current_page = to_page;
                self.pc = VmPc(target);
                self.status = ProjectVmStatus::Running;

                if from_page == to_page {
                    ProjectStepOutcome::JumpedLocal {
                        page: from_page,
                        from: from_pc,
                        to: VmPc(target),
                    }
                } else {
                    ProjectStepOutcome::JumpedPage {
                        from_page,
                        from: from_pc,
                        to_page,
                        target: VmPc(target),
                    }
                }
            }
        }
    }

    /// 最多执行 max_steps 条指令。
    pub fn run_steps(&mut self, max_steps: usize) -> ProjectRunReport {
        let mut executed = 0usize;

        while executed < max_steps {
            match self.step() {
                ProjectStepOutcome::Executed { .. }
                | ProjectStepOutcome::JumpedLocal { .. }
                | ProjectStepOutcome::JumpedPage { .. }
                | ProjectStepOutcome::CallEntered { .. }
                | ProjectStepOutcome::Returned { .. }
                | ProjectStepOutcome::HaltedByExit { .. } => {
                    executed += 1;
                }

                ProjectStepOutcome::Waiting { .. }
                | ProjectStepOutcome::Blocked { .. }
                | ProjectStepOutcome::SaveScreenRequested { .. }
                | ProjectStepOutcome::FileDialogRequested { .. }
                | ProjectStepOutcome::Halted => break,
            }
        }

        ProjectRunReport {
            executed,
            status: self.status,
            page: self.current_page_index(),
            next_pc: self.pc(),
            blocked_reason: self.blocked_reason.clone(),
        }
    }
}

/// 只识别已经从真实 LSB 样本确认的常量 Calc 结构：
///
/// LiveParser:
///   one OpeData
///     type = To
///     name = "____arg"
///     operands = [Flag(0 or 1)]
fn classify_jump_condition(calc: &crate::lsb::LiveParser) -> JumpCondition {
    if calc.entries.len() != 1 {
        return JumpCondition::Unsupported;
    }

    let entry = &calc.entries[0];

    if entry.type_id != OpeDataType::To as u8 {
        return JumpCondition::Unsupported;
    }

    if entry.name != b"____arg" {
        return JumpCondition::Unsupported;
    }

    if entry.operands.len() != 1 {
        return JumpCondition::Unsupported;
    }

    match &entry.operands[0].value {
        ParamValue::Flag(0) => JumpCondition::False,
        ParamValue::Flag(1) => JumpCondition::True,
        _ => JumpCondition::Unsupported,
    }
}

/// TextIns 的无头记录。Var 节点尚未求值，只计数。
#[derive(Debug, Clone)]
pub struct TextRecord {
    pub page: usize,
    pub pc: usize,
    pub target: Vec<u8>,
    pub chars: Vec<u16>,
    pub events: Vec<Vec<u8>>,
    pub returns: usize,
    pub vars: usize,
    pub nodes: Vec<TextNode>,
}

/// 按脚本顺序保留的文本节点（Var 只带变量名，求值留给宿主）。
#[derive(Debug, Clone)]
pub enum TextNode {
    Char(u16),
    Event(Vec<u8>),
    Return,
    Var(Vec<u8>),
}

thread_local! {
    static TEXT_LOG: std::cell::RefCell<Vec<TextRecord>> = std::cell::RefCell::new(Vec::new());
}

pub fn drain_text_log() -> Vec<TextRecord> {
    TEXT_LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

#[derive(Debug, Clone)]
pub enum SceneEvent {
    ObjectCreate {
        page: usize,
        /// 事件发生时的 pc（诊断：定位是哪条命令创建的；执行中的命令可能已推进，以反汇编对照为准）。
        pc: usize,
        /// 调用栈（外层在前）：每帧 (调用者页, 返回 pc)，用于诊断“谁调用了这个子程序”。
        stack: Vec<(usize, usize)>,
        command: String,
        name: Vec<u8>,
        props: Vec<(u8, EvalValue)>,
    },
    SetProp {
        name: Vec<u8>,
        property: u8,
        value: EvalValue,
        created: bool,
    },
    ObjectDelete {
        name: Vec<u8>,
        pc: usize,
        stack: Vec<(usize, usize)>,
    },
    Command {
        page: usize,
        pc: usize,
        command: String,
    },
}

thread_local! {
    /// 诊断：只追踪某页（文件名含该子串）pc 区间内执行的每条命令，写入 SceneEvent::Command。
    static COMMAND_TRACE: std::cell::RefCell<Vec<(Vec<u8>, usize, usize)>> = std::cell::RefCell::new(Vec::new());
    static SCENE_LOG_ON: std::cell::Cell<bool> = std::cell::Cell::new(false);
    static SCENE_LOG: std::cell::RefCell<Vec<SceneEvent>> = std::cell::RefCell::new(Vec::new());
}

/// 追加一个命令追踪区间（可多次调用，多个区间并存）；page_substr 为空则清空全部。需要先打开 scene log。
pub fn set_command_trace(page_substr: &[u8], from: usize, to: usize) {
    COMMAND_TRACE.with(|c| {
        let mut v = c.borrow_mut();
        if page_substr.is_empty() {
            v.clear();
        } else {
            v.push((page_substr.to_vec(), from, to));
        }
    });
}

fn command_trace_hit(basename: &[u8], pc: usize) -> bool {
    COMMAND_TRACE.with(|c| {
        c.borrow().iter().any(|(sub, from, to)| {
            pc >= *from && pc <= *to && basename.windows(sub.len()).any(|w| w == &sub[..])
        })
    })
}

pub fn set_scene_log(on: bool) {
    SCENE_LOG_ON.with(|c| c.set(on));
}

fn scene_log_enabled() -> bool {
    SCENE_LOG_ON.with(|c| c.get())
}

fn log_scene_event(ev: SceneEvent) {
    SCENE_LOG.with(|l| l.borrow_mut().push(ev));
}

pub fn drain_scene_log() -> Vec<SceneEvent> {
    SCENE_LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn hex_bytes(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{:02X}", b))
        .collect::<Vec<_>>()
        .join("")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lsb::{Command, CommandField, CommandHeader, LiveParser, OpeData, Param};

    fn make_command(
        command_type: CommandType,
        start: usize,
        end: usize,
        fields: Vec<CommandField>,
    ) -> Command {
        Command {
            header: CommandHeader {
                type_id: command_type.clone() as u8,
                command_type,
                indent: 0,
                mute: 0,
                not_update: 0,
                line_no: 1,
            },
            fields,
            start_offset: start,
            end_offset: end,
        }
    }

    fn make_jump(page: &[u8], label: u32, flag: u8, start: usize) -> Command {
        let calc = LiveParser {
            entries: vec![OpeData {
                type_id: OpeDataType::To as u8,
                name: b"____arg".to_vec(),
                func: None,
                operands: vec![Param {
                    type_id: 3,
                    value: ParamValue::Flag(flag),
                }],
            }],
        };

        make_command(
            CommandType::Jump,
            start,
            start + 11,
            vec![
                CommandField {
                    name: "Page",
                    value: CommandFieldValue::Bytes(page.to_vec()),
                },
                CommandField {
                    name: "Label",
                    value: CommandFieldValue::U32(label),
                },
                CommandField {
                    name: "Calc",
                    value: CommandFieldValue::LiveParser(calc),
                },
            ],
        )
    }

    fn make_constant_calc(flag: u8) -> LiveParser {
        LiveParser {
            entries: vec![OpeData {
                type_id: OpeDataType::To as u8,
                name: b"____arg".to_vec(),
                func: None,
                operands: vec![Param {
                    type_id: 3,
                    value: ParamValue::Flag(flag),
                }],
            }],
        }
    }

    fn make_call(
        page: &[u8],
        label: u32,
        flag: u8,
        result: &[u8],
        params: Vec<LiveParser>,
        start: usize,
    ) -> Command {
        make_command(
            CommandType::Call,
            start,
            start + 11,
            vec![
                CommandField {
                    name: "Page",
                    value: CommandFieldValue::Bytes(page.to_vec()),
                },
                CommandField {
                    name: "Label",
                    value: CommandFieldValue::U32(label),
                },
                CommandField {
                    name: "Result",
                    value: CommandFieldValue::Bytes(result.to_vec()),
                },
                CommandField {
                    name: "Calc",
                    value: CommandFieldValue::LiveParser(make_constant_calc(flag)),
                },
                CommandField {
                    name: "Params",
                    value: CommandFieldValue::LiveParserArray(params),
                },
            ],
        )
    }

    fn make_exit(flag: u8, start: usize) -> Command {
        make_command(
            CommandType::Exit,
            start,
            start + 11,
            vec![CommandField {
                name: "Calc",
                value: CommandFieldValue::LiveParser(make_constant_calc(flag)),
            }],
        )
    }

    fn make_value_parser(name: &[u8], type_id: u8, value: ParamValue) -> LiveParser {
        LiveParser {
            entries: vec![OpeData {
                type_id: OpeDataType::To as u8,
                name: name.to_vec(),
                func: None,
                operands: vec![Param { type_id, value }],
            }],
        }
    }

    fn make_flip_command(
        wipe: i32,
        time_ms: i32,
        reverse: bool,
        act: i32,
        targets: &[u8],
        delete_outgoing: bool,
        stop_event: bool,
        source: &[u8],
    ) -> Command {
        make_command(
            CommandType::Flip,
            0,
            11,
            vec![
                CommandField {
                    name: "Wipe",
                    value: CommandFieldValue::LiveParser(make_value_parser(
                        b"____arg",
                        1,
                        ParamValue::Int(wipe),
                    )),
                },
                CommandField {
                    name: "Time",
                    value: CommandFieldValue::LiveParser(make_value_parser(
                        b"____arg",
                        1,
                        ParamValue::Int(time_ms),
                    )),
                },
                CommandField {
                    name: "Reverse",
                    value: CommandFieldValue::LiveParser(make_constant_calc(u8::from(reverse))),
                },
                CommandField {
                    name: "Act",
                    value: CommandFieldValue::LiveParser(make_value_parser(
                        b"____arg",
                        1,
                        ParamValue::Int(act),
                    )),
                },
                CommandField {
                    name: "Targets",
                    value: CommandFieldValue::LiveParserArray(vec![make_value_parser(
                        b"____arg",
                        4,
                        ParamValue::StringBytes(targets.to_vec()),
                    )]),
                },
                CommandField {
                    name: "Delete",
                    value: CommandFieldValue::LiveParser(make_constant_calc(u8::from(
                        delete_outgoing,
                    ))),
                },
                CommandField {
                    name: "Param",
                    value: CommandFieldValue::LiveParserArray(vec![
                        make_value_parser(b"____arg", 1, ParamValue::Int(0)),
                        make_value_parser(b"____arg", 1, ParamValue::Int(0)),
                    ]),
                },
                CommandField {
                    name: "Source",
                    value: CommandFieldValue::LiveParser(make_value_parser(
                        b"____arg",
                        4,
                        ParamValue::StringBytes(source.to_vec()),
                    )),
                },
                CommandField {
                    name: "StopEvent",
                    value: CommandFieldValue::LiveParser(make_constant_calc(u8::from(stop_event))),
                },
            ],
        )
    }

    fn make_var_new(name: &[u8], type_id: u8, init: LiveParser, start: usize) -> Command {
        make_command(
            CommandType::VarNew,
            start,
            start + 11,
            vec![
                CommandField {
                    name: "Name",
                    value: CommandFieldValue::Bytes(name.to_vec()),
                },
                CommandField {
                    name: "Type",
                    value: CommandFieldValue::U8(type_id),
                },
                CommandField {
                    name: "InitVal",
                    value: CommandFieldValue::LiveParser(init),
                },
                CommandField {
                    name: "Scope",
                    value: CommandFieldValue::U8(2),
                },
            ],
        )
    }

    fn make_var_del(name: &[u8], start: usize) -> Command {
        make_command(
            CommandType::VarDel,
            start,
            start + 11,
            vec![CommandField {
                name: "Name",
                value: CommandFieldValue::Bytes(name.to_vec()),
            }],
        )
    }

    fn make_calc(parser: LiveParser, start: usize) -> Command {
        make_command(
            CommandType::Calc,
            start,
            start + 11,
            vec![CommandField {
                name: "Calc",
                value: CommandFieldValue::LiveParser(parser),
            }],
        )
    }

    fn make_variable_runtime(commands: Vec<Command>) -> VmProjectRuntime {
        let page = b"vars.lsb".to_vec();
        let project = VmProject {
            pages: vec![VmPage {
                path: page.clone(),
                basename: page.clone(),
                command_params: Vec::new(),
                program: make_program(commands),
            }],
            page_index: HashMap::from([(page.clone(), 0)]),
        };
        VmProjectRuntime::new(project, &page).unwrap()
    }

    #[test]
    fn runtime_constructors_register_host_objects_before_execution() {
        let page = b"folder\\a.lsb";

        let runtime = VmProjectRuntime::new(make_project(), page).unwrap();
        assert!(runtime.eval_context().object_exists(b""));
        assert!(runtime.eval_context().object_exists(&[1u8]));

        let runtime_at = VmProjectRuntime::new_at(make_project(), page, 0).unwrap();
        assert!(runtime_at.eval_context().object_exists(b""));
        assert!(runtime_at.eval_context().object_exists(&[1u8]));
    }

    fn make_program(commands: Vec<Command>) -> VmProgram {
        VmProgram::from_commands(117, 0, &commands).unwrap()
    }

    fn make_project() -> VmProject {
        let page_a = b"folder\\a.lsb".to_vec();
        let page_b = b"folder\\b.lsb".to_vec();

        let a = make_program(vec![
            make_jump(&page_a, 2, 1, 0),
            make_command(CommandType::Label, 11, 22, vec![]),
            make_command(CommandType::Exit, 22, 33, vec![]),
        ]);

        let b = make_program(vec![
            make_command(CommandType::Label, 0, 11, vec![]),
            make_command(CommandType::Exit, 11, 22, vec![]),
        ]);

        VmProject {
            pages: vec![
                VmPage {
                    path: page_a.clone(),
                    basename: page_a.clone(),
                    command_params: vec![],
                    program: a,
                },
                VmPage {
                    path: page_b.clone(),
                    basename: page_b,
                    command_params: vec![],
                    program: b,
                },
            ],
            page_index: HashMap::from([(page_a, 0), (b"folder\\b.lsb".to_vec(), 1)]),
        }
    }

    #[test]
    fn call_enters_target_and_exit_returns_to_caller() {
        let page_a = b"folder\\a.lsb".to_vec();
        let page_b = b"folder\\b.lsb".to_vec();

        let program_a = make_program(vec![
            make_call(&page_b, 0, 1, b"", vec![], 0),
            make_exit(1, 11),
        ]);

        let program_b = make_program(vec![make_exit(1, 0)]);

        let project = VmProject {
            pages: vec![
                VmPage {
                    path: page_a.clone(),
                    basename: page_a.clone(),
                    command_params: vec![],
                    program: program_a,
                },
                VmPage {
                    path: page_b.clone(),
                    basename: page_b.clone(),
                    command_params: vec![],
                    program: program_b,
                },
            ],
            page_index: HashMap::from([(page_a.clone(), 0), (page_b.clone(), 1)]),
        };

        let mut runtime = VmProjectRuntime::new(project, &page_a).unwrap();

        assert_eq!(
            runtime.step(),
            ProjectStepOutcome::CallEntered {
                from_page: 0,
                from: VmPc(0),
                to_page: 1,
                target: VmPc(0),
            }
        );

        assert_eq!(runtime.call_depth(), 1);
        assert_eq!(runtime.current_page_index(), Some(1));
        assert_eq!(runtime.pc(), Some(VmPc(0)));

        assert_eq!(
            runtime.step(),
            ProjectStepOutcome::Returned {
                from_page: 1,
                from: VmPc(0),
                to_page: 0,
                target: VmPc(1),
            }
        );

        assert_eq!(runtime.call_depth(), 0);
        assert_eq!(runtime.current_page_index(), Some(0));
        assert_eq!(runtime.pc(), Some(VmPc(1)));

        assert_eq!(
            runtime.step(),
            ProjectStepOutcome::HaltedByExit {
                page: 0,
                pc: VmPc(1),
            }
        );

        assert_eq!(runtime.status(), ProjectVmStatus::Halted);
    }

    #[test]
    fn called_page_natural_end_returns_to_caller() {
        let page_a = b"folder\\a.lsb".to_vec();
        let page_b = b"folder\\b.lsb".to_vec();

        let program_a = make_program(vec![
            make_call(&page_b, 0, 1, b"", vec![], 0),
            make_calc(make_constant_calc(1), 11),
        ]);

        let program_b = make_program(vec![make_calc(make_constant_calc(1), 0)]);

        let project = VmProject {
            pages: vec![
                VmPage {
                    path: page_a.clone(),
                    basename: page_a.clone(),
                    command_params: vec![],
                    program: program_a,
                },
                VmPage {
                    path: page_b.clone(),
                    basename: page_b.clone(),
                    command_params: vec![],
                    program: program_b,
                },
            ],
            page_index: HashMap::from([(page_a.clone(), 0), (page_b.clone(), 1)]),
        };

        let mut runtime = VmProjectRuntime::new(project, &page_a).unwrap();

        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::CallEntered { to_page: 1, .. }
        ));
        assert_eq!(runtime.call_depth(), 1);

        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Executed {
                page: 1,
                pc: VmPc(0),
                command_type: CommandType::Calc,
            }
        ));

        assert_eq!(runtime.call_depth(), 0);
        assert_eq!(runtime.current_page_index(), Some(0));
        assert_eq!(runtime.pc(), Some(VmPc(1)));
        assert_eq!(runtime.status(), ProjectVmStatus::Running);

        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Executed {
                page: 0,
                pc: VmPc(1),
                command_type: CommandType::Calc,
            }
        ));
        assert_eq!(runtime.status(), ProjectVmStatus::Halted);
    }

    #[test]
    fn callee_local_variable_does_not_overwrite_the_callers_same_named_variable() {
        // 0051 ■ロード 的写法：调用者有局部变量 x，被调用的例程也 VarNew 同名 x。
        let page_a = b"folder\\a.lsb".to_vec();
        let page_b = b"folder\\b.lsb".to_vec();

        let program_a = make_program(vec![
            make_var_new(
                b"x",
                1,
                make_value_parser(b"____arg", 1, ParamValue::Int(5)),
                0,
            ),
            make_call(&page_b, 0, 1, b"", vec![], 11),
            make_exit(1, 22),
        ]);
        let program_b = make_program(vec![
            make_var_new(
                b"x",
                1,
                LiveParser {
                    entries: Vec::new(),
                },
                0,
            ),
            make_exit(1, 11),
        ]);

        let project = VmProject {
            pages: vec![
                VmPage {
                    path: page_a.clone(),
                    basename: page_a.clone(),
                    command_params: vec![],
                    program: program_a,
                },
                VmPage {
                    path: page_b.clone(),
                    basename: page_b.clone(),
                    command_params: vec![],
                    program: program_b,
                },
            ],
            page_index: HashMap::from([(page_a.clone(), 0), (page_b.clone(), 1)]),
        };
        let mut runtime = VmProjectRuntime::new(project, &page_a).unwrap();
        for _ in 0..20 {
            match runtime.step() {
                ProjectStepOutcome::Halted | ProjectStepOutcome::HaltedByExit { .. } => break,
                ProjectStepOutcome::Blocked { reason } => panic!("blocked: {reason}"),
                _ => {}
            }
        }
        assert_eq!(
            runtime.eval_context().get(b"x"),
            Some(&EvalValue::Int(5)),
            "the callee's local x must not leak into the caller"
        );
    }

    #[test]
    fn nested_calls_return_one_frame_at_a_time() {
        let page_a = b"folder\\a.lsb".to_vec();
        let page_b = b"folder\\b.lsb".to_vec();
        let page_c = b"folder\\c.lsb".to_vec();

        let program_a = make_program(vec![
            make_call(&page_b, 0, 1, b"outer", vec![], 0),
            make_exit(1, 11),
        ]);

        let program_b = make_program(vec![
            make_call(&page_c, 0, 1, b"inner", vec![], 0),
            make_exit(1, 11),
        ]);

        let program_c = make_program(vec![make_exit(1, 0)]);

        let project = VmProject {
            pages: vec![
                VmPage {
                    path: page_a.clone(),
                    basename: page_a.clone(),
                    command_params: vec![],
                    program: program_a,
                },
                VmPage {
                    path: page_b.clone(),
                    basename: page_b.clone(),
                    command_params: vec![],
                    program: program_b,
                },
                VmPage {
                    path: page_c.clone(),
                    basename: page_c.clone(),
                    command_params: vec![],
                    program: program_c,
                },
            ],
            page_index: HashMap::from([
                (page_a.clone(), 0),
                (page_b.clone(), 1),
                (page_c.clone(), 2),
            ]),
        };

        let mut runtime = VmProjectRuntime::new(project, &page_a).unwrap();

        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::CallEntered { to_page: 1, .. }
        ));
        assert_eq!(runtime.call_depth(), 1);

        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::CallEntered { to_page: 2, .. }
        ));
        assert_eq!(runtime.call_depth(), 2);

        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Returned { to_page: 1, .. }
        ));
        assert_eq!(runtime.call_depth(), 1);
        assert_eq!(runtime.current_page_index(), Some(1));
        assert_eq!(runtime.pc(), Some(VmPc(1)));

        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Returned { to_page: 0, .. }
        ));
        assert_eq!(runtime.call_depth(), 0);
        assert_eq!(runtime.current_page_index(), Some(0));
        assert_eq!(runtime.pc(), Some(VmPc(1)));
    }

    #[test]
    fn false_call_falls_through_without_pushing_frame() {
        let page = b"folder\\a.lsb".to_vec();

        let program = make_program(vec![
            make_call(&page, 1, 0, b"", vec![], 0),
            make_exit(1, 11),
        ]);

        let project = VmProject {
            pages: vec![VmPage {
                path: page.clone(),
                basename: page.clone(),
                command_params: Vec::new(),
                program,
            }],
            page_index: HashMap::from([(page.clone(), 0)]),
        };

        let mut runtime = VmProjectRuntime::new(project, &page).unwrap();

        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::Call,
                pc: VmPc(0),
                ..
            }
        ));

        assert_eq!(runtime.call_depth(), 0);
        assert_eq!(runtime.pc(), Some(VmPc(1)));
    }

    #[test]
    fn call_preserves_raw_parameters_and_result_target() {
        let page_a = b"folder\\a.lsb".to_vec();
        let page_b = b"folder\\b.lsb".to_vec();

        let raw_param = LiveParser {
            entries: vec![OpeData {
                type_id: OpeDataType::To as u8,
                name: b"____arg".to_vec(),
                func: None,
                operands: vec![Param {
                    type_id: 1,
                    value: ParamValue::Int(42),
                }],
            }],
        };

        let program_a = make_program(vec![
            make_call(&page_b, 0, 1, b"result_var", vec![raw_param.clone()], 0),
            make_exit(1, 11),
        ]);

        let program_b = make_program(vec![make_exit(1, 0)]);

        let project = VmProject {
            pages: vec![
                VmPage {
                    path: page_a.clone(),
                    basename: page_a.clone(),
                    command_params: vec![],
                    program: program_a,
                },
                VmPage {
                    path: page_b.clone(),
                    basename: page_b.clone(),
                    command_params: vec![],
                    program: program_b,
                },
            ],
            page_index: HashMap::from([(page_a.clone(), 0), (page_b.clone(), 1)]),
        };

        let mut runtime = VmProjectRuntime::new(project, &page_a).unwrap();

        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::CallEntered { .. }
        ));

        let frame = runtime.call_stack().last().unwrap();
        assert_eq!(frame.result, b"result_var");
        assert_eq!(frame.params.len(), 1);
        assert_eq!(frame.params[0].entries.len(), 1);

        match &frame.params[0].entries[0].operands[0].value {
            ParamValue::Int(value) => assert_eq!(*value, 42),
            other => panic!("unexpected parameter value: {:?}", other),
        }
    }

    #[test]
    fn resolves_full_page_path() {
        let project = make_project();

        assert_eq!(project.find_page(b"folder\\a.lsb"), Some(0));

        assert_eq!(project.find_page(b"a.lsb"), None);
    }

    #[test]
    fn executes_local_jump() {
        let project = make_project();
        let mut runtime = VmProjectRuntime::new(project, b"folder\\a.lsb").unwrap();

        assert_eq!(
            runtime.step(),
            ProjectStepOutcome::JumpedLocal {
                page: 0,
                from: VmPc(0),
                to: VmPc(2),
            }
        );

        assert_eq!(runtime.pc(), Some(VmPc(2)));
        assert_eq!(runtime.total_executed(), 1);
    }

    #[test]
    fn executes_cross_page_jump() {
        let page_a = b"folder\\a.lsb".to_vec();
        let page_b = b"folder\\b.lsb".to_vec();

        let a = make_program(vec![make_jump(&page_b, 1, 1, 0)]);

        let b = make_program(vec![
            make_command(CommandType::Label, 0, 11, vec![]),
            make_command(CommandType::Exit, 11, 22, vec![]),
        ]);

        let project = VmProject {
            pages: vec![
                VmPage {
                    path: page_a.clone(),
                    basename: page_a.clone(),
                    command_params: vec![],
                    program: a,
                },
                VmPage {
                    path: page_b.clone(),
                    basename: page_b.clone(),
                    command_params: vec![],
                    program: b,
                },
            ],
            page_index: HashMap::from([(page_a.clone(), 0), (page_b.clone(), 1)]),
        };

        let mut runtime = VmProjectRuntime::new(project, &page_a).unwrap();

        assert_eq!(
            runtime.step(),
            ProjectStepOutcome::JumpedPage {
                from_page: 0,
                from: VmPc(0),
                to_page: 1,
                target: VmPc(1),
            }
        );

        assert_eq!(runtime.current_page_index(), Some(1));
        assert_eq!(runtime.pc(), Some(VmPc(1)));
    }

    #[test]
    fn false_jump_falls_through() {
        let page = b"folder\\a.lsb".to_vec();

        let program = make_program(vec![
            make_jump(&page, 2, 0, 0),
            make_command(CommandType::Exit, 11, 22, vec![]),
            make_command(CommandType::Exit, 22, 33, vec![]),
        ]);

        let project = VmProject {
            pages: vec![VmPage {
                path: page.clone(),
                basename: page.clone(),
                command_params: Vec::new(),
                program,
            }],
            page_index: HashMap::from([(page.clone(), 0)]),
        };

        let mut runtime = VmProjectRuntime::new(project, &page).unwrap();

        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Executed { pc: VmPc(0), .. }
        ));

        assert_eq!(runtime.pc(), Some(VmPc(1)));
    }

    #[test]
    fn unsupported_condition_blocks_without_advancing() {
        let page = b"folder\\a.lsb".to_vec();

        let calc = LiveParser { entries: vec![] };

        let program = make_program(vec![
            make_command(
                CommandType::Jump,
                0,
                11,
                vec![
                    CommandField {
                        name: "Page",
                        value: CommandFieldValue::Bytes(page.clone()),
                    },
                    CommandField {
                        name: "Label",
                        value: CommandFieldValue::U32(1),
                    },
                    CommandField {
                        name: "Calc",
                        value: CommandFieldValue::LiveParser(calc),
                    },
                ],
            ),
            make_command(CommandType::Exit, 11, 22, vec![]),
        ]);

        let project = VmProject {
            pages: vec![VmPage {
                path: page.clone(),
                basename: page.clone(),
                command_params: Vec::new(),
                program,
            }],
            page_index: HashMap::from([(page.clone(), 0)]),
        };

        let mut runtime = VmProjectRuntime::new(project, &page).unwrap();

        assert!(matches!(runtime.step(), ProjectStepOutcome::Blocked { .. }));

        assert_eq!(runtime.status(), ProjectVmStatus::Blocked);
        assert_eq!(runtime.total_executed(), 0);
    }

    #[test]
    fn rejects_invalid_jump_label() {
        let page = b"folder\\a.lsb".to_vec();

        let program = make_program(vec![make_jump(&page, 99, 1, 0)]);

        let project = VmProject {
            pages: vec![VmPage {
                path: page.clone(),
                basename: page.clone(),
                command_params: Vec::new(),
                program,
            }],
            page_index: HashMap::from([(page.clone(), 0)]),
        };

        let mut runtime = VmProjectRuntime::new(project, &page).unwrap();

        assert!(matches!(runtime.step(), ProjectStepOutcome::Blocked { .. }));

        assert_eq!(runtime.total_executed(), 0);
    }

    #[test]
    fn var_new_uses_type_defaults_for_empty_initializers() {
        let empty = LiveParser {
            entries: Vec::new(),
        };
        let mut runtime = make_variable_runtime(vec![
            make_var_new(b"_text", 4, empty.clone(), 0),
            make_var_new(b"_number", 1, empty, 11),
        ]);

        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::VarNew,
                pc: VmPc(0),
                ..
            }
        ));
        assert_eq!(
            runtime.eval_context().get(b"_text"),
            Some(&EvalValue::String(Vec::new()))
        );

        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::VarNew,
                pc: VmPc(1),
                ..
            }
        ));
        assert_eq!(
            runtime.eval_context().get(b"_number"),
            Some(&EvalValue::Int(0))
        );
    }

    fn timer_test_runtime() -> VmProjectRuntime {
        let empty = LiveParser {
            entries: Vec::new(),
        };
        // 0..2 主流程填充；3 主流程结束；4 定时器回调（只返回）
        make_variable_runtime(vec![
            make_var_new(b"a", 1, empty.clone(), 0),
            make_var_new(b"b", 1, empty.clone(), 11),
            make_var_new(b"c", 1, empty, 22),
            make_exit(1, 33),
            make_exit(1, 44),
        ])
    }

    fn add_test_timer(
        rt: &mut VmProjectRuntime,
        name: &[u8],
        delay: i64,
        paused: bool,
        auto_scrap: bool,
    ) {
        let now = rt.now_ms;
        let ctx = rt.eval_context_mut();
        ctx.register_object(name.to_vec());
        ctx.set_object_property(name, TIMER_PR_DELAY, EvalValue::Int(delay));
        ctx.set_object_property(name, TIMER_PR_PAUSED, EvalValue::Bool(paused));
        ctx.set_object_property(
            name,
            TIMER_PR_ONNOTIFY,
            EvalValue::String(b"vars.lsc:4".to_vec()),
        );
        ctx.set_object_property(name, TIMER_PR_AUTOSCRAP, EvalValue::Bool(auto_scrap));
        rt.timers
            .insert(name.to_vec(), TimerState { armed_at_ms: now });
    }

    fn run_to_end(rt: &mut VmProjectRuntime) {
        for _ in 0..200 {
            match rt.step() {
                ProjectStepOutcome::Halted | ProjectStepOutcome::HaltedByExit { .. } => return,
                ProjectStepOutcome::Blocked { reason } => panic!("blocked: {reason}"),
                _ => {}
            }
        }
        panic!("did not halt");
    }

    #[test]
    fn repeating_timer_fires_once_per_interval_on_the_virtual_clock() {
        let mut rt = timer_test_runtime();
        rt.set_timers_enabled(true);
        add_test_timer(&mut rt, b"T", 1000, false, false);
        rt.advance_time(3500);
        assert_eq!(rt.timer_fire_queue.len(), 3);
        run_to_end(&mut rt);
        assert_eq!(rt.timer_fire_count(), 3);
        assert!(rt.eval_context().object_exists(b"T"));
    }

    #[test]
    fn sub_frame_interval_timer_does_not_pile_up_a_backlog() {
        let mut rt = timer_test_runtime();
        rt.set_timers_enabled(true);
        add_test_timer(&mut rt, b"T", 1, false, false);
        rt.advance_time(5000);
        // 1ms 间隔 + 5 秒空闲：只挂一次回调，不补触发 5000 次
        assert_eq!(rt.timer_fire_queue.len(), 1);
        run_to_end(&mut rt);
        assert_eq!(rt.timer_fire_count(), 1);
        // 下一帧时钟前进后才会再触发一次
        rt.advance_time(16);
        assert!(rt.timer_fire_queue.len() <= 1);
    }

    #[test]
    fn auto_scrap_timer_fires_once_then_the_object_is_removed() {
        let mut rt = timer_test_runtime();
        rt.set_timers_enabled(true);
        add_test_timer(&mut rt, b"T", 1000, false, true);
        rt.advance_time(5000);
        assert_eq!(rt.timer_fire_queue.len(), 1);
        run_to_end(&mut rt);
        assert_eq!(rt.timer_fire_count(), 1);
        assert!(!rt.eval_context().object_exists(b"T"));
        assert!(rt.timers.is_empty());
    }

    #[test]
    fn paused_timer_does_not_accumulate_and_restarts_when_resumed() {
        let mut rt = timer_test_runtime();
        rt.set_timers_enabled(true);
        add_test_timer(&mut rt, b"T", 1000, true, false);
        rt.advance_time(5000);
        assert_eq!(rt.timer_fire_queue.len(), 0);
        rt.eval_context_mut()
            .set_object_property(b"T", TIMER_PR_PAUSED, EvalValue::Bool(false));
        rt.advance_time(500);
        assert_eq!(rt.timer_fire_queue.len(), 0);
        rt.advance_time(600);
        assert_eq!(rt.timer_fire_queue.len(), 1);
    }

    #[test]
    fn timer_fires_during_a_wait_without_extending_it() {
        let wait = make_command(
            CommandType::Wait,
            0,
            11,
            vec![
                CommandField {
                    name: "Calc",
                    value: CommandFieldValue::LiveParser(make_constant_calc(1)),
                },
                CommandField {
                    name: "Time",
                    value: CommandFieldValue::LiveParser(make_value_parser(
                        b"____arg",
                        1,
                        ParamValue::Int(5000),
                    )),
                },
            ],
        );
        // 0 Wait(5000)；1 主流程结束；2、3 填充；4 定时器回调（只返回）
        let mut rt = make_variable_runtime(vec![
            wait,
            make_exit(1, 11),
            make_exit(1, 22),
            make_exit(1, 33),
            make_exit(1, 44),
        ]);
        rt.set_timers_enabled(true);
        add_test_timer(&mut rt, b"T", 1000, false, false);
        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
        // 正 Time 的第一个 Wait tick 只消耗 skip，不扣除本 tick 的 dt。
        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));

        rt.advance_time(2500); // 2 次到期
        for _ in 0..100 {
            match rt.step() {
                ProjectStepOutcome::Waiting { .. } => break,
                ProjectStepOutcome::Blocked { reason } => panic!("blocked: {reason}"),
                _ => {}
            }
        }
        assert_eq!(rt.timer_fire_count(), 2);
        assert_eq!(rt.pending_wait.as_ref().map(|w| w.remaining_ms), Some(2500));

        rt.advance_time(2500); // 到 5000：再来 3 次，同时 Wait 到期
        run_to_end(&mut rt);
        assert_eq!(rt.timer_fire_count(), 5);
    }

    #[test]
    fn timer_callback_restores_the_previous_sender() {
        let mut rt = timer_test_runtime();
        rt.set_timers_enabled(true);
        rt.eval_context_mut()
            .set(b"@Sender".to_vec(), EvalValue::String(b"menu".to_vec()));
        add_test_timer(&mut rt, b"T", 1000, false, false);
        rt.advance_time(1500);
        run_to_end(&mut rt);
        assert_eq!(rt.timer_fire_count(), 1);
        assert_eq!(
            rt.eval_context().get(b"@Sender"),
            Some(&EvalValue::String(b"menu".to_vec())),
            "the timer handler must not leave itself as @Sender"
        );
    }

    #[test]
    fn event_target_without_label_starts_at_the_page_beginning() {
        let mut rt = timer_test_runtime();
        rt.step();
        rt.step();
        rt.invoke_event_target(b"vars.lsc").unwrap();
        assert_eq!(rt.pc(), Some(VmPc(0)));
        assert_eq!(rt.call_stack().len(), 1);
    }

    #[test]
    fn auto_scrap_object_is_destroyed_after_its_event_callback_returns() {
        let mut rt = timer_test_runtime();
        {
            let ctx = rt.eval_context_mut();
            for (name, scrap) in [(&b"scrap"[..], true), (&b"keep"[..], false)] {
                ctx.register_object(name.to_vec());
                ctx.set_object_property(
                    name,
                    TIMER_PR_ONNOTIFY,
                    EvalValue::String(b"vars.lsc:4".to_vec()),
                );
                ctx.set_object_property(name, TIMER_PR_AUTOSCRAP, EvalValue::Bool(scrap));
            }
        }
        assert!(rt
            .emit_event(b"scrap", TIMER_PR_ONNOTIFY, Vec::new())
            .unwrap());
        assert!(
            rt.eval_context().object_exists(b"scrap"),
            "alive while the callback runs"
        );
        run_to_end(&mut rt);
        assert!(!rt.eval_context().object_exists(b"scrap"));

        let mut rt = timer_test_runtime();
        {
            let ctx = rt.eval_context_mut();
            ctx.register_object(b"keep".to_vec());
            ctx.set_object_property(
                b"keep",
                TIMER_PR_ONNOTIFY,
                EvalValue::String(b"vars.lsc:4".to_vec()),
            );
            ctx.set_object_property(b"keep", TIMER_PR_AUTOSCRAP, EvalValue::Bool(false));
        }
        assert!(rt
            .emit_event(b"keep", TIMER_PR_ONNOTIFY, Vec::new())
            .unwrap());
        run_to_end(&mut rt);
        assert!(rt.eval_context().object_exists(b"keep"));
    }

    fn exists_calc(name: &[u8]) -> LiveParser {
        let param = |type_id: u8, bytes: &[u8]| Param {
            type_id,
            value: ParamValue::StringBytes(bytes.to_vec()),
        };
        LiveParser {
            entries: vec![
                OpeData {
                    type_id: OpeDataType::To as u8,
                    name: b"____0".to_vec(),
                    func: None,
                    operands: vec![param(4, name)],
                },
                OpeData {
                    type_id: 11,
                    name: b"____1".to_vec(),
                    func: Some(0x13),
                    operands: vec![param(0, b"____0")],
                },
                OpeData {
                    type_id: OpeDataType::To as u8,
                    name: b"____arg".to_vec(),
                    func: None,
                    operands: vec![param(0, b"____1")],
                },
            ],
        }
    }

    fn wait_on_exists(name: &[u8], time_ms: i32) -> VmProjectRuntime {
        let wait = make_command(
            CommandType::Wait,
            0,
            11,
            vec![
                CommandField {
                    name: "Calc",
                    value: CommandFieldValue::LiveParser(exists_calc(name)),
                },
                CommandField {
                    name: "Time",
                    value: CommandFieldValue::LiveParser(make_value_parser(
                        b"____arg",
                        1,
                        ParamValue::Int(time_ms),
                    )),
                },
            ],
        );
        make_variable_runtime(vec![wait, make_exit(1, 11), make_exit(1, 22)])
    }

    #[test]
    fn wait_on_a_menu_blocks_until_the_menu_is_gone() {
        let mut rt = wait_on_exists(b"m", 0);
        {
            let ctx = rt.eval_context_mut();
            ctx.register_object(b"m".to_vec());
            ctx.set_menu_kind(b"m", Some(crate::menu_items::MenuKind::Text));
        }
        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
        rt.advance_time(60_000);
        assert!(
            matches!(rt.step(), ProjectStepOutcome::Waiting { .. }),
            "Time=0 has no timeout"
        );
        rt.eval_context_mut().delete_object(b"m");
        assert!(matches!(rt.step(), ProjectStepOutcome::Executed { .. }));
        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::HaltedByExit { .. } | ProjectStepOutcome::Halted
        ));
    }

    #[test]
    fn event_callback_during_a_menu_wait_restores_the_wait_when_it_returns() {
        let mut rt = wait_on_exists(b"m", 0);
        {
            let ctx = rt.eval_context_mut();
            ctx.register_object(b"m".to_vec());
            ctx.set_menu_kind(b"m", Some(crate::menu_items::MenuKind::Text));
            ctx.set_object_property(b"m", 72, EvalValue::String(b"vars.lsc:2".to_vec()));
        }
        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
        assert_eq!(rt.waiting_menu(), Some(b"m".to_vec()));

        assert!(rt.emit_event(b"m", 72, Vec::new()).unwrap());
        assert_eq!(rt.waiting_menu(), None, "suspended while the callback runs");
        for _ in 0..5 {
            match rt.step() {
                ProjectStepOutcome::Waiting { .. } => break,
                ProjectStepOutcome::Blocked { reason } => panic!("blocked: {reason}"),
                _ => {}
            }
        }
        assert_eq!(
            rt.waiting_menu(),
            Some(b"m".to_vec()),
            "the wait must be restored, not re-executed"
        );
        rt.eval_context_mut().delete_object(b"m");
        assert!(matches!(rt.step(), ProjectStepOutcome::Executed { .. }));
    }

    #[test]
    fn wait_on_a_menu_with_time_uses_it_as_a_timeout() {
        let mut rt = wait_on_exists(b"m", 500);
        {
            let ctx = rt.eval_context_mut();
            ctx.register_object(b"m".to_vec());
            ctx.set_menu_kind(b"m", Some(crate::menu_items::MenuKind::Text));
        }
        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. })); // first tick skipped
        rt.advance_time(600);
        assert!(matches!(rt.step(), ProjectStepOutcome::Executed { .. }));
    }

    #[test]
    fn wait_rechecks_non_menu_calc_on_every_tick() {
        let mut rt = wait_on_exists(b"x", 0);
        rt.eval_context_mut().register_object(b"x".to_vec());
        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
        rt.eval_context_mut().delete_object(b"x");
        assert!(matches!(rt.step(), ProjectStepOutcome::Executed { .. }));
    }

    #[test]
    fn wait_with_zero_time_is_indefinite_until_calc_becomes_false() {
        let mut rt = wait_on_exists(b"x", 0);
        rt.eval_context_mut().register_object(b"x".to_vec());
        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
        rt.advance_time(60_000);
        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
        rt.eval_context_mut().delete_object(b"x");
        assert!(matches!(rt.step(), ProjectStepOutcome::Executed { .. }));
    }

    #[test]
    fn wait_skips_first_tick_before_counting_positive_time() {
    let mut rt = wait_on_exists(b"x", 500);
    rt.eval_context_mut().register_object(b"x".to_vec());
    assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
    assert_eq!(rt.pending_wait.as_ref().map(|w| w.skip_ticks), Some(0));
    assert_eq!(rt.pending_wait.as_ref().map(|w| w.remaining_ms), Some(500));
    rt.advance_time(499);
    assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
    assert_eq!(rt.pending_wait.as_ref().map(|w| w.remaining_ms), Some(1));
    rt.advance_time(1);
    assert!(matches!(rt.step(), ProjectStepOutcome::Executed { .. }));
    }

    #[test]
    fn terminate_runs_the_exit_page_once_then_halts() {
        // 单页工程：退出页即本页。第一次 Terminate 跳到页首，图内第二次 Terminate 结束。
        let mut rt = make_variable_runtime(vec![
            make_command(CommandType::Terminate, 0, 11, vec![]),
            make_exit(1, 11),
        ]);
        rt.exit_page = Some(rt.current_page);
        assert!(matches!(rt.step(), ProjectStepOutcome::Executed { .. }));
        assert!(rt.terminated());
        assert_eq!(rt.status(), ProjectVmStatus::Running);
        assert_eq!(rt.emit_event(b"", 33, Vec::new()), Ok(false));
        assert!(matches!(rt.step(), ProjectStepOutcome::Executed { .. }));
        assert_eq!(rt.status(), ProjectVmStatus::Halted);
    }

    #[test]
    fn terminate_requests_close_and_halts_instead_of_running_on() {
        // Terminate（0x2D）：CrySirror vm.rs:2406 `close()`；VM 停机，后面的 Wait 不再执行。
        let mut rt = make_variable_runtime(vec![
            make_command(CommandType::Terminate, 0, 11, vec![]),
            make_command(CommandType::Label, 11, 22, vec![]),
            make_exit(1, 22),
        ]);
        assert!(!rt.terminated());
        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::Terminate,
                ..
            }
        ));
        assert!(rt.terminated());
        assert_eq!(rt.status(), ProjectVmStatus::Halted);
        assert_eq!(rt.step(), ProjectStepOutcome::Halted);
    }

    #[test]
    fn wait_with_false_calc_completes_in_the_begin_pass() {
    for time in [0, 500, -1] {
        let mut rt = wait_on_exists(b"x", time);
        assert!(matches!(rt.step(), ProjectStepOutcome::Executed { .. }), "Time={time}");
        assert!(rt.pending_wait.is_none(), "Time={time}");
    }
    }

    #[test]
    fn wait_negative_time_is_zero_and_does_not_block_calc_rechecks() {
        let mut rt = wait_on_exists(b"x", -1);
        rt.eval_context_mut().register_object(b"x".to_vec());
        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
        rt.eval_context_mut().delete_object(b"x");
        assert!(matches!(rt.step(), ProjectStepOutcome::Executed { .. }));
    }

    #[test]
    fn cinema_runs_in_vm_and_queues_play_end() {
        let mut rt = make_variable_runtime(vec![make_exit(1, 11)]);
        crate::memory_db::set_cinema_length(b"fx.lcm", 60);
        rt.eval_context.register_object_with_kind(b"fx".to_vec(), 9);
        rt.eval_context
            .set_object_property(b"fx", 2, EvalValue::String(b"fx.lcm".to_vec()));
        rt.eval_context
            .set_object_property(b"fx", 43, EvalValue::String(b"x.lsc".to_vec()));
        rt.advance_time(500);
        assert_eq!(rt.cinema_position(b"fx"), 30);
        assert!(rt.timer_fire_queue.is_empty());
        rt.advance_time(500);
        rt.advance_time(500);
        assert_eq!(rt.timer_fire_queue.len(), 1, "只触发一次");
        assert_eq!(rt.timer_fire_queue[0].property, 43);
        assert_eq!(rt.cinema_position(b"none"), -2);
    }

    #[test]
    fn autoscrap_cinema_is_removed_even_inside_an_event_callback() {
        let mut rt = make_variable_runtime(vec![make_exit(1, 11)]);
        crate::memory_db::set_cinema_length(b"move.lcm", 30);
        rt.set_timers_enabled(true);
        rt.active_timer_depth = 1; // 正在某个回调里，派发被挡住
        rt.eval_context.register_object_with_kind(b"mv".to_vec(), 9);
        rt.eval_context
            .set_object_property(b"mv", 2, EvalValue::String(b"move.lcm".to_vec()));
        rt.eval_context
            .set_object_property(b"mv", 71, EvalValue::Int(1));
        rt.advance_time(499);
        assert!(rt.eval_context.object_exists(b"mv"));
        rt.advance_time(1);
        assert!(!rt.eval_context.object_exists(b"mv"));
    }

    #[test]
    fn stop_event_keeps_due_timer_queued_until_wait_finishes() {
        let wait = make_command(
            CommandType::Wait,
            0,
            11,
            vec![
                CommandField {
                    name: "Calc",
                    value: CommandFieldValue::LiveParser(make_constant_calc(1)),
                },
                CommandField {
                    name: "Time",
                    value: CommandFieldValue::LiveParser(make_value_parser(
                        b"____arg",
                        1,
                        ParamValue::Int(1000),
                    )),
                },
                CommandField {
                    name: "StopEvent",
                    value: CommandFieldValue::LiveParser(make_constant_calc(1)),
                },
            ],
        );
        let mut rt = make_variable_runtime(vec![
            wait,
            make_exit(1, 11),
            make_exit(1, 22),
            make_exit(1, 33),
            make_exit(1, 44),
        ]);
        rt.set_timers_enabled(true);
        add_test_timer(&mut rt, b"T", 1000, false, false);
        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::Waiting {
                stop_event: true,
                ..
            }
        ));
        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. })); // skip first tick
        rt.advance_time(1000);
        assert!(matches!(rt.step(), ProjectStepOutcome::Executed { .. }));
        assert_eq!(rt.timer_fire_count(), 0, "StopEvent must defer delivery");
        assert_eq!(rt.timer_fire_queue.len(), 1, "the event remains queued");
        for _ in 0..8 {
            if rt.timer_fire_count() > 0 {
                break;
            }
            let _ = rt.step();
        }
        assert_eq!(
            rt.timer_fire_count(),
            1,
            "queued event is delivered after Wait"
        );
    }

    #[test]
    fn flip_moves_non_target_roots_to_back_then_swaps_primary_after_time() {
        let mut rt = make_variable_runtime(vec![
            make_flip_command(1, 400, false, 0, b"keep", false, false, b""),
            make_exit(1, 11),
        ]);
        {
            let ctx = rt.eval_context_mut();
            ctx.register_object(b"move_to_back".to_vec());
            ctx.register_object(b"keep".to_vec());
        }

        assert_eq!(rt.eval_context().primary_screen(), 0);
        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::Waiting {
                stop_event: false,
                ..
            }
        ));
        assert_eq!(
            rt.eval_context().primary_screen(),
            0,
            "primary changes only at finish"
        );
        assert_eq!(
            rt.eval_context()
                .object_parent_name(b"move_to_back")
                .unwrap(),
            vec![1]
        );
        assert!(rt
            .eval_context()
            .object_parent_name(b"keep")
            .unwrap()
            .is_empty());
        rt.advance_time(399);
        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
        rt.advance_time(1);
        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::Flip,
                ..
            }
        ));

        assert_eq!(rt.eval_context().primary_screen(), 1);
        assert_eq!(rt.eval_context().back_screen(), 0);
        assert!(rt.eval_context().object_in_primary(b"move_to_back"));
        assert!(!rt.eval_context().object_in_primary(b"keep"));
        assert!(rt
            .eval_context()
            .object_parent_name(b"move_to_back")
            .unwrap()
            .is_empty());
        assert_eq!(
            rt.eval_context().object_parent_name(b"keep").unwrap(),
            vec![1]
        );
    }

    #[test]
    fn flip_delete_never_moves_or_deletes_reserved_host_screen_objects() {
        let mut rt = make_variable_runtime(vec![
            make_flip_command(1, 1, false, 0, b"", true, false, b""),
            make_exit(1, 11),
        ]);
        rt.eval_context_mut()
            .register_object(b"scene_root".to_vec());

        assert!(rt.eval_context().object_exists(b""));
        assert!(rt.eval_context().object_exists(&[1u8]));
        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
        rt.advance_time(1);
        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::Flip,
                ..
            }
        ));
        assert!(rt.eval_context().object_exists(b""));
        assert!(rt.eval_context().object_exists(&[1u8]));
        assert!(rt.eval_context().object_exists(b"scene_root"));
    }

    #[test]
    fn flip_act_one_moves_only_listed_roots_to_incoming_screen() {
        let mut rt = make_variable_runtime(vec![
            make_flip_command(1, 1, true, 1, b"selected", false, false, b""),
            make_exit(1, 11),
        ]);
        {
            let ctx = rt.eval_context_mut();
            ctx.register_object(b"selected".to_vec());
            ctx.register_object(b"not_selected".to_vec());
        }
        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
        assert_eq!(
            rt.eval_context().object_parent_name(b"selected").unwrap(),
            vec![1]
        );
        assert!(rt
            .eval_context()
            .object_parent_name(b"not_selected")
            .unwrap()
            .is_empty());
        rt.advance_time(1);
        assert!(matches!(rt.step(), ProjectStepOutcome::Executed { .. }));
        assert!(rt.eval_context().object_in_primary(b"selected"));
        assert!(!rt.eval_context().object_in_primary(b"not_selected"));
    }

    #[test]
    fn flip_delete_removes_outgoing_roots_but_preserves_save_cabinet() {
        let mut rt = make_variable_runtime(vec![
            make_flip_command(1, 1, false, 1, b"incoming", true, false, b""),
            make_exit(1, 11),
        ]);
        {
            let ctx = rt.eval_context_mut();
            ctx.register_object(b"incoming".to_vec());
            ctx.register_object(b"discard".to_vec());
            ctx.register_object_with_kind(b"save_cabinet".to_vec(), 0x3B);
        }
        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
        rt.advance_time(1);
        assert!(matches!(rt.step(), ProjectStepOutcome::Executed { .. }));
        assert!(rt.eval_context().object_exists(b"incoming"));
        assert!(!rt.eval_context().object_exists(b"discard"));
        assert!(rt.eval_context().object_exists(b"save_cabinet"));
        assert!(rt.eval_context().is_save_cabinet(b"save_cabinet"));
    }

    #[test]
    fn flip_wipe_zero_finishes_on_the_next_vm_tick_without_clock_advance() {
        let mut rt = make_variable_runtime(vec![
            make_flip_command(0, 999, false, 0, b"", false, false, b""),
            make_exit(1, 11),
        ]);
        rt.eval_context_mut().register_object(b"obj".to_vec());
        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::Waiting { deadline_ms: 0, .. }
        ));
        assert_eq!(rt.eval_context().primary_screen(), 0);
        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::Flip,
                ..
            }
        ));
        assert_eq!(rt.eval_context().primary_screen(), 1);
    }

    #[test]
    fn flip_clock_advances_while_an_event_callback_temporarily_owns_the_vm_stack() {
        let mut rt = make_variable_runtime(vec![
            make_flip_command(1, 100, false, 0, b"", false, false, b""),
            make_exit(1, 11),
        ]);
        rt.eval_context_mut().register_object(b"button".to_vec());
        rt.eval_context_mut().set_object_property(
            b"button",
            72,
            EvalValue::String(b"vars.lsc:1".to_vec()),
        );

        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::Waiting {
                stop_event: false,
                ..
            }
        ));
        assert!(rt.emit_event(b"button", 72, Vec::new()).unwrap());
        assert!(rt.pending_flip.is_none());
        assert_eq!(rt.resume_flips.len(), 1);

        rt.advance_time(40);
        assert_eq!(rt.resume_flips[0].1.elapsed_ms, 40);
        let snapshot = rt.snapshot();
        rt.advance_time(20);
        assert_eq!(rt.resume_flips[0].1.elapsed_ms, 60);
        rt.restore_snapshot(snapshot).unwrap();
        assert_eq!(rt.resume_flips[0].1.elapsed_ms, 40);
    }

    #[test]
    fn flip_stop_event_blocks_host_event_dispatch_until_flip_finishes() {
        let mut rt = make_variable_runtime(vec![
            make_flip_command(1, 100, false, 0, b"", false, true, b""),
            make_exit(1, 11),
            make_exit(1, 22),
        ]);
        rt.eval_context_mut().register_object(b"button".to_vec());
        rt.eval_context_mut().set_object_property(
            b"button",
            72,
            EvalValue::String(b"vars.lsb".to_vec()),
        );
        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::Waiting {
                stop_event: true,
                ..
            }
        ));
        assert!(rt.emit_event(b"button", 72, Vec::new()).is_err());
        rt.advance_time(100);
        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::Flip,
                ..
            }
        ));
        assert!(rt.emit_event(b"button", 72, Vec::new()).unwrap());
    }

    #[test]
    fn timers_do_nothing_until_enabled() {
        let mut rt = timer_test_runtime();
        add_test_timer(&mut rt, b"T", 1000, false, false);
        rt.advance_time(5000);
        assert_eq!(rt.timer_fire_queue.len(), 0);
        rt.set_timers_enabled(true);
        rt.advance_time(100);
        assert_eq!(
            rt.timer_fire_queue.len(),
            0,
            "no burst for the time spent disabled"
        );
        run_to_end(&mut rt);
        assert_eq!(rt.timer_fire_count(), 0);
    }

    #[test]
    fn var_new_evaluates_and_stores_nonempty_initializer() {
        let init = make_value_parser(b"____arg", 1, ParamValue::Int(42));
        let mut runtime = make_variable_runtime(vec![make_var_new(b"answer", 1, init, 0)]);

        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::VarNew,
                pc: VmPc(0),
                ..
            }
        ));
        assert_eq!(
            runtime.eval_context().get(b"answer"),
            Some(&EvalValue::Int(42))
        );
    }

    #[test]
    fn calc_evaluates_expression_and_updates_variable() {
        let calc = make_value_parser(b"score", 1, ParamValue::Int(7));
        let mut runtime = make_variable_runtime(vec![make_calc(calc, 0)]);

        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::Calc,
                pc: VmPc(0),
                ..
            }
        ));
        assert_eq!(
            runtime.eval_context().get(b"score"),
            Some(&EvalValue::Int(7))
        );
        assert_eq!(runtime.total_executed(), 1);
    }

    #[test]
    fn var_del_removes_variable_and_var_exists_returns_false() {
        let mut runtime = make_variable_runtime(vec![make_var_del(b"obsolete", 0)]);

        runtime
            .eval_context_mut()
            .set(b"obsolete".to_vec(), EvalValue::Int(5));

        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::VarDel,
                pc: VmPc(0),
                ..
            }
        ));
        assert_eq!(runtime.eval_context().get(b"obsolete"), None);

        let var_exists = LiveParser {
            entries: vec![OpeData {
                type_id: OpeDataType::Func as u8,
                name: b"____arg".to_vec(),
                func: Some(0x32),
                operands: vec![Param {
                    type_id: 4,
                    value: ParamValue::StringBytes(b"obsolete".to_vec()),
                }],
            }],
        };

        assert!(!crate::vm_eval::evaluate_bool(&var_exists, runtime.eval_context_mut()).unwrap());
    }

    #[test]
    fn cinema_registers_object_exists_and_objdel_removes_it() {
        let page_path = b"objects.lsb".to_vec();
        let object_name = "移動ムービー".as_bytes().to_vec();

        // Cinema 的 PR_NAME 对应 bitmap bit 0。
        let cinema_type = CommandType::Cinema as usize;
        let mut command_params = vec![Vec::new(); cinema_type + 1];
        command_params[cinema_type] = vec![true];

        let name_parser = LiveParser {
            entries: vec![OpeData {
                type_id: OpeDataType::To as u8,
                name: b"____arg".to_vec(),
                func: None,
                operands: vec![Param {
                    type_id: 4,
                    value: ParamValue::StringBytes(object_name.clone()),
                }],
            }],
        };

        let cinema = make_command(
            CommandType::Cinema,
            0,
            11,
            vec![CommandField {
                name: "components",
                value: CommandFieldValue::LiveParserArray(vec![name_parser.clone()]),
            }],
        );

        let obj_del = make_command(
            CommandType::ObjDel,
            11,
            22,
            vec![CommandField {
                name: "Name",
                value: CommandFieldValue::LiveParser(name_parser),
            }],
        );

        let program = make_program(vec![cinema, obj_del]);

        let project = VmProject {
            pages: vec![VmPage {
                path: page_path.clone(),
                basename: page_path.clone(),
                program,
                command_params,
            }],
            page_index: HashMap::from([(page_path.clone(), 0)]),
        };

        let mut runtime = VmProjectRuntime::new(project, &page_path).unwrap();

        // 执行 Cinema：对象应该注册。
        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::Cinema,
                ..
            }
        ));

        assert!(runtime.eval_context().object_exists(&object_name));

        // Exists(对象名) 为 true。
        let exists_parser = LiveParser {
            entries: vec![OpeData {
                type_id: OpeDataType::Func as u8,
                name: b"____arg".to_vec(),
                func: Some(0x13),
                operands: vec![Param {
                    type_id: 4,
                    value: ParamValue::StringBytes(object_name.clone()),
                }],
            }],
        };

        assert_eq!(
            crate::vm_eval::evaluate_bool(&exists_parser, runtime.eval_context_mut(),).unwrap(),
            true
        );

        // VarExists(同名变量) 仍然为 false。
        let var_exists_parser = LiveParser {
            entries: vec![OpeData {
                type_id: OpeDataType::Func as u8,
                name: b"____arg".to_vec(),
                func: Some(0x32),
                operands: vec![Param {
                    type_id: 4,
                    value: ParamValue::StringBytes(object_name.clone()),
                }],
            }],
        };

        assert_eq!(
            crate::vm_eval::evaluate_bool(&var_exists_parser, runtime.eval_context_mut(),).unwrap(),
            false
        );

        // 执行 ObjDel：对象应该被删除。
        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::ObjDel,
                ..
            }
        ));

        assert!(!runtime.eval_context().object_exists(&object_name));

        // 删除后 Exists 为 false。
        assert_eq!(
            crate::vm_eval::evaluate_bool(&exists_parser, runtime.eval_context_mut(),).unwrap(),
            false
        );
    }

    #[test]
    fn runtime_snapshot_restores_call_stack_and_scope_two_shadow() {
        let page_a = b"snapshot\\caller.lsb".to_vec();
        let page_b = b"snapshot\\callee.lsb".to_vec();
        let program_a = make_program(vec![
            make_var_new(
                b"shared",
                1,
                make_value_parser(b"____arg", 1, ParamValue::Int(5)),
                0,
            ),
            make_call(&page_b, 0, 1, b"", vec![], 11),
            make_exit(1, 22),
        ]);
        let program_b = make_program(vec![
            make_var_new(
                b"shared",
                4,
                make_value_parser(b"____arg", 4, ParamValue::StringBytes(b"callee".to_vec())),
                0,
            ),
            make_exit(1, 11),
        ]);
        let project = VmProject {
            pages: vec![
                VmPage {
                    path: page_a.clone(),
                    basename: page_a.clone(),
                    command_params: vec![],
                    program: program_a,
                },
                VmPage {
                    path: page_b.clone(),
                    basename: page_b.clone(),
                    command_params: vec![],
                    program: program_b,
                },
            ],
            page_index: HashMap::from([(page_a.clone(), 0), (page_b.clone(), 1)]),
        };
        let mut runtime = VmProjectRuntime::new(project, &page_a).unwrap();
        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::VarNew,
                ..
            }
        ));
        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::CallEntered { .. }
        ));
        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::VarNew,
                ..
            }
        ));
        assert_eq!(
            runtime.eval_context().get(b"shared"),
            Some(&EvalValue::String(b"callee".to_vec()))
        );
        assert_eq!(runtime.eval_context().declared_type(b"shared"), Some(4));
        assert_eq!(runtime.call_depth(), 1);

        let snapshot = runtime.snapshot();
        runtime
            .eval_context_mut()
            .set(b"shared".to_vec(), EvalValue::Int(99));
        runtime.restore_snapshot(snapshot).unwrap();

        assert_eq!(runtime.current_page_index(), Some(1));
        assert_eq!(runtime.pc(), Some(VmPc(1)));
        assert_eq!(runtime.call_depth(), 1);
        assert_eq!(
            runtime.eval_context().get(b"shared"),
            Some(&EvalValue::String(b"callee".to_vec()))
        );
        assert_eq!(runtime.eval_context().declared_type(b"shared"), Some(4));
        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Returned { to_page: 0, .. }
        ));
        assert_eq!(
            runtime.eval_context().get(b"shared"),
            Some(&EvalValue::Int(5))
        );
        assert_eq!(runtime.eval_context().declared_type(b"shared"), Some(1));
    }

    fn make_game_save_for_regression(slot: i32, page: &[u8], label: u32, start: usize) -> Command {
        make_command(
            CommandType::GameSave,
            start,
            start + 11,
            vec![
                CommandField {
                    name: "No",
                    value: CommandFieldValue::LiveParser(make_value_parser(
                        b"____arg",
                        1,
                        ParamValue::Int(slot),
                    )),
                },
                CommandField {
                    name: "Page",
                    value: CommandFieldValue::Bytes(page.to_vec()),
                },
                CommandField {
                    name: "Label",
                    value: CommandFieldValue::U32(label),
                },
            ],
        )
    }

    fn make_game_load_for_regression(slot: i32, start: usize) -> Command {
        make_command(
            CommandType::GameLoad,
            start,
            start + 11,
            vec![CommandField {
                name: "No",
                value: CommandFieldValue::LiveParser(make_value_parser(
                    b"____arg",
                    1,
                    ParamValue::Int(slot),
                )),
            }],
        )
    }

    fn make_save_regression_runtime(commands: Vec<Command>) -> VmProjectRuntime {
        let a = b"save_regression\\caller.lsb".to_vec();
        let b = b"save_regression\\resume.lsb".to_vec();
        let project = VmProject {
            pages: vec![
                VmPage {
                    path: a.clone(),
                    basename: a.clone(),
                    command_params: vec![],
                    program: make_program(commands),
                },
                VmPage {
                    path: b.clone(),
                    basename: b.clone(),
                    command_params: vec![],
                    program: make_program(vec![
                        make_command(CommandType::Label, 0, 11, vec![]),
                        make_command(CommandType::Label, 11, 22, vec![]),
                        make_command(CommandType::Label, 22, 33, vec![]),
                    ]),
                },
            ],
            page_index: HashMap::from([(a.clone(), 0), (b, 1)]),
        };
        VmProjectRuntime::new(project, &a).unwrap()
    }

    #[test]
    fn runtime_resumes_calc_after_file_dialog_selection_and_cancel() {
        let calc = LiveParser {
            entries: vec![
                OpeData {
                    type_id: 11,
                    name: b"____open_result".to_vec(),
                    func: Some(0x94),
                    operands: vec![
                        Param {
                            type_id: 0,
                            value: ParamValue::StringBytes(b"selected_open".to_vec()),
                        },
                        Param {
                            type_id: 4,
                            value: ParamValue::StringBytes(b"Text|*.txt".to_vec()),
                        },
                    ],
                },
                OpeData {
                    type_id: 11,
                    name: b"____save_result".to_vec(),
                    func: Some(0x95),
                    operands: vec![
                        Param {
                            type_id: 0,
                            value: ParamValue::StringBytes(b"selected_save".to_vec()),
                        },
                        Param {
                            type_id: 4,
                            value: ParamValue::StringBytes(b"Save|*.sav".to_vec()),
                        },
                    ],
                },
            ],
        };
        let mut rt = make_save_regression_runtime(vec![make_calc(calc, 0)]);

        let first = match rt.step() {
            ProjectStepOutcome::FileDialogRequested { request } => request,
            other => panic!("expected SelectOpenFile request, got {:?}", other),
        };
        assert_eq!(first.function, 0x94);
        assert_eq!(first.filter, b"Text|*.txt");
        assert_eq!(rt.pending_file_dialog(), Some(&first));
        assert_eq!(
            rt.step(),
            ProjectStepOutcome::FileDialogRequested {
                request: first.clone()
            }
        );

        rt.complete_file_dialog(Some(b"G:\\docs\\chosen.txt".to_vec()))
            .unwrap();
        assert!(rt.pending_file_dialog().is_none());
        let second = match rt.step() {
            ProjectStepOutcome::FileDialogRequested { request } => request,
            other => panic!("expected SelectSaveFile request, got {:?}", other),
        };
        assert_eq!(second.function, 0x95);
        assert_eq!(second.filter, b"Save|*.sav");
        assert_eq!(
            rt.eval_context().get(b"selected_open"),
            Some(&EvalValue::String(b"G:\\docs\\chosen.txt".to_vec()))
        );

        rt.complete_file_dialog(None).unwrap();
        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::Calc,
                ..
            }
        ));
        assert!(rt.eval_context().get(b"selected_save").is_none());
        assert!(rt.pending_file_dialog().is_none());
        assert!(rt.complete_file_dialog(None).is_err());
    }

    #[test]
    fn runtime_resumes_calc_after_select_directory_and_normalizes_trailing_separator() {
        let calc = LiveParser {
            entries: vec![OpeData {
                type_id: 11,
                name: b"____directory_result".to_vec(),
                func: Some(0x96),
                operands: vec![Param {
                    type_id: 0,
                    value: ParamValue::StringBytes(b"selected_directory".to_vec()),
                }],
            }],
        };
        let mut rt = make_save_regression_runtime(vec![make_calc(calc, 0)]);
        let request = match rt.step() {
            ProjectStepOutcome::FileDialogRequested { request } => request,
            other => panic!("expected SelectDirectory request, got {:?}", other),
        };
        assert_eq!(request.function, 0x96);
        assert!(request.filter.is_empty());
        rt.complete_file_dialog(Some(b"S:\\exports".to_vec()))
            .unwrap();
        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::Calc,
                ..
            }
        ));
        assert_eq!(
            rt.eval_context().get(b"selected_directory"),
            Some(&EvalValue::String(b"S:\\exports\\".to_vec()))
        );
        assert!(rt.pending_file_dialog().is_none());
    }

    #[test]
    fn runtime_resumes_one_calc_across_two_save_screen_requests() {
        let first_path = b"mem:runtime_save_screen_first.gal";
        let second_path = b"mem:runtime_save_screen_second.gal";
        let calc = LiveParser {
            entries: vec![
                OpeData {
                    type_id: 11,
                    name: b"____first".to_vec(),
                    func: Some(0x89),
                    operands: vec![Param {
                        type_id: 4,
                        value: ParamValue::StringBytes(first_path.to_vec()),
                    }],
                },
                OpeData {
                    type_id: 11,
                    name: b"____second".to_vec(),
                    func: Some(0x89),
                    operands: vec![Param {
                        type_id: 4,
                        value: ParamValue::StringBytes(second_path.to_vec()),
                    }],
                },
            ],
        };
        let mut rt = make_save_regression_runtime(vec![make_calc(calc, 0)]);

        let first = match rt.step() {
            ProjectStepOutcome::SaveScreenRequested { request } => request,
            other => panic!("expected first SaveScreen request, got {:?}", other),
        };
        assert_eq!(first.path, first_path);
        assert_eq!(rt.pending_save_screen(), Some(&first));
        assert_eq!(
            rt.step(),
            ProjectStepOutcome::SaveScreenRequested {
                request: first.clone(),
            }
        );

        let first_bytes = b"runtime-test-first-screen";
        rt.complete_save_screen(first_bytes).unwrap();
        assert_eq!(
            crate::memory_db::get_file(first_path),
            Some(first_bytes.to_vec())
        );
        assert!(rt.pending_save_screen().is_none());

        let second = match rt.step() {
            ProjectStepOutcome::SaveScreenRequested { request } => request,
            other => panic!("expected second SaveScreen request, got {:?}", other),
        };
        assert_eq!(second.path, second_path);
        assert_ne!(second.path, first.path);
        assert_eq!(rt.pending_save_screen(), Some(&second));
        assert_eq!(
            rt.step(),
            ProjectStepOutcome::SaveScreenRequested {
                request: second.clone(),
            }
        );

        let second_bytes = b"runtime-test-second-screen";
        rt.complete_save_screen(second_bytes).unwrap();
        assert_eq!(
            crate::memory_db::get_file(second_path),
            Some(second_bytes.to_vec())
        );
        assert!(rt.pending_save_screen().is_none());

        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::Executed {
                pc: VmPc(0),
                command_type: CommandType::Calc,
                ..
            }
        ));
        assert!(rt.pending_save_screen().is_none());
        assert!(rt.complete_save_screen(b"unexpected").is_err());
    }

    #[test]
    fn game_save_invalid_page_does_not_overwrite_existing_slot() {
        let slot = 7311i32;
        let b = b"save_regression\\resume.lsb";
        let mut rt = make_save_regression_runtime(vec![
            make_var_new(
                b"save_value",
                1,
                make_value_parser(b"____arg", 1, ParamValue::Int(5)),
                0,
            ),
            make_game_save_for_regression(slot, b, 1, 11),
            make_game_save_for_regression(slot, b"save_regression\\missing.lsb", 1, 22),
        ]);

        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::VarNew,
                ..
            }
        ));
        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::GameSave,
                ..
            }
        ));

        let old = rt.save_slots.get(&(slot as i64)).unwrap();
        assert_eq!(old.snapshot.current_page, 1);
        assert_eq!(old.snapshot.pc, VmPc(1));
        assert_eq!(
            old.snapshot.eval_context.get(b"save_value"),
            Some(&EvalValue::Int(5))
        );

        let _ = rt.step();
        assert_eq!(rt.status(), ProjectVmStatus::Blocked);

        let kept = rt
            .save_slots
            .get(&(slot as i64))
            .expect("invalid Page removed the old slot");
        assert_eq!(kept.snapshot.current_page, 1);
        assert_eq!(kept.snapshot.pc, VmPc(1));
        assert_eq!(
            kept.snapshot.eval_context.get(b"save_value"),
            Some(&EvalValue::Int(5))
        );
    }

    #[test]
    fn game_save_invalid_label_does_not_overwrite_existing_slot() {
        let slot = 7312i32;
        let b = b"save_regression\\resume.lsb";
        let mut rt = make_save_regression_runtime(vec![
            make_var_new(
                b"save_value",
                1,
                make_value_parser(b"____arg", 1, ParamValue::Int(17)),
                0,
            ),
            make_game_save_for_regression(slot, b, 1, 11),
            make_game_save_for_regression(slot, b, 99, 22),
        ]);

        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::VarNew,
                ..
            }
        ));
        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::GameSave,
                ..
            }
        ));
        assert_eq!(
            rt.save_slots.get(&(slot as i64)).unwrap().snapshot.pc,
            VmPc(1)
        );

        let _ = rt.step();
        assert_eq!(rt.status(), ProjectVmStatus::Blocked);

        let kept = rt
            .save_slots
            .get(&(slot as i64))
            .expect("invalid Label removed the old slot");
        assert_eq!(kept.snapshot.current_page, 1);
        assert_eq!(kept.snapshot.pc, VmPc(1));
        assert_eq!(
            kept.snapshot.eval_context.get(b"save_value"),
            Some(&EvalValue::Int(17))
        );
    }

    #[test]
    fn game_load_missing_slot_does_not_restore_or_advance_generation() {
        let mut rt = make_save_regression_runtime(vec![
            make_var_new(
                b"save_value",
                1,
                make_value_parser(b"____arg", 1, ParamValue::Int(23)),
                0,
            ),
            make_game_load_for_regression(7399, 11),
        ]);

        assert!(matches!(
            rt.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::VarNew,
                ..
            }
        ));
        let page = rt.current_page_index();
        let pc = rt.pc;
        let generation = rt.load_generation();
        let value = rt.eval_context().get(b"save_value").cloned();

        let _ = rt.step();
        assert_eq!(rt.status(), ProjectVmStatus::Blocked);
        assert_eq!(rt.current_page_index(), page);
        assert_eq!(rt.pc, pc);
        assert_eq!(rt.eval_context().get(b"save_value").cloned(), value);
        assert_eq!(rt.load_generation(), generation);
    }

    #[test]
    fn game_save_load_restores_target_page_pc_and_runtime_variables() {
        let page_a = b"save_test\\caller.lsb".to_vec();
        let page_b = b"save_test\\resume.lsb".to_vec();
        let slot = 7301i32;

        let save = make_command(
            CommandType::GameSave,
            11,
            22,
            vec![
                CommandField {
                    name: "No",
                    value: CommandFieldValue::LiveParser(make_value_parser(
                        b"____arg",
                        1,
                        ParamValue::Int(slot),
                    )),
                },
                CommandField {
                    name: "Page",
                    value: CommandFieldValue::Bytes(page_b.clone()),
                },
                CommandField {
                    name: "Label",
                    value: CommandFieldValue::U32(1),
                },
            ],
        );

        let load = make_command(
            CommandType::GameLoad,
            22,
            33,
            vec![CommandField {
                name: "No",
                value: CommandFieldValue::LiveParser(make_value_parser(
                    b"____arg",
                    1,
                    ParamValue::Int(slot),
                )),
            }],
        );

        let program_a = make_program(vec![
            make_var_new(
                b"save_value",
                1,
                make_value_parser(b"____arg", 1, ParamValue::Int(5)),
                0,
            ),
            save,
            load,
            make_command(CommandType::Exit, 33, 44, vec![]),
        ]);

        let program_b = make_program(vec![
            make_command(CommandType::Label, 0, 11, vec![]),
            make_command(CommandType::Label, 11, 22, vec![]),
            make_command(CommandType::Label, 22, 33, vec![]),
        ]);

        let project = VmProject {
            pages: vec![
                VmPage {
                    path: page_a.clone(),
                    basename: page_a.clone(),
                    command_params: vec![],
                    program: program_a,
                },
                VmPage {
                    path: page_b.clone(),
                    basename: page_b.clone(),
                    command_params: vec![],
                    program: program_b,
                },
            ],
            page_index: HashMap::from([(page_a.clone(), 0), (page_b.clone(), 1)]),
        };

        let mut runtime = VmProjectRuntime::new(project, &page_a).unwrap();

        // 初始化运行时变量。
        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::VarNew,
                ..
            }
        ));
        assert_eq!(
            runtime.eval_context().get(b"save_value"),
            Some(&EvalValue::Int(5))
        );

        // 保存目标是另一页的 PC 1，而不是 GameSave 后的当前 PC。
        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::GameSave,
                ..
            }
        ));

        // 故意破坏当前状态，确保读档必须恢复快照。
        runtime
            .eval_context_mut()
            .set(b"save_value".to_vec(), EvalValue::Int(99));
        assert_eq!(
            runtime.eval_context().get(b"save_value"),
            Some(&EvalValue::Int(99))
        );

        // GameLoad 必须恢复保存时的变量、页面和指定 PC。
        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::GameLoad,
                ..
            }
        ));

        assert_eq!(runtime.current_page_index(), Some(1));
        assert_eq!(runtime.current_page_path(), Some(page_b.as_slice()));
        assert_eq!(runtime.pc(), Some(VmPc(1)));
        assert_eq!(
            runtime.eval_context().get(b"save_value"),
            Some(&EvalValue::Int(5))
        );

        // 从恢复目标继续执行，证明恢复后的 PC 可以正常推进。
        let resumed = runtime.step();
        assert!(
            matches!(
                resumed,
                ProjectStepOutcome::Executed {
                    command_type: CommandType::Label,
                    ..
                }
            ),
            "unexpected outcome after restoring target PC: {resumed:?}"
        );
        assert_eq!(runtime.pc(), Some(VmPc(2)));
    }

    #[test]
    fn motion_ease_curves_are_monotonic_and_hit_endpoints() {
        for mt in [0, 1, 2, 7, -1] {
            assert_eq!(motion_ease(mt, 0.0), 0.0);
            assert_eq!(motion_ease(mt, 1.0), 1.0);
            let mut prev = 0.0;
            for i in 0..=100 {
                let v = motion_ease(mt, i as f64 / 100.0);
                assert!(v >= prev - 1e-12, "move_type {mt} not monotonic at {i}");
                prev = v;
            }
        }
        // 加速：前半程慢；减速：前半程快；线性居中
        assert!(motion_ease(1, 0.5) < 0.5);
        assert!(motion_ease(2, 0.5) > 0.5);
        assert_eq!(motion_ease(0, 0.5), 0.5);
        // 越界进度被钳制
        assert_eq!(motion_ease(2, 3.0), 1.0);
    }

    #[test]
    fn motion_value_quantizes_ints_and_lands_exactly_on_target() {
        let s = EvalValue::Int(100);
        let t = EvalValue::Int(150);
        assert_eq!(motion_value(&s, &t, 0, 0, 200), Some(EvalValue::Int(100)));
        assert_eq!(motion_value(&s, &t, 0, 100, 200), Some(EvalValue::Int(125)));
        assert_eq!(motion_value(&s, &t, 0, 200, 200), Some(EvalValue::Int(150)));
        // 向下：从起点向终点截断，不会越过终点
        let down = motion_value(&EvalValue::Int(300), &EvalValue::Int(200), 0, 1, 1000).unwrap();
        assert_eq!(down, EvalValue::Int(300));
        for e in 0..=1000u64 {
            let Some(EvalValue::Int(v)) =
                motion_value(&EvalValue::Int(300), &EvalValue::Int(200), 2, e, 1000)
            else {
                panic!()
            };
            assert!((200..=300).contains(&v), "overshoot at {e}: {v}");
        }
        // 布尔属性 1 -> 0：到期前保持 1（整数步进，截断），到期为 0
        let b = motion_value(&EvalValue::Int(1), &EvalValue::Int(0), 0, 1999, 2000);
        assert_eq!(b, Some(EvalValue::Int(1)));
        assert_eq!(
            motion_value(&EvalValue::Int(1), &EvalValue::Int(0), 0, 2000, 2000),
            Some(EvalValue::Int(0))
        );
        // 浮点保持连续
        assert_eq!(
            motion_value(&EvalValue::Float(0.0), &EvalValue::Float(1.0), 0, 1, 4),
            Some(EvalValue::Float(0.25))
        );
        // 非数值：不插值
        assert_eq!(
            motion_value(
                &EvalValue::String(b"a".to_vec()),
                &EvalValue::Int(1),
                0,
                1,
                2
            ),
            None
        );
    }

    fn test_call_frame(page: usize, return_pc: usize, result: &[u8], marker: i64) -> VmCallFrame {
        VmCallFrame {
            caller_page: page,
            return_pc: VmPc(return_pc),
            result: result.to_vec(),
            params: Vec::new(),
            param_values: Vec::new(),
            previous_param_str: Some(EvalValue::Int(marker)),
            previous_param_count: Some(EvalValue::Int(marker + 1)),
            previous_result: Some(EvalValue::Int(marker + 2)),
        }
    }

    #[test]
    fn delete_stack_event_frame_defers_sender_restore_until_child_returns() {
        let mut rt = timer_test_runtime();

        rt.eval_context_mut()
            .set(b"@Sender".to_vec(), EvalValue::String(b"menu".to_vec()));

        {
            let ctx = rt.eval_context_mut();
            ctx.register_object(b"sender_event".to_vec());
            ctx.set_object_property(
                b"sender_event",
                TIMER_PR_ONNOTIFY,
                EvalValue::String(b"vars.lsc:4".to_vec()),
            );
        }

        assert!(rt
            .emit_event(b"sender_event", TIMER_PR_ONNOTIFY, Vec::new())
            .unwrap());
        assert_eq!(rt.call_stack.len(), 1);
        assert_eq!(
            rt.eval_context().get(b"@Sender"),
            Some(&EvalValue::String(b"sender_event".to_vec()))
        );

        // 模拟事件回调内部的子调用：现在事件帧不再是活动回调的唯一返回帧。
        rt.call_stack.push(test_call_frame(0, 1, b"", 900));
        rt.sync_stack_count();
        assert_eq!(rt.call_stack.len(), 2);

        // 内部 0 对应脚本层 DeleteStack(1)：删除事件回调帧。
        assert!(rt.delete_stack_frame(0));
        assert_eq!(rt.call_stack.len(), 1);
        assert_eq!(
            rt.eval_context().get(b"@Sender"),
            Some(&EvalValue::String(b"sender_event".to_vec())),
            "@Sender must remain the event sender while its child is active"
        );

        // 子调用返回，栈深度才低于事件队列登记深度。
        let from_page = rt.current_page;
        let from_pc = rt.pc;
        assert!(rt.restore_call_frame(from_page, from_pc).is_some());
        assert!(rt.call_stack.is_empty());

        let _ = rt.step();
        assert_eq!(
            rt.eval_context().get(b"@Sender"),
            Some(&EvalValue::String(b"menu".to_vec())),
            "@Sender must be restored after the child returns"
        );
    }

    #[test]
    fn delete_stack_event_frame_defers_auto_scrap_until_child_returns() {
        let mut rt = timer_test_runtime();

        {
            let ctx = rt.eval_context_mut();
            ctx.register_object(b"scrap_child".to_vec());
            ctx.set_object_property(
                b"scrap_child",
                TIMER_PR_ONNOTIFY,
                EvalValue::String(b"vars.lsc:4".to_vec()),
            );
            ctx.set_object_property(b"scrap_child", TIMER_PR_AUTOSCRAP, EvalValue::Bool(true));
        }

        assert!(rt
            .emit_event(b"scrap_child", TIMER_PR_ONNOTIFY, Vec::new())
            .unwrap());
        assert_eq!(rt.scrap_on_return.len(), 1);
        assert!(rt.eval_context().object_exists(b"scrap_child"));

        rt.call_stack.push(test_call_frame(0, 1, b"", 910));
        rt.sync_stack_count();

        assert!(rt.delete_stack_frame(0));
        assert_eq!(rt.call_stack.len(), 1);
        assert!(
            rt.eval_context().object_exists(b"scrap_child"),
            "AutoScrap must not destroy the object while the child call is active"
        );

        let from_page = rt.current_page;
        let from_pc = rt.pc;
        assert!(rt.restore_call_frame(from_page, from_pc).is_some());
        assert!(rt.call_stack.is_empty());

        let _ = rt.step();
        assert!(
            !rt.eval_context().object_exists(b"scrap_child"),
            "AutoScrap must run after the child returns"
        );
    }

    #[test]
    fn delete_stack_event_frame_preserves_suspended_wait() {
        let mut rt = wait_on_exists(b"m", 0);
        {
            let ctx = rt.eval_context_mut();
            ctx.register_object(b"m".to_vec());
            ctx.set_menu_kind(b"m", Some(crate::menu_items::MenuKind::Text));
            ctx.set_object_property(b"m", 72, EvalValue::String(b"vars.lsc:2".to_vec()));
        }

        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
        assert_eq!(rt.waiting_menu(), Some(b"m".to_vec()));

        assert!(rt.emit_event(b"m", 72, Vec::new()).unwrap());
        assert_eq!(rt.waiting_menu(), None);
        assert_eq!(rt.resume_waits.len(), 1);

        // 在事件回调中再进入一层子调用。
        rt.call_stack.push(test_call_frame(0, 1, b"", 920));
        rt.sync_stack_count();

        assert!(rt.delete_stack_frame(0));
        assert_eq!(rt.call_stack.len(), 1);
        assert_eq!(
            rt.waiting_menu(),
            None,
            "the suspended wait must remain suspended while the child is active"
        );

        let from_page = rt.current_page;
        let from_pc = rt.pc;
        assert!(rt.restore_call_frame(from_page, from_pc).is_some());
        assert!(rt.call_stack.is_empty());

        assert!(matches!(rt.step(), ProjectStepOutcome::Waiting { .. }));
        assert_eq!(
            rt.waiting_menu(),
            Some(b"m".to_vec()),
            "the original menu wait must resume after the child returns"
        );

        rt.eval_context_mut().delete_object(b"m");
        assert!(matches!(rt.step(), ProjectStepOutcome::Executed { .. }));
    }

    #[test]
    fn delete_stack_nested_event_callbacks_restore_sender_lifo() {
        let mut rt = timer_test_runtime();

        rt.eval_context_mut()
            .set(b"@Sender".to_vec(), EvalValue::String(b"origin".to_vec()));

        {
            let ctx = rt.eval_context_mut();
            for name in [&b"outer_event"[..], &b"inner_event"[..]] {
                ctx.register_object(name.to_vec());
                ctx.set_object_property(
                    name,
                    TIMER_PR_ONNOTIFY,
                    EvalValue::String(b"vars.lsc:4".to_vec()),
                );
            }
        }

        assert!(rt
            .emit_event(b"outer_event", TIMER_PR_ONNOTIFY, Vec::new())
            .unwrap());
        assert!(rt
            .emit_event(b"inner_event", TIMER_PR_ONNOTIFY, Vec::new())
            .unwrap());
        assert_eq!(rt.call_stack.len(), 2);
        assert_eq!(
            rt.eval_context().get(b"@Sender"),
            Some(&EvalValue::String(b"inner_event".to_vec()))
        );

        // 内层 Exit：弹出内层事件回调帧。
        let inner = rt.step();
        assert!(
            matches!(inner, ProjectStepOutcome::Returned { .. }),
            "unexpected inner callback outcome: {inner:?}"
        );
        assert_eq!(rt.call_stack.len(), 1);
        assert_eq!(
            rt.eval_context().get(b"@Sender"),
            Some(&EvalValue::String(b"inner_event".to_vec())),
            "sender restoration is deferred until the next step"
        );

        // 下一次 step 开始先恢复内层 sender，再执行外层 Exit。
        let outer = rt.step();
        assert!(
            matches!(outer, ProjectStepOutcome::Returned { .. }),
            "unexpected outer callback outcome: {outer:?}"
        );
        assert!(rt.call_stack.is_empty());
        assert_eq!(
            rt.eval_context().get(b"@Sender"),
            Some(&EvalValue::String(b"outer_event".to_vec())),
            "inner callback must restore the outer callback's sender first"
        );

        // 再下一次 step 开始消费外层 sender_restore。
        let _ = rt.step();
        assert_eq!(
            rt.eval_context().get(b"@Sender"),
            Some(&EvalValue::String(b"origin".to_vec())),
            "outer callback must restore the original sender"
        );
    }

    #[test]
    fn delete_stack_collapses_frame_and_transfers_return_context() {
        let mut runtime = make_variable_runtime(vec![make_exit(1, 0)]);
        runtime.call_stack = vec![
            test_call_frame(10, 11, b"outer_result", 100),
            test_call_frame(20, 21, b"middle_result", 200),
            test_call_frame(30, 31, b"active_result", 300),
        ];
        runtime.sync_stack_count();

        assert!(runtime.delete_stack_frame(1));
        assert_eq!(runtime.call_stack.len(), 2);
        let active = runtime.call_stack.last().unwrap();
        assert_eq!(active.caller_page, 20);
        assert_eq!(active.return_pc, VmPc(21));
        assert_eq!(active.result, b"middle_result");
        assert_eq!(active.previous_param_str, Some(EvalValue::Int(200)));
        assert_eq!(active.previous_param_count, Some(EvalValue::Int(201)));
        assert_eq!(active.previous_result, Some(EvalValue::Int(202)));
        assert_eq!(
            runtime.eval_context().get(b"@StackCount"),
            Some(&EvalValue::Int(2))
        );
    }

    #[test]
    fn delete_stack_rebases_local_shadow_restore_chain() {
        let mut runtime = make_variable_runtime(vec![make_exit(1, 0)]);
        runtime.call_stack = vec![
            test_call_frame(0, 1, b"", 0),
            test_call_frame(0, 2, b"", 10),
            test_call_frame(0, 3, b"", 20),
        ];
        runtime
            .eval_context
            .set(b"shared".to_vec(), EvalValue::Int(30));
        runtime.local_shadows = vec![
            (1, b"shared".to_vec(), Some(EvalValue::Int(0)), Some(1)),
            (2, b"shared".to_vec(), Some(EvalValue::Int(10)), Some(2)),
            (3, b"shared".to_vec(), Some(EvalValue::Int(20)), Some(3)),
        ];

        assert!(runtime.delete_stack_frame(1));
        assert_eq!(
            runtime.eval_context().get(b"shared"),
            Some(&EvalValue::Int(30))
        );
        assert_eq!(runtime.local_shadows.len(), 2);
        assert_eq!(runtime.local_shadows[1].0, 2);
        assert_eq!(runtime.local_shadows[1].2, Some(EvalValue::Int(10)));
        assert_eq!(runtime.local_shadows[1].3, Some(2));
    }

    #[test]
    fn delete_stack_rejects_active_or_out_of_range_frame() {
        let mut runtime = make_variable_runtime(vec![make_exit(1, 0)]);
        runtime.call_stack = vec![
            test_call_frame(0, 1, b"", 0),
            test_call_frame(0, 2, b"", 10),
        ];
        runtime.sync_stack_count();
        assert!(!runtime.delete_stack_frame(1));
        assert!(!runtime.delete_stack_frame(99));
        assert_eq!(runtime.call_stack.len(), 2);
    }

    #[test]
    fn delete_stack_function_is_applied_by_runtime_calc() {
        let delete = LiveParser {
            entries: vec![OpeData {
                type_id: OpeDataType::Func as u8,
                name: b"____delete_stack".to_vec(),
                func: Some(0x9D),
                operands: vec![Param {
                    type_id: 1,
                    value: ParamValue::Int(4),
                }],
            }],
        };
        let mut runtime = make_variable_runtime(vec![make_calc(delete, 0), make_exit(1, 11)]);
        runtime.call_stack = vec![
            test_call_frame(10, 11, b"frame1_result", 100),
            test_call_frame(20, 21, b"frame2_result", 200),
            test_call_frame(30, 31, b"frame3_result", 300),
            test_call_frame(40, 41, b"frame4_result", 400),
            test_call_frame(50, 51, b"active_result", 500),
        ];
        runtime.sync_stack_count();

        assert!(matches!(
            runtime.step(),
            ProjectStepOutcome::Executed {
                command_type: CommandType::Calc,
                ..
            }
        ));
        assert_eq!(runtime.call_stack.len(), 4);
        // DeleteStack(4) 删除第 4 个挂起帧；活动帧继承其返回目标。
        let active = runtime.call_stack.last().unwrap();
        assert_eq!(active.caller_page, 40);
        assert_eq!(active.return_pc, VmPc(41));
        assert_eq!(active.result, b"frame4_result");
    }
}
