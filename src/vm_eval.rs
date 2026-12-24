use crate::lsb::{LiveParser, OpeData, OpeDataType, Param, ParamValue};
use chrono::{Datelike, Timelike};
use std::collections::{HashMap, HashSet};
use std::fmt;

thread_local! {
    static FUNC_CALL_COUNTS: std::cell::RefCell<std::collections::BTreeMap<u8, u64>> =
        std::cell::RefCell::new(std::collections::BTreeMap::new());
}

/// 当前线程内每个函数 ID 被求值的次数（含特殊求值器路径）。供无头路线测试统计“路线实际走到了哪些函数”。
pub fn function_call_counts() -> std::collections::BTreeMap<u8, u64> {
    FUNC_CALL_COUNTS.with(|c| c.borrow().clone())
}

pub fn reset_function_call_counts() {
    FUNC_CALL_COUNTS.with(|c| c.borrow_mut().clear());
}

/// 路线测试用的守卫：离开作用域（含 panic）时，把本线程的函数求值次数写到
/// `$LM_ROUTE_COUNTS_DIR/<label>.tsv`（每行 `0xNN<TAB>次数`）。环境变量未设置则什么都不做。
/// 用法：路线测试/脚本开头 `let _d = lm_wasm_probe::vm_eval::FuncCountDump::new("my_route");`
pub struct FuncCountDump(String);

impl FuncCountDump {
    /// 若设置了环境变量 `LM_ROUTE_LABEL`，文件名为 `<label>_<LM_ROUTE_LABEL>`，
    /// 这样同一个测试用不同按键路线反复运行时，每条路线各存一份，审计时再合并。
    pub fn new(label: &str) -> Self {
        reset_function_call_counts();
        let full = match std::env::var("LM_ROUTE_LABEL") {
            Ok(extra) if !extra.is_empty() => format!("{label}_{extra}"),
            _ => label.to_string(),
        };
        FuncCountDump(full)
    }
}

impl Drop for FuncCountDump {
    fn drop(&mut self) {
        let Ok(dir) = std::env::var("LM_ROUTE_COUNTS_DIR") else {
            return;
        };
        let _ = std::fs::create_dir_all(&dir);
        let text: String = function_call_counts()
            .iter()
            .map(|(id, n)| format!("0x{id:02X}\t{n}\n"))
            .collect();
        let _ = std::fs::write(
            std::path::Path::new(&dir).join(format!("{}.tsv", self.0)),
            text,
        );
    }
}

/// 需要宿主（浏览器/外壳）真正执行的副作用请求。VM 只记录，不静默吞掉。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostAction {
    /// SetWallPaper(路径, 模式)；脚本里模式取 1 或 2。
    SetWallPaper { path: Vec<u8>, mode: i64 },
    /// OpenUrl(地址)
    OpenUrl { url: Vec<u8> },
}

thread_local! {
    static HOST_ACTIONS: std::cell::RefCell<Vec<HostAction>> = std::cell::RefCell::new(Vec::new());
}

/// 取走并清空本线程累计的宿主动作请求。
pub fn drain_host_actions() -> Vec<HostAction> {
    HOST_ACTIONS.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn push_host_action(a: HostAction) {
    HOST_ACTIONS.with(|l| l.borrow_mut().push(a));
}

const PARAM_VAR: u8 = 0;
const PARAM_INT: u8 = 1;
const PARAM_FLOAT: u8 = 2;
const PARAM_FLAG: u8 = 3;
const PARAM_STR: u8 = 4;

const FUNC_GET_PROP: u8 = 0x02;
const FUNC_SET_PROP: u8 = 0x03;
const FUNC_GET_ARRAY_SIZE: u8 = 0x04;
const FUNC_ARRAY_TO_STRING: u8 = 0x1C;
const FUNC_SET_ARRAY: u8 = 0x15;
const FUNC_ADD_ARRAY: u8 = 0x42;
const FUNC_ADD_DELIMITER: u8 = 0x85;
const FUNC_COPY: u8 = 0x07;
const FUNC_JCOPY: u8 = 0x08;
const FUNC_LENGTH: u8 = 0x05;
const FUNC_JLENGTH: u8 = 0x06;
const FUNC_NOT: u8 = 0x14;
const FUNC_MIN: u8 = 0x7E;
const FUNC_MAX: u8 = 0x7F;
const FUNC_STR_TO_INT_DEF: u8 = 0x8A;
const FUNC_EXISTS: u8 = 0x13;
const FUNC_FILE_EXISTS: u8 = 0x47;
const FUNC_VAR_EXISTS: u8 = 0x32;
const FUNC_IS_DELIMITER: u8 = 0x51;
const FUNC_INT_TO_STR: u8 = 0x00;
const FUNC_FILL_MEM: u8 = 0x16;
const FUNC_STRING_TO_ARRAY: u8 = 0x1D;
const FUNC_INT: u8 = 0x25;
const FUNC_STRING_OF_CHAR: u8 = 0x52;
const FUNC_CALC: u8 = 0x88;
const FUNC_GET_ITEM: u8 = 0xA3;
const FUNC_INDEX_OF_MENU: u8 = 0x2F;
const FUNC_GET_GROUP_INDEX: u8 = 0x91;
const PR_PARENT: u8 = 1;
const PR_SOURCE: u8 = 2;
const PR_COUNT: u8 = 45;
const PR_TEXT: u8 = 50;
const PR_LEFT: u8 = 3;
const PR_TOP: u8 = 4;
const MAX_PARENT_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub enum EvalValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(Vec<u8>),
    Array(Vec<EvalValue>),
    Float80([u8; 10]),
}

impl EvalValue {
    /// CrySirror Value::truthy() compatibility.
    pub fn truthy(&self) -> bool {
        match self {
            Self::Bool(v) => *v,
            Self::Int(v) => *v != 0,
            Self::Float(v) => *v != 0.0,
            Self::Float80(raw) => float80_to_f64(raw) != 0.0,
            Self::String(bytes) => {
                let decoded = encoding_rs::SHIFT_JIS.decode_without_bom_handling(bytes).0;
                let value = decoded.trim();
                !value.is_empty() && value != "0" && !value.eq_ignore_ascii_case("false")
            }
            Self::Array(values) => !values.is_empty(),
            Self::Null => false,
        }
    }

    pub fn as_bool(&self) -> Result<bool, EvalError> {
        match self {
            Self::Bool(v) => Ok(*v),
            Self::Int(v) => Ok(*v != 0),
            other => Err(EvalError::TypeMismatch {
                expected: "Bool or Int",
                actual: value_type(other),
            }),
        }
    }

    pub fn as_int(&self) -> Result<i64, EvalError> {
        match self {
            Self::Int(v) => Ok(*v),
            other => Err(EvalError::TypeMismatch {
                expected: "Int",
                actual: value_type(other),
            }),
        }
    }
}

#[derive(Clone, Copy)]
enum LogicalBitwiseOp {
    Or,
    And,
    Xor,
}

fn eval_logical_bitwise(
    operator: u8,
    operands: &[EvalValue],
    op: LogicalBitwiseOp,
) -> Result<EvalValue, EvalError> {
    require_count(operator, operands, 2, "exactly two")?;

    // CrySirror: if either operand is Flag, both operands use truthy().
    if matches!(operands[0], EvalValue::Bool(_)) || matches!(operands[1], EvalValue::Bool(_)) {
        let a = operands[0].truthy();
        let b = operands[1].truthy();
        return Ok(EvalValue::Bool(match op {
            LogicalBitwiseOp::Or => a || b,
            LogicalBitwiseOp::And => a && b,
            LogicalBitwiseOp::Xor => a ^ b,
        }));
    }

    // Preserve the existing strict integer conversion in the bitwise path.
    let a = operands[0].as_int()?;
    let b = operands[1].as_int()?;
    Ok(EvalValue::Int(match op {
        LogicalBitwiseOp::Or => a | b,
        LogicalBitwiseOp::And => a & b,
        LogicalBitwiseOp::Xor => a ^ b,
    }))
}

/// CrySirror expr::binary（Plus/Minus/Mul/Mod/Or/And/Xor/Shift/ComboStr/比较）的逐字移植。
fn crys_binary(op: u8, a: &EvalValue, b: &EvalValue) -> Result<EvalValue, EvalError> {
    let int = |v: &EvalValue| crys_value_as_int(v) as i32;
    let is_numeric = |v: &EvalValue| {
        matches!(
            v,
            EvalValue::Int(_) | EvalValue::Float(_) | EvalValue::Bool(_) | EvalValue::Float80(_)
        )
    };
    let decode = |bytes: &[u8]| {
        encoding_rs::SHIFT_JIS
            .decode_without_bom_handling(bytes)
            .0
            .into_owned()
    };
    let is_float = |v: &EvalValue| match v {
        EvalValue::Float(_) | EvalValue::Float80(_) => true,
        EvalValue::String(s) => s.contains(&b'.'),
        _ => false,
    };
    let arith = |a: &EvalValue,
                 b: &EvalValue,
                 i: fn(i32, i32) -> i32,
                 f: fn(f64, f64) -> f64|
     -> EvalValue {
        if is_float(a) || is_float(b) {
            EvalValue::Float(f(crys_value_as_float(a), crys_value_as_float(b)))
        } else {
            EvalValue::Int(i64::from(i(int(a), int(b))))
        }
    };
    let concat = |a: &EvalValue, b: &EvalValue| {
        let mut out = crys_value_as_str(a);
        out.extend_from_slice(&crys_value_as_str(b));
        EvalValue::String(out)
    };
    Ok(match OpeDataType::from_byte(op) {
        Some(OpeDataType::Plus) => match (a, b) {
            (EvalValue::String(x), EvalValue::String(y)) => {
                let mut out = x.clone();
                out.extend_from_slice(y);
                EvalValue::String(out)
            }
            (EvalValue::String(sv), n) | (n, EvalValue::String(sv)) if is_numeric(n) => {
                if decode(sv).trim().parse::<f64>().is_ok() {
                    arith(a, b, |x, y| x.wrapping_add(y), |x, y| x + y)
                } else {
                    concat(a, b)
                }
            }
            _ => arith(a, b, |x, y| x.wrapping_add(y), |x, y| x + y),
        },
        Some(OpeDataType::Minus) => arith(a, b, |x, y| x.wrapping_sub(y), |x, y| x - y),
        Some(OpeDataType::Mul) => arith(a, b, |x, y| x.wrapping_mul(y), |x, y| x * y),
        Some(OpeDataType::Mod) => {
            let d = int(b);
            if d == 0 {
                return Err(EvalError::DivisionByZero);
            }
            EvalValue::Int(i64::from(int(a).wrapping_rem(d)))
        }
        Some(op @ (OpeDataType::Or | OpeDataType::And | OpeDataType::Xor)) => {
            if matches!(a, EvalValue::Bool(_)) || matches!(b, EvalValue::Bool(_)) {
                let (x, y) = (a.truthy(), b.truthy());
                EvalValue::Bool(match op {
                    OpeDataType::Or => x || y,
                    OpeDataType::And => x && y,
                    _ => x ^ y,
                })
            } else {
                let (x, y) = (int(a), int(b));
                EvalValue::Int(i64::from(match op {
                    OpeDataType::Or => x | y,
                    OpeDataType::And => x & y,
                    _ => x ^ y,
                }))
            }
        }
        Some(OpeDataType::ShiftL) => EvalValue::Int(i64::from(int(a).wrapping_shl(int(b) as u32))),
        Some(OpeDataType::ShiftR) => EvalValue::Int(i64::from(int(a).wrapping_shr(int(b) as u32))),
        Some(OpeDataType::ComboStr) => concat(a, b),
        Some(
            op @ (OpeDataType::Equal
            | OpeDataType::NEqual
            | OpeDataType::Big
            | OpeDataType::Small
            | OpeDataType::EBig
            | OpeDataType::ESmall),
        ) => {
            use std::cmp::Ordering;
            let numeric_str = |bytes: &[u8]| decode(bytes).trim().parse::<f64>().is_ok();
            let ord = match (a, b) {
                (EvalValue::String(x), EvalValue::String(y)) => decode(x).cmp(&decode(y)),
                (EvalValue::Bool(f), EvalValue::String(sv))
                | (EvalValue::String(sv), EvalValue::Bool(f))
                    if !numeric_str(sv) =>
                {
                    let ord = f.cmp(&EvalValue::String(sv.clone()).truthy());
                    if matches!(a, EvalValue::Bool(_)) {
                        ord
                    } else {
                        ord.reverse()
                    }
                }
                (EvalValue::String(sv), n) | (n, EvalValue::String(sv))
                    if is_numeric(n) && !numeric_str(sv) =>
                {
                    decode(&crys_value_as_str(a)).cmp(&decode(&crys_value_as_str(b)))
                }
                _ if matches!(a, EvalValue::Float(_) | EvalValue::Float80(_))
                    || matches!(b, EvalValue::Float(_) | EvalValue::Float80(_)) =>
                {
                    crys_value_as_float(a)
                        .partial_cmp(&crys_value_as_float(b))
                        .unwrap_or(Ordering::Equal)
                }
                _ => int(a).cmp(&int(b)),
            };
            EvalValue::Bool(match op {
                OpeDataType::Equal => ord == Ordering::Equal,
                OpeDataType::NEqual => ord != Ordering::Equal,
                OpeDataType::Big => ord == Ordering::Greater,
                OpeDataType::Small => ord == Ordering::Less,
                OpeDataType::EBig => ord != Ordering::Less,
                _ => ord != Ordering::Greater,
            })
        }
        _ => return Err(EvalError::UnknownOperator(op)),
    })
}

fn value_type(value: &EvalValue) -> &'static str {
    match value {
        EvalValue::Null => "Null",
        EvalValue::Bool(_) => "Bool",
        EvalValue::Int(_) => "Int",
        EvalValue::Float(_) => "Float",
        EvalValue::String(_) => "String",
        EvalValue::Array(_) => "Array",
        EvalValue::Float80(_) => "Float80",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ObjectParent {
    Screen(u8),
    Object(u32),
    Invalid,
}

/// One PushVar/PopVar target. Indices are signed because the upstream parser
/// accepts signed expressions; negative reads become empty strings and writes
/// reject them, matching the source value::element / set_element split.
#[derive(Debug, Clone)]
struct VariableBackup {
    name: Vec<u8>,
    indices: Vec<i64>,
    value: EvalValue,
}

/// 绘制列表的一项；列表顺序即绘制顺序（从后到前）。
#[derive(Debug, Clone, PartialEq)]
pub struct RenderItem {
    pub name: Vec<u8>,
    pub kind: u8,
    /// 父链相乘后的不透明度。
    pub alpha: u8,
    pub priority: i64,
    /// 屏幕坐标（画面左上角）。
    pub x: i64,
    pub y: i64,
    /// 量表条带 [目标x,y,宽,高, 源x,y,宽,高]；非量表或图片尺寸未知时为 None。
    pub parts: Option<Vec<[i64; 8]>>,
    pub repeat: bool,
    pub autoscrap: bool,
    /// BoxNew：[宽, 高, 填充色, 边框宽, 边框色]；颜色为 $BBGGRR，-1 = 不填充。
    pub fill: Option<[i64; 5]>,
    /// 有缩放/旋转时：[轴心屏幕x, y, 图内轴心x, y, 缩放x, y, 弧度]。
    pub transform: Option<[f64; 7]>,
    /// 图片亮度，255 = 原样。
    pub brightness: u8,
}

#[derive(Debug, Clone, Copy)]
struct ObjectMeta {
    serial: u32,
    kind: u8,
    parent: ObjectParent,
}

#[derive(Debug, Clone, Default)]
pub struct EvalContext {
    variables: HashMap<Vec<u8>, EvalValue>,
    objects: HashSet<Vec<u8>>,
    object_properties: HashMap<Vec<u8>, HashMap<u8, EvalValue>>,
    /// 与 PR_PARENT 属性并行维护的真实对象树。
    object_meta: HashMap<Vec<u8>, ObjectMeta>,
    /// 已分配的最大 serial；默认 0，因此首个对象 serial 为 1。
    next_object_serial: u32,
    /// 当前主屏幕。Flip 完成时在 0/1 之间交换。
    primary_screen: u8,
    /// 无头 UI 控件注册状态（例如 ListCompo）；菜单项勾选/选择状态由 host_ui 单独保存。
    ui_controls: HashMap<Vec<u8>, i64>,
    /// 菜单类对象的种类（Menu / PrevMenuNew）；项目列表不单独存储，按需从属性派生。
    menu_kinds: HashMap<Vec<u8>, crate::menu_items::MenuKind>,
    /// 活动 PropMotion 的任务名称；不属于普通运行时对象。
    motion_names: HashSet<Vec<u8>>,
    /// VarNew 声明的 LiveMaker 类型码（0..=4）。类型查询使用完整记录；
    /// Float 写入时的兼容转换仍只对 Int=1 / Str=4 生效。
    declared_types: HashMap<Vec<u8>, u8>,
    /// DeleteStack 是运行时调用栈操作；表达式层只排队，由 VmProjectRuntime 在求值结束后执行。
    delete_stack_enabled: bool,
    delete_stack_requests: Vec<usize>,
    /// PushVar/PopVar 的嵌套备份栈；随 EvalContext 快照一同保存。
    variable_stack: Vec<Vec<VariableBackup>>,
    /// AssignTemp 绑定的目标（变量名 + 下标）。`@Temp` 的读写重定向到它（CrySirror temp_target）。
    temp_target: Option<(Vec<u8>, Vec<usize>)>,
    /// GaugeNew 的动画状态。
    gauges: HashMap<Vec<u8>, crate::gauge::Gauge>,
}

impl EvalContext {
    pub fn new() -> Self {
        Self::default()
    }

    /// 仅由拥有真实调用栈的 VmProjectRuntime 在求值期间开启。
    pub fn set_delete_stack_enabled(&mut self, enabled: bool) {
        self.delete_stack_enabled = enabled;
    }

    /// 取走表达式层排队的 DeleteStack 请求。
    pub fn take_delete_stack_requests(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.delete_stack_requests)
    }

    pub fn set(&mut self, name: impl Into<Vec<u8>>, value: EvalValue) {
        let name = name.into();
        if name.eq_ignore_ascii_case(b"@temp") {
            if let Some((target, indices)) = self.temp_target.clone() {
                if indices.is_empty() {
                    self.variables.insert(target, value);
                } else if let Some(root) = self.variables.get_mut(&target) {
                    let _ = write_array_path(root, &indices, value);
                }
                return;
            }
        }
        self.variables.insert(name, value);
    }

    /// AssignTemp：把 `@Temp` 绑定到某个变量（可带下标）。
    pub fn bind_temp(&mut self, target: Vec<u8>, indices: Vec<usize>) {
        self.temp_target = Some((target, indices));
    }

    /// 读取 `@Temp` 的当前绑定值；未绑定时返回 None。
    fn read_temp_target(&self) -> Option<Result<EvalValue, EvalError>> {
        let (target, indices) = self.temp_target.as_ref()?;
        Some(match self.variables.get(target) {
            Some(root) => read_array_path(root, indices),
            None => Err(EvalError::UnknownVariable(target.clone())),
        })
    }

    pub fn get(&self, name: &[u8]) -> Option<&EvalValue> {
        self.variables.get(name)
    }

    pub fn contains(&self, name: &[u8]) -> bool {
        self.variables.contains_key(name)
    }

    /// 记录 VarNew 的声明类型。LiveMaker 类型码为 0..=4；
    /// 0 表示本地运行时的 Null/dynamic 声明，未知类型不保留。
    pub fn declare_type(&mut self, name: &[u8], type_id: u8) {
        if type_id <= 4 {
            self.declared_types.insert(name.to_vec(), type_id);
        } else {
            self.declared_types.remove(name);
        }
    }

    /// 返回变量的声明类型码；没有声明元数据时返回 None。
    pub fn declared_type(&self, name: &[u8]) -> Option<u8> {
        self.declared_types.get(name).copied()
    }

    /// 恢复 Scope=2 局部变量遮蔽前的声明类型。
    pub fn restore_declared_type(&mut self, name: &[u8], type_id: Option<u8>) {
        match type_id {
            Some(id) if id <= 4 => {
                self.declared_types.insert(name.to_vec(), id);
            }
            _ => {
                self.declared_types.remove(name);
            }
        }
    }

    /// 按变量的声明类型转换要存入的值（只处理 Float 值，见 coerce_float_for_type）。
    pub fn coerce_for_declared(&self, name: &[u8], value: EvalValue) -> EvalValue {
        match self.declared_types.get(name) {
            Some(&type_id) => coerce_float_for_type(type_id, value),
            None => value,
        }
    }

    /// 删除变量并返回原值。
    pub fn remove(&mut self, name: &[u8]) -> Option<EvalValue> {
        self.declared_types.remove(name);
        self.variables.remove(name)
    }

    /// 无头 UI 控件注册状态（例如 ListCompo）。
    pub fn set_ui_control(&mut self, name: impl AsRef<[u8]>, value: i64) {
        self.ui_controls.insert(name.as_ref().to_vec(), value);
    }

    pub fn get_ui_control(&self, name: &[u8]) -> i64 {
        *self.ui_controls.get(name).unwrap_or(&0)
    }

    pub fn variables(&self) -> &HashMap<Vec<u8>, EvalValue> {
        &self.variables
    }

    /// 注册一个运行时对象。未指定组件类型时按普通视觉对象处理。
    pub fn register_object(&mut self, name: impl Into<Vec<u8>>) {
        self.register_object_with_kind(name, 0);
    }

    /// 注册对象并记录 CrySirror 对应的 Kind/CommandType。
    pub fn register_object_with_kind(&mut self, name: impl Into<Vec<u8>>, kind: u8) {
        let name = name.into();
        if self.objects.insert(name.clone()) {
            self.next_object_serial = self.next_object_serial.saturating_add(1);
            let serial = self.next_object_serial;
            self.object_meta.insert(
                name,
                ObjectMeta {
                    serial,
                    kind,
                    parent: ObjectParent::Screen(self.primary_screen),
                },
            );
        } else if let Some(meta) = self.object_meta.get_mut(&name) {
            // 同名对象重建时保留 serial/父级，只更新组件类型。
            meta.kind = kind;
        } else {
            self.next_object_serial = self.next_object_serial.saturating_add(1);
            let serial = self.next_object_serial;
            self.object_meta.insert(
                name,
                ObjectMeta {
                    serial,
                    kind,
                    parent: ObjectParent::Screen(self.primary_screen),
                },
            );
        }
    }

    /// 返回对象的直接子对象名称。父子关系以 serial 为准，不读取 PR_PARENT 字符串。
    /// 返回对象的直接子对象名称，按字节序稳定排序。
    pub fn object_children(&self, name: &[u8]) -> Vec<Vec<u8>> {
        let Some(parent) = self.object_meta.get(name) else {
            return Vec::new();
        };
        let mut out: Vec<Vec<u8>> = self
            .object_meta
            .iter()
            .filter_map(|(child_name, child_meta)| {
                (child_meta.parent == ObjectParent::Object(parent.serial))
                    .then(|| child_name.clone())
            })
            .collect();
        out.sort();
        out
    }

    /// 返回指定屏幕上的直接根对象，不递归展开子对象。
    pub fn objects_on_screen(&self, screen: u8) -> Vec<Vec<u8>> {
        let mut out: Vec<Vec<u8>> = self
            .object_meta
            .iter()
            .filter_map(|(name, meta)| {
                (meta.parent == ObjectParent::Screen(screen)
                    && !name.is_empty()
                    && name.as_slice() != [1u8])
                .then(|| name.clone())
            })
            .collect();
        out.sort();
        out
    }

    fn render_int(&self, name: &[u8], property: u8, default: i64) -> i64 {
        // CrySirror Value::as_int：浮点截断，字符串解析失败为 0。
        self.get_object_property_explicit(name, property)
            .map(db_set_rec_no_value_to_int)
            .unwrap_or(default)
    }

    fn render_flag(&self, name: &[u8], property: u8) -> bool {
        self.get_object_property_explicit(name, property)
            .is_some_and(EvalValue::truthy)
    }

    /// FLOATZOOMX/Y；本 VM 尚未做属性规范化，只设过 ZOOMX/Y 时按 /256 换算。
    fn render_zoom(&self, name: &[u8], axis: usize) -> f64 {
        match self.get_object_property_explicit(name, [168, 169][axis]) {
            Some(EvalValue::Float(v)) => *v,
            Some(EvalValue::Float80(raw)) => float80_to_f64(raw),
            Some(v) => db_set_rec_no_value_to_int(v) as f64,
            None => self.render_int(name, [7, 132][axis], 256) as f64 / 256.0,
        }
    }

    /// Img/Button/Tile 的原图尺寸。
    fn render_picture(&self, name: &[u8]) -> Option<[i64; 2]> {
        if !matches!(self.object_meta[name].kind, 9 | 0x1E | 0x32) {
            return None;
        }
        match self.get_object_property_explicit(name, PR_SOURCE) {
            Some(EvalValue::String(source)) => {
                crate::memory_db::get_image_size(source).map(|(w, h)| [w, h])
            }
            _ => None,
        }
    }

    fn render_size(&self, name: &[u8], axis: usize) -> i64 {
        let explicit = self.render_int(name, [5, 6][axis], 0);
        match self.render_picture(name) {
            Some(pic) if explicit == 0 => {
                ((pic[axis] as f64 * self.render_zoom(name, axis)) as i64).max(1)
            }
            _ => explicit,
        }
    }

    /// 原版盒子定位 0x17451C/0x1747CC（CrySirror vm.rs `box_axis`），Tile 为 0x12EC10。
    fn render_box_axis(&self, name: &[u8], parent: Option<&[u8]>, base: i64, axis: usize) -> i64 {
        let kind = self.object_meta[name].kind;
        let left = self.render_int(name, [3, 4][axis], 0);
        if kind == 0x32 {
            return base.saturating_add(left);
        }
        let offset = self.render_int(name, [13, 14][axis], 0);
        let plus = self.render_int(name, [159, 160][axis], 0);
        let own = self.render_picture(name);
        let flip = self.render_flag(name, [111, 112][axis]) && own.is_some();
        let zoom256 = |n: &[u8]| {
            if matches!(self.object_meta[n].kind, 9 | 0x1E | 0x32 | 0x18 | 0x25) {
                (self.render_zoom(n, axis) * 256.0).trunc() as i64
            } else {
                256
            }
        };
        let z = zoom256(name);
        let poszoomed = self.render_flag(name, 100) && !self.render_rotated(name);
        // POSZOOMED 且父对象是同缩放的图片：放到父图的像素网格上。
        if let (true, Some(po), Some(own)) = (poszoomed, parent, own) {
            if let Some(pic) = self.render_picture(po).filter(|_| zoom256(po) == z) {
                let shown = self.render_size(po, axis);
                if shown > 0 {
                    let s = ((pic[axis] as f64 / shown as f64 * 65536.0).trunc() as i64).max(1);
                    let v = if flip {
                        (pic[axis] - (left - offset) - own[axis]) << 16
                    } else {
                        (left - offset) << 16
                    };
                    return base + v / s + i64::from(v % s > 0x7FFF) + plus;
                }
            }
        }
        let zoffset = if z == 256 { offset } else { z.saturating_mul(offset) / 256 };
        let shift = if flip { self.render_size(name, axis) - 1 - zoffset } else { zoffset };
        let left = if poszoomed { z.saturating_mul(left) / 256 } else { left };
        base.saturating_add(left).saturating_sub(shift).saturating_add(plus)
    }

    fn render_rotated(&self, name: &[u8]) -> bool {
        matches!(self.object_meta[name].kind, 9 | 0x1E)
            && [31u8, 167].iter().any(|&p| {
                self.get_object_property_explicit(name, p).is_some_and(EvalValue::truthy)
            })
    }

    /// GaugeNew（原版绘制 0x147fe4，CrySirror gauge.rs `strips`）：SOURCE 左半是填充图，
    /// 按格宽平铺、不拉伸。右半的“延迟扣减”动画尚未实现，这里只给稳定状态。
    fn render_gauge(&self, name: &[u8]) -> Option<Vec<[i64; 8]>> {
        let Some(EvalValue::String(source)) = self.get_object_property_explicit(name, PR_SOURCE)
        else {
            return None;
        };
        let (sw, sh) = crate::memory_db::get_image_size(source)?;
        let cell = [sw / 2, sh];
        let axis = usize::from(self.render_flag(name, 126));
        let reverse = self.render_flag(name, 137);
        let bar = self.render_int(name, 157, 0);
        let extent = if bar > 0 { bar } else { cell[axis] };
        let (min, max) = (self.render_int(name, 123, 0), self.render_int(name, 124, 0));
        let range = max - min;
        if cell[0] <= 0 || cell[1] <= 0 || !(1..=16384).contains(&extent) || range <= 0 {
            return Some(Vec::new());
        }
        let (value, lost) = match self.gauges.get(name) {
            Some(g) => (g.fill, g.loss),
            None => (self.gauge_value(name), 0),
        };
        let length = |v: i64| {
            ((v as f64 * extent as f64 / range as f64).round_ties_even() as i64).clamp(0, extent)
        };
        let fill = length(value);
        let loss = length(lost).min(extent - fill);
        let period = cell[axis];
        let mut parts = Vec::new();
        // 左格画当前值，右格画尚未收回的扣减段。
        for (column, begin, end) in [(0, 0, fill), (1, fill, fill + loss)] {
        let mut pos = begin;
        while pos < end {
            let phase = pos % period;
            let n = (end - pos).min(period - phase);
            let mut dst = [0, 0, cell[0], cell[1]];
            dst[axis] = if (axis == 1) != reverse { extent - pos - n } else { pos };
            dst[2 + axis] = n;
            let mut src = [0, 0, cell[0], cell[1]];
            src[axis] = if axis == 1 { period - phase - n } else { phase };
            src[2 + axis] = n;
            parts.push([dst[0], dst[1], dst[2], dst[3], src[0] + column * cell[0], src[1], src[2], src[3]]);
            pos += n;
        }
        }
        Some(parts)
    }

    /// FLOATANGLE(167，弧度)；只设过 ANGLE(31) 时按 0..255 换算。
    fn render_angle(&self, name: &[u8]) -> f64 {
        match self.get_object_property_explicit(name, 167) {
            Some(EvalValue::Float(v)) => *v,
            Some(EvalValue::Float80(raw)) => float80_to_f64(raw),
            Some(v) => db_set_rec_no_value_to_int(v) as f64,
            None => self.render_int(name, 31, 0) as f64 * std::f64::consts::TAU / 255.0,
        }
    }

    /// `x`、`y` 是 render_draw_axis 给出的左上角（轴心减去缩放后的 OFFSET）。
    fn render_transform(&self, name: &[u8], x: i64, y: i64) -> Option<[f64; 7]> {
        if !matches!(self.object_meta[name].kind, 9 | 0x1E) {
            return None;
        }
        let pic = self.render_picture(name)?;
        let zoom = [0, 1].map(|a| self.render_zoom(name, a));
        let angle = self.render_angle(name);
        if zoom == [1.0, 1.0] && angle == 0.0 {
            return None;
        }
        let offset = [0, 1].map(|a| {
            let o = self.render_int(name, [13, 14][a], 0);
            if self.render_flag(name, [111, 112][a]) { pic[a] - 1 - o } else { o }
        });
        let pivot = [0, 1].map(|a| [x, y][a] as f64 + (offset[a] as f64 * zoom[a]).round());
        Some([pivot[0], pivot[1], offset[0] as f64, offset[1] as f64, zoom[0], zoom[1], angle])
    }

    /// 画面左上角。Img/Button 走锚点 0x12AB9C + PLUS − 缩放后的 OFFSET（0x12B01C）。
    fn render_draw_axis(&self, name: &[u8], base: i64, boxed: i64, axis: usize) -> i64 {
        if !matches!(self.object_meta[name].kind, 9 | 0x1E) {
            return boxed;
        }
        let zoom = self.render_zoom(name, axis);
        let left = self.render_int(name, [3, 4][axis], 0);
        let anchor = if self.render_flag(name, 100) && !self.render_rotated(name) {
            base.saturating_add((left as f64 * zoom).round_ties_even() as i64)
        } else {
            base.saturating_add(left)
        };
        let Some(pic) = self.render_picture(name) else {
            return anchor;
        };
        let mut offset = self.render_int(name, [13, 14][axis], 0);
        if self.render_flag(name, [111, 112][axis]) {
            offset = pic[axis] - 1 - offset;
        }
        anchor
            .saturating_add(self.render_int(name, [159, 160][axis], 0))
            .saturating_sub((offset as f64 * zoom).round() as i64)
    }

    /// primary 屏的绘制列表（docs/host-compose-matrix.md H-01~H-04）。
    /// 可见性与 ALPHA 沿父链继承、SaveCabinet 子树不画：CrySirror vm.rs `shown`（D 级）。
    /// 树先序、兄弟按 (PRIORITY, serial)：vm.rs `draw_order`（源码自注 inferred，E 级）。
    pub fn render_list(&self) -> Vec<RenderItem> {
        const ALPHA: u8 = 11;
        const PRIORITY: u8 = 12;
        const VISIBLE: u8 = 47;
        // 键：None = primary 屏根；Some(serial) = 父对象。
        let mut children: std::collections::BTreeMap<Option<u32>, Vec<(i64, u32, &Vec<u8>)>> =
            Default::default();
        for (name, meta) in &self.object_meta {
            let key = match meta.parent {
                ObjectParent::Screen(s) if s == self.primary_screen => None,
                ObjectParent::Object(serial) => Some(serial),
                _ => continue,
            };
            if Self::kind_is_visual(meta.kind) {
                let priority = self.render_int(name, PRIORITY, 0);
                children.entry(key).or_default().push((priority, meta.serial, name));
            }
        }
        for list in children.values_mut() {
            list.sort_by_key(|&(priority, serial, _)| std::cmp::Reverse((priority, serial)));
        }
        let mut out = Vec::new();
        // 栈里带父级累计 ALPHA；不可见节点不展开，子树随之跳过。
        let mut stack: Vec<(i64, u32, &Vec<u8>, i64, Option<&Vec<u8>>, [i64; 2])> = children
            .remove(&None)
            .unwrap_or_default()
            .into_iter()
            .map(|(p, s, n)| (p, s, n, 255, None, [0, 0]))
            .collect();
        while let Some((priority, serial, name, parent_alpha, parent, base)) = stack.pop() {
            let visible = self
                .get_object_property_explicit(name, VISIBLE)
                .map_or(true, EvalValue::truthy);
            if !visible {
                continue;
            }
            let kind = self.object_meta[name].kind;
            let alpha = parent_alpha * self.render_int(name, ALPHA, 255).clamp(0, 255) / 255;
            let parent = parent.map(Vec::as_slice);
            let boxed = [0, 1].map(|a| self.render_box_axis(name, parent, base[a], a));
            let [x, y] = [0, 1].map(|a| self.render_draw_axis(name, base[a], boxed[a], a));
            let parts = if kind == 0x35 { self.render_gauge(name) } else { None };
            out.push(RenderItem { name: name.clone(), kind, alpha: alpha as u8, priority, x, y, parts,
                repeat: self.render_flag(name, 29), autoscrap: self.render_flag(name, 71),
                fill: (kind == 8).then(|| [5, 6, 8, 9, 10].map(|p| self.render_int(name, p, 0))),
                transform: self.render_transform(name, x, y),
                brightness: self.render_int(name, 42, 255).clamp(0, 255) as u8 });
            if kind == 0x3B {
                continue; // SaveCabinet 自身无图，子对象不画。
            }
            if let Some(kids) = children.remove(&Some(serial)) {
                stack.extend(kids.into_iter().map(|(p, s, n)| (p, s, n, alpha, Some(name), boxed)));
            }
        }
        out
    }

    /// (对象名, PR_SOURCE)，按对象名排序。
    pub fn objects_with_source(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        let mut list: Vec<_> = self
            .object_meta
            .keys()
            .filter_map(|n| match self.get_object_property_explicit(n, PR_SOURCE) {
                Some(EvalValue::String(s)) => Some((n.clone(), s.clone())),
                _ => None,
            })
            .collect();
        list.sort();
        list
    }

    fn gauge_value(&self, name: &[u8]) -> i64 {
        let (min, max) = (self.render_int(name, 123, 0), self.render_int(name, 124, 0));
        let raw = self.render_int(name, 125, 0);
        if raw < min { min } else { raw.min(max) }
    }

    fn gauge_hold(&self, name: &[u8]) -> i64 {
        self.render_int(name, 120, 0) // PR_DURATION
    }

    /// 重新创建时丢弃旧状态。
    pub fn reset_gauge(&mut self, name: &[u8]) {
        self.gauges.remove(name);
    }

    pub fn gauges_active(&self) -> bool {
        self.gauges.values().any(crate::gauge::Gauge::playing)
    }

    /// 推进量表。新建的量表从 0 涨到当前值（CrySirror 创建时 change(0, value)）。
    pub fn tick_gauges(&mut self, dt_ms: u64) {
        let names: Vec<Vec<u8>> = self
            .object_meta
            .iter()
            .filter(|(_, m)| m.kind == 0x35)
            .map(|(n, _)| n.clone())
            .collect();
        for name in names {
            if !self.gauges.contains_key(&name) {
                let mut gauge = crate::gauge::Gauge::default();
                gauge.change(0, self.gauge_value(&name), self.gauge_hold(&name));
                self.gauges.insert(name.clone(), gauge);
            }
            if self.render_flag(&name, 27) {
                continue; // PR_PAUSED
            }
            let target = self.gauge_value(&name);
            let range = self.render_int(&name, 124, 0) - self.render_int(&name, 123, 0);
            let delay = self.render_int(&name, 26, 0);
            let Some(gauge) = self.gauges.get_mut(&name) else { continue };
            gauge.tick(target, range, delay, dt_ms);
        }
    }

    pub fn primary_screen(&self) -> u8 {
        self.primary_screen
    }

    /// TComFlip 完成时切换当前主屏幕。输入被限制为两个引擎屏幕之一。
    pub fn set_primary_screen(&mut self, screen: u8) {
        self.primary_screen = screen & 1;
    }

    pub fn back_screen(&self) -> u8 {
        self.primary_screen ^ 1
    }

    /// CrySirror parent_name：屏幕根按当前 primary 动态表示为空串或 \x01；对象父级返回其名称。
    pub fn object_parent_name(&self, object: &[u8]) -> Result<Vec<u8>, EvalError> {
        let Some(meta) = self.object_meta.get(object) else {
            return Err(EvalError::UnknownObjectProperty {
                object: object.to_vec(),
                property: PR_PARENT,
            });
        };
        match meta.parent {
            ObjectParent::Screen(screen) if screen == self.primary_screen => Ok(Vec::new()),
            ObjectParent::Screen(_) => Ok(vec![1]),
            ObjectParent::Object(serial) => self
                .object_meta
                .iter()
                .find_map(|(name, parent)| (parent.serial == serial).then(|| name.clone()))
                .ok_or_else(|| EvalError::UnknownObjectProperty {
                    object: object.to_vec(),
                    property: PR_PARENT,
                }),
            ObjectParent::Invalid => Err(EvalError::InvalidParameterType(PR_PARENT)),
        }
    }

    pub fn is_save_cabinet(&self, name: &[u8]) -> bool {
        self.object_meta
            .get(name)
            .is_some_and(|meta| meta.kind == 0x3B)
    }

    /// 只改真实对象树，不写入 PR_PARENT 属性。
    pub fn move_object_to_parent(&mut self, child: &[u8], parent: &[u8]) -> bool {
        let Some(parent_serial) = self.object_meta.get(parent).map(|m| m.serial) else {
            return false;
        };
        let Some(child_meta) = self.object_meta.get_mut(child) else {
            return false;
        };
        if child_meta.serial == parent_serial {
            return false;
        }
        child_meta.parent = ObjectParent::Object(parent_serial);
        true
    }

    /// 只改真实对象树，不写入 PR_PARENT 属性。
    pub fn move_object_to_screen(&mut self, name: &[u8], screen: u8) -> bool {
        let Some(meta) = self.object_meta.get_mut(name) else {
            return false;
        };
        meta.parent = ObjectParent::Screen(screen);
        true
    }

    /// 将对象键改名，同时迁移所有以对象名为键的运行时索引。
    /// serial 不变，因此现有子对象的真实 parent 引用仍然有效。
    fn rename_object_key(&mut self, old: &[u8], new: Vec<u8>) -> bool {
        if self.objects.contains(&new) || !self.objects.contains(old) {
            return false;
        }

        self.objects.remove(old);
        self.objects.insert(new.clone());

        if let Some(meta) = self.object_meta.remove(old) {
            self.object_meta.insert(new.clone(), meta);
        }

        if let Some(mut props) = self.object_properties.remove(old) {
            // CrySirror p::NAME 对应属性 0；只更新确实等于旧名称的字符串值。
            if let Some(EvalValue::String(value)) = props.get_mut(&0) {
                if value.as_slice() == old {
                    *value = new.clone();
                }
            }
            self.object_properties.insert(new.clone(), props);
        }

        if let Some(kind) = self.menu_kinds.remove(old) {
            self.menu_kinds.insert(new.clone(), kind);
        }
        if let Some(value) = self.ui_controls.remove(old) {
            self.ui_controls.insert(new.clone(), value);
        }
        if self.motion_names.remove(old) {
            self.motion_names.insert(new);
        }
        true
    }

    /// CrySirror make_room(name, true) + cabinet 创建逻辑。
    /// 同名视觉对象改名；同名非视觉对象删除；已有同名 SaveCabinet 复用。
    pub fn ensure_save_cabinet(&mut self, name: &[u8]) {
        if self.is_save_cabinet(name) {
            return;
        }

        if let Some(meta) = self.object_meta.get(name).copied() {
            if Self::kind_is_visual(meta.kind) {
                let mut stem = name.to_vec();
                if let Some(i) = stem.iter().rposition(|b| *b == b'_') {
                    let suffix = &stem[i + 1..];
                    if !suffix.is_empty()
                        && std::str::from_utf8(suffix)
                            .ok()
                            .and_then(|s| s.parse::<i32>().ok())
                            .is_some_and(|n| n >= 2)
                    {
                        stem.truncate(i);
                    }
                }

                let mut n: u32 = 2;
                loop {
                    let mut candidate = stem.clone();
                    candidate.push(b'_');
                    candidate.extend_from_slice(n.to_string().as_bytes());
                    if !self.objects.contains(&candidate) {
                        self.rename_object_key(name, candidate);
                        break;
                    }
                    n = n.saturating_add(1);
                }
            } else {
                self.delete_object(name);
            }
        }

        self.register_object_with_kind(name.to_vec(), 0x3B);
        if let Some(meta) = self.object_meta.get_mut(name) {
            // CrySirror SaveCabinet 固定创建在 Screen(0)。
            meta.parent = ObjectParent::Screen(0);
        }
    }

    /// 柜子没有直接子对象时删除；非柜对象不处理。
    pub fn delete_empty_save_cabinet(&mut self, name: &[u8]) -> bool {
        if !self.is_save_cabinet(name) || !self.object_children(name).is_empty() {
            return false;
        }
        self.delete_object(name)
    }

    /// 删除一个运行时对象及其属性/对象树元数据。
    pub fn delete_object(&mut self, name: &[u8]) -> bool {
        self.object_properties.remove(name);
        self.menu_kinds.remove(name);
        self.object_meta.remove(name);
        self.gauges.remove(name);
        self.objects.remove(name)
    }

    /// CrySirror Machine::delete recursively removes direct children first.
    pub fn delete_object_recursive(&mut self, name: &[u8]) -> bool {
        if !self.objects.contains(name) {
            return false;
        }
        let children = self.object_children(name);
        for child in children {
            self.delete_object_recursive(&child);
        }
        self.delete_object(name)
    }

    /// 检查普通运行时对象是否存在。
    pub fn object_exists(&self, name: &[u8]) -> bool {
        self.objects.contains(name)
    }

    /// 注册活动运动任务名称。它只参与 Exists 查询，不是普通对象。
    pub fn register_motion_name(&mut self, name: Vec<u8>) -> bool {
        self.motion_names.insert(name)
    }

    /// 注销活动运动任务名称。
    pub fn unregister_motion_name(&mut self, name: &[u8]) -> bool {
        self.motion_names.remove(name)
    }

    /// 表达式 Exists 查询：普通对象或活动运动任务。
    pub fn name_exists(&self, name: &[u8]) -> bool {
        self.objects.contains(name) || self.motion_names.contains(name)
    }

    fn kind_is_visual(kind: u8) -> bool {
        !matches!(kind, 0x0B | 0x2A | 0x39)
    }

    /// CrySirror resolve_parent：特殊屏幕标识优先，其余名称只接受视觉对象。
    fn resolve_object_parent(&self, value: &[u8]) -> ObjectParent {
        match value {
            b"" => ObjectParent::Screen(self.primary_screen),
            [1] => ObjectParent::Screen(self.primary_screen ^ 1),
            b"\x01BASE0" => ObjectParent::Screen(0),
            b"\x01BASE1" => ObjectParent::Screen(1),
            name => match self.object_meta.get(name) {
                Some(meta) if Self::kind_is_visual(meta.kind) => ObjectParent::Object(meta.serial),
                _ => ObjectParent::Screen(self.primary_screen),
            },
        }
    }

    /// 设置对象属性；PR_PARENT 同时更新真实对象树。
    pub fn set_object_property(&mut self, object: &[u8], property: u8, value: EvalValue) {
        let resolved_parent = if property == PR_PARENT {
            Some(match &value {
                EvalValue::String(parent) => self.resolve_object_parent(parent),
                // 直接 API 调用可能传入非字符串；保留无效状态，避免静默误判。
                _ => ObjectParent::Invalid,
            })
        } else {
            None
        };

        // VALUE(125) 变化启动动画，MIN/MAX(123/124) 变化直接到位。
        let gauge_old = (matches!(property, 123..=125)
            && self.gauges.contains_key(object)
            && self.render_int(object, property, 0) != db_set_rec_no_value_to_int(&value))
        .then(|| self.gauge_value(object));

        self.object_properties
            .entry(object.to_vec())
            .or_default()
            .insert(property, value);

        if let Some(old) = gauge_old {
            let new = self.gauge_value(object);
            let hold = self.gauge_hold(object);
            if let Some(gauge) = self.gauges.get_mut(object) {
                if property == 125 {
                    gauge.change(old, new, hold);
                } else {
                    gauge.settle(new);
                }
            }
        }

        if let Some(parent) = resolved_parent {
            if let Some(meta) = self.object_meta.get_mut(object) {
                meta.parent = parent;
            }
        }
    }

    /// 删除对象的一个属性（让它回到“从未设置”状态）。
    pub fn remove_object_property(&mut self, object: &[u8], property: u8) -> Option<EvalValue> {
        self.object_properties
            .get_mut(object)
            .and_then(|p| p.remove(&property))
    }

    /// 只读取脚本或运行时明确写入的对象属性，不应用 HOST_STUB 默认值。
    /// 用于诊断快照和需要区分“未设置”与“显式默认值”的宿主逻辑。
    pub fn get_object_property_explicit(&self, object: &[u8], property: u8) -> Option<&EvalValue> {
        self.object_properties
            .get(object)
            .and_then(|properties| properties.get(&property))
    }

    /// 与 CrySirror 对齐的 GetProp 语义。
    /// 属性索引是 0-based，合法范围为 0..173。
    /// 不存在的对象返回空字符串；存在对象的未设置属性返回上游缺省值。
    /// 注意：这里刻意不调用 get_object_property，避免 HOST_STUB 改变正式语义。
    pub fn get_prop_value(&self, object: &[u8], property_id: i64) -> Result<EvalValue, EvalError> {
        if !(0..173).contains(&property_id) {
            return Err(EvalError::InvalidObjectPropertyId(property_id));
        }
        let property = property_id as u8;

        if !self.object_exists(object) {
            return Ok(EvalValue::String(Vec::new()));
        }

        // 量表的 PR_PLAYING(138) 读取时现算，不写进对象属性。
        if let Some(gauge) = self.gauges.get(object).filter(|_| property == 138) {
            return Ok(EvalValue::Bool(gauge.playing()));
        }

        // 菜单 PR_COUNT 是派生值。
        if property == PR_COUNT && self.menu_kind(object).is_some() {
            return Ok(EvalValue::Int(self.menu_items(object)?.len() as i64));
        }

        // CrySirror parent_name：PR_PARENT 由真实对象树动态导出，屏幕根相对 primary 编码。
        if property == PR_PARENT {
            return self.object_parent_name(object).map(EvalValue::String);
        }

        // 本地宿主扩展：未设置的图片宽高可由 PR_SOURCE 对应的资源尺寸推导。
        if property == 5 || property == 6 {
            let unset = matches!(
                self.get_object_property_explicit(object, property),
                None | Some(EvalValue::Int(0))
            );
            if unset {
                if let Some(EvalValue::String(source)) =
                    self.get_object_property_explicit(object, PR_SOURCE)
                {
                    if let Some((width, height)) = crate::memory_db::get_image_size(source) {
                        return Ok(EvalValue::Int(if property == 5 { width } else { height }));
                    }
                }
            }
        }

        if let Some(value) = self.get_object_property_explicit(object, property) {
            return Ok(value.clone());
        }

        // CrySirror vm.rs::default_prop，属性索引为 0-based。
        Ok(match property {
            47 => EvalValue::Bool(true),                            // VISIBLE
            11 | 42 => EvalValue::Int(255),                         // ALPHA / BRIGHTNESS
            1 | 2 | 15 | 50 | 151 => EvalValue::String(Vec::new()), // PARENT / SOURCE / FONTNAME / TEXT / TAG
            _ => EvalValue::Int(0),
        })
    }

    /// 获取对象属性。
    pub fn get_object_property(&self, object: &[u8], property: u8) -> Option<&EvalValue> {
        let found = self
            .object_properties
            .get(object)
            .and_then(|properties| properties.get(&property));
        // 探针模式：缺失属性按已证实的类型占位并记日志（仅测试桩生效，不影响正式 VM）。
        if found.is_none() && host_stub_enabled() {
            log_missing_prop(object, property, self.objects.contains(object));
            // PR_PARENT(0x01) 在真实脚本中恒为字符串（根节点为空串 ""）；PR_ON* 与文本类属性为空串，其余为 0。
            let is_string_prop = property == PR_PARENT
                || (0x21..=0x2A).contains(&property)
                || matches!(property, 0x2C | 0x2F | 0x49 | 0x4B | 0x4C | 0x4D | 0x4E);
            return Some(if is_string_prop {
                &HOST_EMPTY
            } else {
                &HOST_ZERO
            });
        }
        found
    }

    pub fn objects(&self) -> &HashSet<Vec<u8>> {
        &self.objects
    }

    /// 记录（或清除）对象的菜单种类；组件创建时调用，删除对象时一并清除。
    pub fn set_menu_kind(&mut self, name: &[u8], kind: Option<crate::menu_items::MenuKind>) {
        match kind {
            Some(kind) => {
                self.menu_kinds.insert(name.to_vec(), kind);
            }
            None => {
                self.menu_kinds.remove(name);
            }
        }
    }

    pub fn menu_kind(&self, name: &[u8]) -> Option<crate::menu_items::MenuKind> {
        self.menu_kinds.get(name).copied()
    }

    /// 菜单项目（派生视图）。
    /// PrevMenuNew：PR_SOURCE 指向的 .lpm（宿主经 memory_db 注入），按文档顺序取 <Name>。
    /// Menu：PR_TEXT 按 StringToArray 的默认规则拆分。
    /// 未设置来源/文本时没有项目；.lpm 未注入时显式报错并由 memory_db 记入缺失列表。
    pub fn menu_items(&self, menu: &[u8]) -> Result<Vec<Vec<u8>>, EvalError> {
        self.menu_entries(menu)
            .map(|entries| entries.into_iter().map(|e| e.name).collect())
    }

    /// 菜单项目（含 .lpm 的 <Group>；Menu 文本没有分组信息）。
    pub fn menu_entries(&self, menu: &[u8]) -> Result<Vec<crate::menu_items::LpmItem>, EvalError> {
        use crate::menu_items::MenuKind;

        let kind = self.menu_kinds.get(menu).copied().ok_or_else(|| {
            if self.objects.contains(menu) {
                EvalError::NotAMenu(menu.to_vec())
            } else {
                EvalError::UnknownObject(menu.to_vec())
            }
        })?;
        let props = self.object_properties.get(menu);

        match kind {
            MenuKind::Prev => {
                let source = match props.and_then(|p| p.get(&PR_SOURCE)) {
                    Some(EvalValue::String(s)) => s.clone(),
                    Some(other) => {
                        return Err(EvalError::TypeMismatch {
                            expected: "String",
                            actual: value_type(other),
                        })
                    }
                    None => Vec::new(),
                };
                if source.is_empty() {
                    return Ok(Vec::new());
                }
                let data = crate::memory_db::get_file(&source)
                    .ok_or_else(|| EvalError::MenuSourceUnavailable(source.clone()))?;
                crate::menu_items::parse_lpm_entries(&data).map_err(EvalError::InvalidMenuSource)
            }
            MenuKind::Text => match props.and_then(|p| p.get(&PR_TEXT)) {
                Some(EvalValue::String(text)) => Ok(split_menu_text(text)
                    .into_iter()
                    .map(|name| crate::menu_items::LpmItem { name, group: None })
                    .collect()),
                Some(other) => Err(EvalError::TypeMismatch {
                    expected: "String",
                    actual: value_type(other),
                }),
                None => Ok(Vec::new()),
            },
        }
    }

    /// GetItem：下标（从 0 开始）→ 项名。越界显式报错，不返回默认值。
    pub fn menu_item_name(&self, menu: &[u8], index: i64) -> Result<Vec<u8>, EvalError> {
        let items = self.menu_items(menu)?;
        let idx = usize::try_from(index).map_err(|_| EvalError::InvalidArrayIndex(index))?;
        let len = items.len();
        items
            .into_iter()
            .nth(idx)
            .ok_or(EvalError::IndexOutOfRange { index: idx, len })
    }

    /// IndexOfMenu：项名 → 下标。找不到时显式报错（原引擎的返回值尚无证据）。
    fn find_object_meta_by_serial(&self, serial: u32) -> Option<&ObjectMeta> {
        self.object_meta.values().find(|meta| meta.serial == serial)
    }

    /// 沿真实父级链判断是否位于 SaveCabinet 对象之下。
    /// 与上游一致：缺失对象、断链、循环或超深均为 false。
    pub fn object_in_cabinet(&self, object: &[u8]) -> Result<bool, EvalError> {
        let Some(mut meta) = self.object_meta.get(object) else {
            return Ok(false);
        };

        let mut parent = meta.parent;
        for _ in 0..MAX_PARENT_DEPTH {
            match parent {
                ObjectParent::Screen(_) => return Ok(false),
                ObjectParent::Invalid => {
                    return Err(EvalError::InvalidParameterType(PR_PARENT));
                }
                ObjectParent::Object(serial) => {
                    let Some(parent_meta) = self.find_object_meta_by_serial(serial) else {
                        return Ok(false);
                    };
                    if parent_meta.kind == 0x3B {
                        return Ok(true);
                    }
                    meta = parent_meta;
                    parent = meta.parent;
                }
            }
        }
        Ok(false)
    }

    /// InPrimary = 非 Cabinet 且对象树根屏幕等于 primary_screen。
    pub fn object_in_primary(&self, object: &[u8]) -> bool {
        let Some(meta) = self.object_meta.get(object) else {
            return false;
        };
        if self.object_in_cabinet(object).unwrap_or(false) {
            return false;
        }

        let mut parent = meta.parent;
        for _ in 0..MAX_PARENT_DEPTH {
            match parent {
                ObjectParent::Screen(screen) => return screen == self.primary_screen,
                ObjectParent::Invalid => return false,
                ObjectParent::Object(serial) => {
                    let Some(parent_meta) = self.find_object_meta_by_serial(serial) else {
                        return false;
                    };
                    parent = parent_meta.parent;
                }
            }
        }
        false
    }

    pub fn menu_item_index(&self, menu: &[u8], item: &[u8]) -> Result<i64, EvalError> {
        let items = self.menu_items(menu)?;
        items
            .iter()
            .position(|name| name.as_slice() == item)
            .map(|i| i as i64)
            .ok_or_else(|| EvalError::MenuItemNotFound {
                menu: menu.to_vec(),
                item: item.to_vec(),
            })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum EvalError {
    UnknownOperator(u8),
    InvalidOperandCount {
        operator: u8,
        expected: &'static str,
        actual: usize,
    },
    UnknownVariable(Vec<u8>),
    UnknownTemporary(Vec<u8>),
    UnknownObject(Vec<u8>),
    UnknownObjectProperty {
        object: Vec<u8>,
        property: u8,
    },
    InvalidObjectPropertyId(i64),
    InvalidParameterType(u8),
    UnsupportedFloat80,
    TypeMismatch {
        expected: &'static str,
        actual: &'static str,
    },
    DivisionByZero,
    IntegerOverflow,
    InvalidArrayIndex(i64),
    IndexOutOfRange {
        index: usize,
        len: usize,
    },
    InvalidArrayAccess,
    MissingFunctionId,
    HostFunctionRequired(u8),
    InvalidFunctionArguments {
        function: u8,
        expected: &'static str,
        actual: usize,
    },
    DatabaseError(&'static str),
    ParentChainDepthExceeded {
        object: Vec<u8>,
        max_depth: usize,
    },
    NotAMenu(Vec<u8>),
    MenuItemNotFound {
        menu: Vec<u8>,
        item: Vec<u8>,
    },
    MenuSourceUnavailable(Vec<u8>),
    InvalidMenuSource(&'static str),
    MenuGroupUnsupported {
        menu: Vec<u8>,
        item: Vec<u8>,
        group: Option<i64>,
    },
}

impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownOperator(id) => write!(f, "unknown expression operator: {id:#04x}"),

            Self::InvalidOperandCount {
                operator,
                expected,
                actual,
            } => write!(
                f,
                "operator {operator:#04x}: expected {expected} operands, got {actual}"
            ),

            Self::UnknownVariable(name) => {
                write!(f, "unknown variable: {}", String::from_utf8_lossy(name))
            }

            Self::UnknownTemporary(name) => write!(
                f,
                "temporary variable not initialized: {}",
                String::from_utf8_lossy(name)
            ),

            Self::UnknownObject(object) => write!(
                f,
                "object does not exist: {}",
                String::from_utf8_lossy(object)
            ),

            Self::UnknownObjectProperty { object, property } => write!(
                f,
                "object property not found: {}[{property:#04x}]",
                String::from_utf8_lossy(object)
            ),

            Self::InvalidObjectPropertyId(id) => {
                write!(f, "object property id is outside valid range 0..173: {id}")
            }

            Self::InvalidParameterType(id) => write!(f, "unsupported parameter type: {id:#04x}"),

            Self::UnsupportedFloat80 => write!(f, "Float80 evaluation is not implemented yet"),

            Self::TypeMismatch { expected, actual } => {
                write!(f, "type mismatch: expected {expected}, got {actual}")
            }

            Self::DivisionByZero => write!(f, "division by zero"),

            Self::IntegerOverflow => write!(f, "integer arithmetic overflow"),

            Self::InvalidArrayIndex(index) => write!(f, "invalid array index: {index}"),

            Self::IndexOutOfRange { index, len } => {
                write!(f, "array index {index} out of range (length {len})")
            }

            Self::InvalidArrayAccess => write!(f, "invalid array or string access"),

            Self::MissingFunctionId => write!(f, "Func operator has no function id"),

            Self::HostFunctionRequired(id) => {
                write!(f, "function {id:#04x} requires host/runtime support")
            }

            Self::InvalidFunctionArguments {
                function,
                expected,
                actual,
            } => write!(
                f,
                "function {function:#04x}: expected {expected}, got {actual} arguments"
            ),

            Self::DatabaseError(reason) => write!(f, "database error: {reason}"),

            Self::ParentChainDepthExceeded { object, max_depth } => write!(
                f,
                "parent chain for {} exceeded max depth of {max_depth}",
                String::from_utf8_lossy(object)
            ),

            Self::NotAMenu(object) => write!(
                f,
                "object is not a menu: {}",
                String::from_utf8_lossy(object)
            ),

            Self::MenuItemNotFound { menu, item } => write!(
                f,
                "menu item not found: {}[{}]",
                String::from_utf8_lossy(menu),
                String::from_utf8_lossy(item)
            ),

            Self::MenuSourceUnavailable(path) => write!(
                f,
                "menu source file is not injected: {}",
                String::from_utf8_lossy(path)
            ),

            Self::InvalidMenuSource(reason) => write!(f, "invalid menu source: {reason}"),

            Self::MenuGroupUnsupported { menu, item, group } => write!(
                f,
                "menu item group is not supported: {}[{}] group={:?}",
                String::from_utf8_lossy(menu),
                String::from_utf8_lossy(item),
                group
            ),
        }
    }
}

impl std::error::Error for EvalError {}

#[derive(Debug, Clone)]
struct ArrayElementRef {
    root: Vec<u8>,
    indices: Vec<usize>,
}

pub struct LiveEvaluator<'a> {
    context: &'a mut EvalContext,
    temporaries: HashMap<Vec<u8>, EvalValue>,
    lvalue_refs: HashMap<Vec<u8>, ArrayElementRef>,
}

/// SaveScreen 交给宿主执行的截图请求。
#[derive(Debug, Clone, PartialEq)]
pub struct SaveScreenRequest {
    pub path: Vec<u8>,
    pub cx: Option<EvalValue>,
    pub cy: Option<EvalValue>,
}

/// SelectOpenFile / SelectSaveFile / SelectDirectory 的宿主选择请求。
/// filter 保留原始 CP932 字节；不在 VM 层解析或改写 Delphi 文件过滤器。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDialogRequest {
    pub function: u8,
    pub filter: Vec<u8>,
}

#[derive(Debug, Clone)]
enum PendingHostOperation {
    SaveScreen,
    FileDialog {
        function: u8,
        output_target: Vec<u8>,
    },
}

#[derive(Debug, Clone)]
enum HostCompletion {
    SaveScreen,
    FileDialog(Option<Vec<u8>>),
}

/// 可暂停的表达式求值进度。
#[derive(Debug, Clone)]
pub enum EvalProgress {
    Complete(EvalValue),
    HostRequest {
        request: SaveScreenRequest,
        continuation: EvalContinuation,
    },
    FileDialogRequested {
        request: FileDialogRequest,
        continuation: EvalContinuation,
    },
}

/// 表达式续体。字段私有，避免调用方破坏求值状态。
#[derive(Debug, Clone)]
pub struct EvalContinuation {
    parser: LiveParser,
    next_entry: usize,
    pending_name: Vec<u8>,
    temporaries: HashMap<Vec<u8>, EvalValue>,
    lvalue_refs: HashMap<Vec<u8>, ArrayElementRef>,
    pending_operation: PendingHostOperation,
}

impl<'a> LiveEvaluator<'a> {
    pub fn new(context: &'a mut EvalContext) -> Self {
        Self {
            context,
            temporaries: HashMap::new(),
            lvalue_refs: HashMap::new(),
        }
    }

    pub fn evaluate(&mut self, parser: &LiveParser) -> Result<EvalValue, EvalError> {
        self.temporaries.clear();
        self.lvalue_refs.clear();

        let mut result = EvalValue::Null;

        for entry in &parser.entries {
            let value = self.evaluate_entry(entry)?;
            let name = entry.name.clone();

            if name.starts_with(b"____") {
                self.temporaries.insert(name.clone(), value.clone());
            } else {
                let stored = self.context.coerce_for_declared(&name, value.clone());
                self.context.set(name.clone(), stored);
            }

            result = value;
        }

        Ok(result)
    }

    /// 可暂停求值入口。首次调用 continuation=None、host_completed=false；
    /// 现有 SaveScreen 调用方保持此兼容入口。
    pub fn evaluate_resumable(
        &mut self,
        parser: &LiveParser,
        continuation: Option<EvalContinuation>,
        host_completed: bool,
    ) -> Result<EvalProgress, EvalError> {
        let completion = if let Some(state) = continuation.as_ref() {
            if !host_completed {
                let function = match &state.pending_operation {
                    PendingHostOperation::SaveScreen => 0x89,
                    PendingHostOperation::FileDialog { function, .. } => *function,
                };
                return Err(EvalError::HostFunctionRequired(function));
            }
            Some(HostCompletion::SaveScreen)
        } else {
            None
        };
        self.evaluate_resumable_inner(parser, continuation, completion)
    }

    /// 完成一个文件选择请求后恢复原 Calc。selected_path=None 表示用户取消，
    /// 此时不改写输出变量并返回 Bool(false)。
    pub fn evaluate_resumable_file_dialog(
        &mut self,
        parser: &LiveParser,
        continuation: EvalContinuation,
        selected_path: Option<Vec<u8>>,
    ) -> Result<EvalProgress, EvalError> {
        self.evaluate_resumable_inner(
            parser,
            Some(continuation),
            Some(HostCompletion::FileDialog(selected_path)),
        )
    }

    fn evaluate_resumable_inner(
        &mut self,
        parser: &LiveParser,
        continuation: Option<EvalContinuation>,
        completion: Option<HostCompletion>,
    ) -> Result<EvalProgress, EvalError> {
        let (owned_parser, mut next_entry, mut result) = match continuation {
            Some(state) => {
                self.temporaries = state.temporaries;
                self.lvalue_refs = state.lvalue_refs;
                let value = match (state.pending_operation, completion) {
                    (PendingHostOperation::SaveScreen, Some(HostCompletion::SaveScreen)) => {
                        EvalValue::Int(0)
                    }
                    (
                        PendingHostOperation::FileDialog {
                            function,
                            output_target,
                        },
                        Some(HostCompletion::FileDialog(selected_path)),
                    ) => {
                        if let Some(mut path) = selected_path {
                            // CrySirror Actions::poll 为 SelectDirectory 返回带尾部反斜杠的路径。
                            // 保持 CP932 字节处理，不能将路径先转 Unicode 再猜分隔符。
                            if function == 0x96 && !path.ends_with(b"\\") && !path.ends_with(b"/") {
                                path.push(b'\\');
                            }
                            let output =
                                self.crys_declared_output(&output_target, EvalValue::String(path));
                            self.write_db_output(&output_target, output)?;
                            EvalValue::Bool(true)
                        } else {
                            EvalValue::Bool(false)
                        }
                    }
                    (PendingHostOperation::SaveScreen, Some(HostCompletion::FileDialog(_))) => {
                        return Err(EvalError::HostFunctionRequired(0x89));
                    }
                    (
                        PendingHostOperation::FileDialog { function, .. },
                        Some(HostCompletion::SaveScreen) | None,
                    ) => return Err(EvalError::HostFunctionRequired(function)),
                    (PendingHostOperation::SaveScreen, None) => {
                        return Err(EvalError::HostFunctionRequired(0x89));
                    }
                };
                self.store_entry_value(&state.pending_name, value.clone());
                (state.parser, state.next_entry, value)
            }
            None => {
                if completion.is_some() {
                    return Err(EvalError::HostFunctionRequired(0x89));
                }
                self.temporaries.clear();
                self.lvalue_refs.clear();
                (parser.clone(), 0, EvalValue::Null)
            }
        };

        while next_entry < owned_parser.entries.len() {
            let entry = &owned_parser.entries[next_entry];

            if OpeDataType::from_byte(entry.type_id) == Some(OpeDataType::Func) {
                match entry.func {
                    Some(0x89) => {
                        FUNC_CALL_COUNTS.with(|c| *c.borrow_mut().entry(0x89).or_insert(0) += 1);
                        let request = self.save_screen_request(entry)?;
                        let pending_name = entry.name.clone();
                        let resume_at = next_entry + 1;
                        return Ok(EvalProgress::HostRequest {
                            request,
                            continuation: EvalContinuation {
                                parser: owned_parser,
                                next_entry: resume_at,
                                pending_name,
                                temporaries: self.temporaries.clone(),
                                lvalue_refs: self.lvalue_refs.clone(),
                                pending_operation: PendingHostOperation::SaveScreen,
                            },
                        });
                    }
                    Some(function @ (0x94 | 0x95 | 0x96)) => {
                        FUNC_CALL_COUNTS
                            .with(|c| *c.borrow_mut().entry(function).or_insert(0) += 1);
                        let (request, output_target) = self.file_dialog_request(entry)?;
                        let pending_name = entry.name.clone();
                        let resume_at = next_entry + 1;
                        return Ok(EvalProgress::FileDialogRequested {
                            request,
                            continuation: EvalContinuation {
                                parser: owned_parser,
                                next_entry: resume_at,
                                pending_name,
                                temporaries: self.temporaries.clone(),
                                lvalue_refs: self.lvalue_refs.clone(),
                                pending_operation: PendingHostOperation::FileDialog {
                                    function,
                                    output_target,
                                },
                            },
                        });
                    }
                    _ => {}
                }
            }

            let value = self.evaluate_entry(entry)?;
            self.store_entry_value(&entry.name, value.clone());
            result = value;
            next_entry += 1;
        }

        Ok(EvalProgress::Complete(result))
    }

    fn store_entry_value(&mut self, name: &[u8], value: EvalValue) {
        if name.starts_with(b"____") {
            self.temporaries.insert(name.to_vec(), value);
        } else {
            let stored = self.context.coerce_for_declared(name, value);
            self.context.set(name.to_vec(), stored);
        }
    }

    fn file_dialog_request(
        &mut self,
        entry: &OpeData,
    ) -> Result<(FileDialogRequest, Vec<u8>), EvalError> {
        let function = entry.func.ok_or(EvalError::MissingFunctionId)?;
        if entry.operands.is_empty() {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "output variable",
                actual: 0,
            });
        }

        // CrySirror `out(0)`：第一个实参必须是可写变量；它允许尚未声明，
        // 因为文件对话框会在用户选择后创建/写入该输出值。
        let output_target = Self::db_output_target(&entry.operands[0])?;

        // CrySirror 对缺失 filter 使用空字符串；未初始化 VAR 也按空字符串，
        // 其他多余参数仍按表达式顺序求值，以保持表达式副作用顺序。
        let args = self.evaluate_operands_lenient(entry)?;
        let filter = args.get(1).map(crys_value_as_str).unwrap_or_default();

        Ok((FileDialogRequest { function, filter }, output_target))
    }

    fn save_screen_request(&mut self, entry: &OpeData) -> Result<SaveScreenRequest, EvalError> {
        // CrySirror：至少 1 个参数（路径 s(0)，任意类型转字符串）；n(1)/n(2) 是可选尺寸，
        // 其余参数（back 标志、临时导出标志）此处不影响请求，多余参数忽略。
        if entry.operands.is_empty() {
            return Err(EvalError::InvalidFunctionArguments {
                function: 0x89,
                expected: "path[, cx, cy]",
                actual: 0,
            });
        }
        let path = crys_value_as_str(&self.evaluate_param(&entry.operands[0])?);
        let cx = match entry.operands.get(1) {
            Some(p) => Some(self.evaluate_param(p)?),
            None => None,
        };
        let cy = match entry.operands.get(2) {
            Some(p) => Some(self.evaluate_param(p)?),
            None => None,
        };
        Ok(SaveScreenRequest { path, cx, cy })
    }

    fn evaluate_entry(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        if OpeDataType::from_byte(entry.type_id) == Some(OpeDataType::Func) {
            if let Some(id) = entry.func {
                FUNC_CALL_COUNTS.with(|c| *c.borrow_mut().entry(id).or_insert(0) += 1);
            }
            match entry.func {
                Some(FUNC_SET_ARRAY) => return self.set_array(entry),
                Some(FUNC_TRIM_ARRAY) => return self.trim_array(entry),
                Some(0x1F | 0xA4) => return self.sort_unique_array(entry),
                Some(FUNC_ADD_ARRAY) => return self.add_array(entry),
                Some(FUNC_FILL_MEM) => return self.fill_mem(entry),
                Some(FUNC_STRING_TO_ARRAY) => return self.string_to_array(entry),
                Some(0x48) => return self.load_text_file(entry),
                Some(0x09..=0x0C) => return self.string_ref_function(entry),
                Some(0x21) => return self.to_client_x(entry),
                Some(0x22) => return self.to_client_y(entry),
                Some(0x23) => return self.to_screen_x(entry),
                Some(0x24) => return self.to_screen_y(entry),
                Some(0x18 | 0x19) => return self.check_menu_item(entry),
                Some(0x82) => return self.get_var_type(entry),
                Some(FUNC_VAR_EXISTS) => return self.var_exists(entry),
                Some(0x86) => return self.list_save_caption(entry),
                Some(0x20) => return self.list_compo(entry),
                Some(0x46) => return self.copy_array(entry),
                Some(0x17) => return self.copy_mem(entry),
                Some(0x41) => return self.get_display_mode(entry),
                Some(0x43) => return self.insert_array(entry),
                Some(0x44) => return self.delete_array(entry),
                Some(0x89) => return self.save_screen(entry),
                Some(0x92) => return self.get_selected(entry),
                Some(0x35) => return self.decode_date_time(entry, true),
                Some(0x36) => return self.decode_date_time(entry, false),
                Some(0xA0) => return self.db_get_table(entry),
                Some(FUNC_CALC) => return self.eval_dynamic_calc(entry),
                _ => {}
            }
        }

        let operands = self.evaluate_operands(&entry.operands)?;

        match OpeDataType::from_byte(entry.type_id) {
            Some(OpeDataType::To) => {
                require_count(entry.type_id, &operands, 1, "exactly one")?;

                let value = operands[0].clone();

                if self.lvalue_refs.contains_key(&entry.name) {
                    self.write_lvalue(&entry.name, value.clone())?;
                }

                Ok(value)
            }

            // 以下运算符统一走 crys_binary（对齐 CrySirror expr::binary：任意类型按
            // as_int/as_float/as_str 转换，整数按 i32 回绕）。Div 例外，见下。
            Some(
                OpeDataType::Plus
                | OpeDataType::Minus
                | OpeDataType::Mul
                | OpeDataType::Mod
                | OpeDataType::Or
                | OpeDataType::And
                | OpeDataType::Xor
                | OpeDataType::ShiftL
                | OpeDataType::ShiftR
                | OpeDataType::ComboStr
                | OpeDataType::Equal
                | OpeDataType::NEqual
                | OpeDataType::Big
                | OpeDataType::Small
                | OpeDataType::EBig
                | OpeDataType::ESmall,
            ) => {
                require_count(entry.type_id, &operands, 2, "exactly two")?;
                crys_binary(entry.type_id, &operands[0], &operands[1])
            }

            // D-10：Int/Int 仍返回 Float（既有行为，注释称“LiveMaker division produces Float”），
            // CrySirror 为整数除法；操作数类型转换已对齐。除数为 0 仍报错。
            Some(OpeDataType::Div) => {
                require_count(entry.type_id, &operands, 2, "exactly two")?;
                let a = crys_value_as_float(&operands[0]);
                let b = crys_value_as_float(&operands[1]);
                if b == 0.0 {
                    return Err(EvalError::DivisionByZero);
                }
                Ok(EvalValue::Float(a / b))
            }

            Some(OpeDataType::Mod) => {
                require_count(entry.type_id, &operands, 2, "exactly two")?;
                let a = operands[0].as_int()?;
                let b = operands[1].as_int()?;
                if b == 0 {
                    return Err(EvalError::DivisionByZero);
                }
                Ok(EvalValue::Int(
                    a.checked_rem(b).ok_or(EvalError::IntegerOverflow)?,
                ))
            }

            Some(OpeDataType::Or) => self.logical_or(entry.type_id, &operands),

            Some(OpeDataType::And) => self.logical_and(entry.type_id, &operands),

            Some(OpeDataType::Xor) => {
                eval_logical_bitwise(entry.type_id, &operands, LogicalBitwiseOp::Xor)
            }

            Some(OpeDataType::DimTo) => {
                let value = self.array_access(entry.type_id, &operands)?;
                self.register_dim_reference(entry, &operands);
                Ok(value)
            }

            Some(OpeDataType::Func) => self.call_function(entry.func, &operands),

            Some(OpeDataType::Equal) => {
                self.compare(entry.type_id, &operands, |o| values_equal(&o[0], &o[1]))
            }

            Some(OpeDataType::NEqual) => {
                self.compare(entry.type_id, &operands, |o| !values_equal(&o[0], &o[1]))
            }

            Some(OpeDataType::Big) => self.compare_ordered(entry.type_id, &operands, |a, b| a > b),

            Some(OpeDataType::Small) => {
                self.compare_ordered(entry.type_id, &operands, |a, b| a < b)
            }

            Some(OpeDataType::EBig) => {
                self.compare_ordered(entry.type_id, &operands, |a, b| a >= b)
            }

            Some(OpeDataType::ESmall) => {
                self.compare_ordered(entry.type_id, &operands, |a, b| a <= b)
            }

            Some(OpeDataType::ShiftL) => {
                require_count(entry.type_id, &operands, 2, "exactly two")?;
                let a = operands[0].as_int()?;
                let b = operands[1].as_int()?;
                if !(0..64).contains(&b) {
                    return Err(EvalError::InvalidArrayIndex(b));
                }
                Ok(EvalValue::Int(
                    a.checked_shl(b as u32).ok_or(EvalError::IntegerOverflow)?,
                ))
            }

            Some(OpeDataType::ShiftR) => {
                require_count(entry.type_id, &operands, 2, "exactly two")?;
                let a = operands[0].as_int()?;
                let b = operands[1].as_int()?;
                if !(0..64).contains(&b) {
                    return Err(EvalError::InvalidArrayIndex(b));
                }
                Ok(EvalValue::Int(a >> b))
            }

            Some(OpeDataType::ComboStr) => {
                require_count(entry.type_id, &operands, 2, "exactly two")?;
                let mut out = value_to_cp932_bytes(&operands[0])?;
                out.extend_from_slice(&value_to_cp932_bytes(&operands[1])?);
                Ok(EvalValue::String(out))
            }

            Some(OpeDataType::None) => Err(EvalError::UnknownOperator(entry.type_id)),
            None => Err(EvalError::UnknownOperator(entry.type_id)),
        }
    }

    fn register_dim_reference(&mut self, entry: &OpeData, operands: &[EvalValue]) {
        if !entry.name.starts_with(b"____") || operands.len() < 2 {
            return;
        }

        let Some(first) = entry.operands.first() else {
            return;
        };

        if first.type_id != PARAM_VAR {
            return;
        }

        let ParamValue::StringBytes(base_name) = &first.value else {
            return;
        };

        let (root, mut indices) = if let Some(parent) = self.lvalue_refs.get(base_name) {
            (parent.root.clone(), parent.indices.clone())
        } else if !base_name.starts_with(b"____") && self.context.contains(base_name) {
            (base_name.clone(), Vec::new())
        } else {
            // A temporary array value is readable, but is not yet known
            // to represent a writable game-variable location.
            return;
        };

        for index_value in &operands[1..] {
            let Ok(index) = index_value.as_int() else {
                return;
            };
            let Ok(index) = usize::try_from(index) else {
                return;
            };
            indices.push(index);
        }

        // Only register references that resolve through actual arrays.
        let Some(root_value) = self.context.get(&root) else {
            return;
        };
        if read_array_path(root_value, &indices).is_err() {
            return;
        }

        self.lvalue_refs
            .insert(entry.name.clone(), ArrayElementRef { root, indices });
    }

    fn write_lvalue(&mut self, name: &[u8], value: EvalValue) -> Result<(), EvalError> {
        let Some(reference) = self.lvalue_refs.get(name).cloned() else {
            return Ok(());
        };

        let root_value = self
            .context
            .variables
            .get_mut(&reference.root)
            .ok_or_else(|| EvalError::UnknownVariable(reference.root.clone()))?;

        write_array_path(root_value, &reference.indices, value)
    }

    fn evaluate_operands(&self, params: &[Param]) -> Result<Vec<EvalValue>, EvalError> {
        params.iter().map(|p| self.evaluate_param(p)).collect()
    }

    fn evaluate_param(&self, param: &Param) -> Result<EvalValue, EvalError> {
        match (&param.type_id, &param.value) {
            (&PARAM_VAR, ParamValue::StringBytes(name)) => {
                if name.starts_with(b"____") {
                    if let Some(reference) = self.lvalue_refs.get(name) {
                        read_array_path(
                            self.context.get(&reference.root).ok_or_else(|| {
                                EvalError::UnknownVariable(reference.root.clone())
                            })?,
                            &reference.indices,
                        )
                    } else {
                        self.temporaries
                            .get(name)
                            .cloned()
                            .ok_or_else(|| EvalError::UnknownTemporary(name.clone()))
                    }
                } else if name.eq_ignore_ascii_case(b"@temp") && self.context.temp_target.is_some()
                {
                    self.context.read_temp_target().unwrap()
                } else {
                    self.context
                        .get(name)
                        .cloned()
                        .ok_or_else(|| EvalError::UnknownVariable(name.clone()))
                }
            }

            (&PARAM_STR, ParamValue::StringBytes(value)) => Ok(EvalValue::String(value.clone())),

            (&PARAM_INT, ParamValue::Int(value)) => Ok(EvalValue::Int(*value as i64)),

            (&PARAM_FLAG, ParamValue::Flag(value)) => Ok(EvalValue::Bool(*value != 0)),

            (&PARAM_FLOAT, ParamValue::Float80(raw)) => Ok(EvalValue::Float80(*raw)),

            (_, _) => Err(EvalError::InvalidParameterType(param.type_id)),
        }
    }

    /// CrySirror-compatible Plus operator.
    /// String + String always concatenates. String + numeric performs
    /// arithmetic only when the string parses as a number; otherwise it
    /// concatenates the textual representations.
    fn plus(&self, operator: u8, operands: &[EvalValue]) -> Result<EvalValue, EvalError> {
        require_count(operator, operands, 2, "exactly two")?;

        if let (EvalValue::String(a), EvalValue::String(b)) = (&operands[0], &operands[1]) {
            let mut out = a.clone();
            out.extend_from_slice(b);
            return Ok(EvalValue::String(out));
        }

        let string_numeric_pair = match (&operands[0], &operands[1]) {
            (EvalValue::String(bytes), other) if is_plus_numeric(other) => Some((bytes, other)),
            (other, EvalValue::String(bytes)) if is_plus_numeric(other) => Some((bytes, other)),
            _ => None,
        };

        if let Some((bytes, _)) = string_numeric_pair {
            let decoded = encoding_rs::SHIFT_JIS.decode_without_bom_handling(bytes).0;
            if decoded.trim().parse::<f64>().is_err() {
                let mut out = plus_to_string_bytes(&operands[0]);
                out.extend_from_slice(&plus_to_string_bytes(&operands[1]));
                return Ok(EvalValue::String(out));
            }
        }

        // CrySirror arith(): Float operands or a string containing '.'
        // select floating-point arithmetic. Otherwise use integer arithmetic.
        let float_mode = operands.iter().any(|v| {
            matches!(v, EvalValue::Float(_) | EvalValue::Float80(_))
                || match v {
                    EvalValue::String(bytes) => encoding_rs::SHIFT_JIS
                        .decode_without_bom_handling(bytes)
                        .0
                        .contains('.'),
                    _ => false,
                }
        });

        if float_mode {
            Ok(EvalValue::Float(
                plus_as_f64(&operands[0])? + plus_as_f64(&operands[1])?,
            ))
        } else {
            Ok(EvalValue::Int(
                plus_as_int(&operands[0])?
                    .checked_add(plus_as_int(&operands[1])?)
                    .ok_or(EvalError::IntegerOverflow)?,
            ))
        }
    }

    fn binary_arithmetic(
        &self,
        operator: u8,
        operands: &[EvalValue],
        int_op: impl FnOnce(i64, i64) -> Option<i64>,
        float_op: impl FnOnce(f64, f64) -> f64,
    ) -> Result<EvalValue, EvalError> {
        require_count(operator, operands, 2, "exactly two")?;

        // Preserve exact integer arithmetic whenever both operands are Int.
        if let (EvalValue::Int(a), EvalValue::Int(b)) = (&operands[0], &operands[1]) {
            return Ok(EvalValue::Int(
                int_op(*a, *b).ok_or(EvalError::IntegerOverflow)?,
            ));
        }

        // LiveMaker division produces Float. Subsequent arithmetic must
        // therefore support mixed Int/Float operands instead of rejecting
        // the Float as a type mismatch.
        let a = number_as_f64(&operands[0])?;
        let b = number_as_f64(&operands[1])?;

        Ok(EvalValue::Float(float_op(a, b)))
    }

    fn logical_or(&self, operator: u8, o: &[EvalValue]) -> Result<EvalValue, EvalError> {
        eval_logical_bitwise(operator, o, LogicalBitwiseOp::Or)
    }

    fn logical_and(&self, operator: u8, o: &[EvalValue]) -> Result<EvalValue, EvalError> {
        eval_logical_bitwise(operator, o, LogicalBitwiseOp::And)
    }

    fn compare(
        &self,
        operator: u8,
        o: &[EvalValue],
        predicate: impl FnOnce(&[EvalValue; 2]) -> bool,
    ) -> Result<EvalValue, EvalError> {
        require_count(operator, o, 2, "exactly two")?;
        let pair = [o[0].clone(), o[1].clone()];
        Ok(EvalValue::Bool(predicate(&pair)))
    }

    fn compare_ordered(
        &self,
        operator: u8,
        o: &[EvalValue],
        predicate: impl FnOnce(f64, f64) -> bool,
    ) -> Result<EvalValue, EvalError> {
        require_count(operator, o, 2, "exactly two")?;
        let (a, b) = match (&o[0], &o[1]) {
            (EvalValue::String(sa), rhs) if is_numeric_value(rhs) => {
                (parse_str_num(sa)?, number_as_f64(rhs)?)
            }
            (lhs, EvalValue::String(sb)) if is_numeric_value(lhs) => {
                (number_as_f64(lhs)?, parse_str_num(sb)?)
            }
            _ => (number_as_f64(&o[0])?, number_as_f64(&o[1])?),
        };
        Ok(EvalValue::Bool(predicate(a, b)))
    }

    fn array_access(&self, operator: u8, o: &[EvalValue]) -> Result<EvalValue, EvalError> {
        if o.len() < 2 {
            return Err(EvalError::InvalidOperandCount {
                operator,
                expected: "at least two",
                actual: o.len(),
            });
        }

        let mut current = o[0].clone();

        for index_value in &o[1..] {
            let index = index_value.as_int()?;
            if index < 0 {
                return Err(EvalError::InvalidArrayIndex(index));
            }
            let index = index as usize;

            current = match current {
                EvalValue::Array(items) => {
                    if let Some(item) = items.get(index) {
                        item.clone()
                    } else if host_stub_enabled() {
                        log_stub_array_oob("array", index, items.len());
                        EvalValue::Int(0)
                    } else {
                        return Err(EvalError::IndexOutOfRange {
                            index,
                            len: items.len(),
                        });
                    }
                }
                EvalValue::String(bytes) => {
                    if let Some(&byte) = bytes.get(index) {
                        EvalValue::Int(byte as i64)
                    } else if host_stub_enabled() {
                        log_stub_array_oob("string", index, bytes.len());
                        EvalValue::Int(0)
                    } else {
                        return Err(EvalError::IndexOutOfRange {
                            index,
                            len: bytes.len(),
                        });
                    }
                }
                _ => {
                    if host_stub_enabled() {
                        log_stub_array_oob("not-indexable", index, 0);
                        EvalValue::Int(0)
                    } else {
                        return Err(EvalError::InvalidArrayAccess);
                    }
                }
            };
        }

        Ok(current)
    }

    fn set_array(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        let function = FUNC_SET_ARRAY;

        if entry.operands.len() < 2 {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "an array variable and at least one dimension",
                actual: entry.operands.len(),
            });
        }

        let target = entry
            .operands
            .first()
            .ok_or(EvalError::InvalidFunctionArguments {
                function,
                expected: "an array variable and at least one dimension",
                actual: 0,
            })?;

        let name = match (&target.type_id, &target.value) {
            (&PARAM_VAR, ParamValue::StringBytes(name)) => name,
            _ => return Err(EvalError::InvalidParameterType(target.type_id)),
        };

        let dimension_values = self.evaluate_operands(&entry.operands[1..])?;
        let mut dimensions = Vec::with_capacity(dimension_values.len());

        for dimension in &dimension_values {
            let value = dimension.as_int()?;
            let size = usize::try_from(value).map_err(|_| EvalError::InvalidArrayIndex(value))?;
            dimensions.push(size);
        }

        // SetArray modifies the variable named by its first raw parameter.
        // Existing elements within the new dimensions are preserved.
        // 证据：真实脚本会对已有内容的数组再次 SetArray（如 ステータス…クリア 系 8->9，
        // 给存档里的通关标记数组扩容）。CrySirror 在此是“全部重置为默认值”，会丢这些标记，
        // 所以这里有意不对齐，保持保留旧元素。
        let previous = self.context.get(name).cloned();
        let resized = resize_array_dimensions(previous, &dimensions);
        self.context.set(name.clone(), resized);

        // LiveNovel documents SetArray as a procedure (no return value).
        Ok(EvalValue::Null)
    }

    fn add_array(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        let function = FUNC_ADD_ARRAY;

        let Some(first_param) = entry.operands.first() else {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "an output array variable",
                actual: 0,
            });
        };

        // Argument 0 is both the input value and output lvalue.
        let target = Self::db_output_target(first_param)?;

        // CrySirror reads_all_args() excludes AddArray:
        // unreadable VAR arguments become empty strings but retain references.
        // All provided operands are evaluated, including unused extra arguments.
        let mut values = Vec::with_capacity(entry.operands.len());
        for param in &entry.operands {
            let value = match self.evaluate_param(param) {
                Ok(value) => value,
                Err(EvalError::UnknownVariable(_)) | Err(EvalError::UnknownTemporary(_))
                    if param.type_id == PARAM_VAR =>
                {
                    EvalValue::String(Vec::new())
                }
                Err(error) => return Err(error),
            };
            values.push(value);
        }

        // Value::as_array(): clone arrays; empty strings become [];
        // other values become a one-element array.
        let mut items = values.first().map(crys_value_as_array).unwrap_or_default();

        // The second parameter is optional. Arrays are flattened one level.
        if let Some(value) = values.get(1) {
            match value {
                EvalValue::Array(more) => items.extend(more.iter().cloned()),
                scalar => items.push(scalar.clone()),
            }
        }

        let count = items.len() as i32;

        // CrySirror write_var() coerces array contents recursively to the
        // declared variable type. Resolve array-element proxies to their root.
        let declared_name = self
            .lvalue_refs
            .get(&target)
            .map(|reference| reference.root.clone())
            .unwrap_or_else(|| target.clone());

        let output = match self.context.declared_types.get(&declared_name).copied() {
            Some(type_id) => crys_coerce_for_declared_array_type(EvalValue::Array(items), type_id),
            None => EvalValue::Array(items),
        };

        self.write_db_output(&target, output)?;
        Ok(EvalValue::Int(i64::from(count)))
    }

    /// InsertArray(0x43)：InsertArray(数组变量, 位置, 值)。CrySirror 语义：
    /// 所有实参必须可读（目标变量不存在即报错）；目标按 Value::as_array；
    /// 位置缺省 0，负数按 0，超出长度夹到末尾；插入第 3 参数原值（数组不展开），
    /// 缺省插入空字符串；写回按声明类型递归转换；返回 Bool(true)。
    fn insert_array(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        let function = 0x43;
        let Some(first_param) = entry.operands.first() else {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "an array variable",
                actual: 0,
            });
        };
        let target = Self::db_output_target(first_param)?;
        let mut values = Vec::with_capacity(entry.operands.len());
        for param in &entry.operands {
            values.push(self.evaluate_param(param)?);
        }
        let mut items = crys_value_as_array(&values[0]);
        let at = usize::try_from(values.get(1).map_or(0, crys_value_as_int))
            .unwrap_or(0)
            .min(items.len());
        let item = values
            .get(2)
            .cloned()
            .unwrap_or_else(|| EvalValue::String(Vec::new()));
        items.insert(at, item);

        let declared_name = self
            .lvalue_refs
            .get(&target)
            .map(|reference| reference.root.clone())
            .unwrap_or_else(|| target.clone());
        let output = match self.context.declared_types.get(&declared_name).copied() {
            Some(type_id) => crys_coerce_for_declared_array_type(EvalValue::Array(items), type_id),
            None => EvalValue::Array(items),
        };
        self.write_db_output(&target, output)?;
        Ok(EvalValue::Bool(true))
    }

    /// CopyArray(0x46)：CopyArray(目标变量, 来源变量)，把来源数组深拷贝到目标变量。
    /// 证据：0083/0092 共 3 处，两个实参都是变量名，来源为数组变量（含 @ParamStr）；
    /// 参数顺序由 3 处一致的“新名在前、来源在后”推断，未对照引擎验证。
    /// 现按 CrySirror：来源缺失按空字符串，不做 String->数组推断（见 copy_value）。
    fn copy_array(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        self.copy_value(entry, 0x46)
    }

    /// CrySirror 的 CopyMem / CopyArray 完全相同：把第 2 参数原样写入第 1 参数引用的变量
    /// （缺省或读不到按空字符串），按声明类型写回，返回 Bool(true)。
    fn copy_value(&mut self, entry: &OpeData, function: u8) -> Result<EvalValue, EvalError> {
        let Some(first_param) = entry.operands.first() else {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "destination variable and source value",
                actual: 0,
            });
        };
        let target = Self::db_output_target(first_param)?;
        let args = self.evaluate_operands_lenient(entry)?;
        let value = args
            .get(1)
            .cloned()
            .unwrap_or_else(|| EvalValue::String(Vec::new()));
        let output = self.crys_declared_output(&target, value);
        self.write_db_output(&target, output)?;
        Ok(EvalValue::Bool(true))
    }

    /// 对应 CrySirror 的非 reads_all_args 函数：读不到的 VAR/临时变量实参按空字符串，其余错误照常返回。
    fn evaluate_operands_lenient(&mut self, entry: &OpeData) -> Result<Vec<EvalValue>, EvalError> {
        let mut values = Vec::with_capacity(entry.operands.len());
        for param in &entry.operands {
            let value = match self.evaluate_param(param) {
                Ok(value) => value,
                Err(EvalError::UnknownVariable(_)) | Err(EvalError::UnknownTemporary(_))
                    if param.type_id == PARAM_VAR =>
                {
                    EvalValue::String(Vec::new())
                }
                Err(error) => return Err(error),
            };
            values.push(value);
        }
        Ok(values)
    }

    /// write_var 的声明类型转换（数组逐元素递归），数组元素 lvalue 按根变量查类型。
    fn crys_declared_output(&self, target: &[u8], value: EvalValue) -> EvalValue {
        let declared_name = self
            .lvalue_refs
            .get(target)
            .map(|reference| reference.root.clone())
            .unwrap_or_else(|| target.to_vec());
        match self.context.declared_types.get(&declared_name).copied() {
            Some(type_id) => crys_coerce_for_declared_array_type(value, type_id),
            None => value,
        }
    }

    /// 取出两个变量名实参（PARAM_VAR）。
    fn var_name_operands(
        entry: &OpeData,
        function: u8,
        count: usize,
        expected: &'static str,
    ) -> Result<Vec<Vec<u8>>, EvalError> {
        if entry.operands.len() < count {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected,
                actual: entry.operands.len(),
            });
        }
        let mut names = Vec::new();
        for op in entry.operands.iter().take(count) {
            match (&op.type_id, &op.value) {
                (&PARAM_VAR, ParamValue::StringBytes(name)) => names.push(name.clone()),
                _ => return Err(EvalError::InvalidParameterType(op.type_id)),
            }
        }
        Ok(names)
    }

    /// CopyMem(0x17)：CopyMem(目标数组变量, 来源数组变量)。
    /// 证据：0112 唯一一处，紧跟 `SetArray(目标, GetArraySize(来源))`，即目标已按来源大小预先分配。
    /// 因此要求目标已存在且元素个数与来源相同，再整体拷贝；不一致就报错，不自动扩容。
    fn copy_mem(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        self.copy_value(entry, 0x17)
    }

    /// DeleteArray(0x44)：DeleteArray(数组变量, 起始下标, 个数)，从数组删除一段元素。
    /// 证据：0092 唯一一处 `CopyArray(S, @ParamStr)` 之后 `DeleteArray(S, 0, 1)`，随后 ArrayToString(S) 作为参数，
    /// 即去掉命令名 "MENU" 这个首元素。下标 0 起算；越界按 CrySirror 夹取，不报错。

    /// SortStr(0x1F) / UniqueArray(0xA4)：第一个参数是原地读写数组变量。
    /// SortStr: reverse=args[1], numeric=args[2]；返回 Int(0)。
    /// UniqueArray: 保留首次出现的元素及顺序；返回去重后的元素数量。
    fn sort_unique_array(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        let function = entry.func.ok_or(EvalError::MissingFunctionId)?;

        if entry.operands.is_empty() {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "at least one",
                actual: 0,
            });
        }

        // 第一个参数既是输入也是输出，必须保留原始 PARAM_VAR。
        let target = Self::db_output_target(&entry.operands[0])?;

        // 与普通函数调用一样，先求值全部参数，保留额外参数表达式的副作用。
        let args = self.evaluate_operands(&entry.operands)?;
        let input = args.first().ok_or(EvalError::InvalidFunctionArguments {
            function,
            expected: "at least one",
            actual: args.len(),
        })?;

        // CrySirror Value::as_array：Array 克隆；空字符串为空数组；
        // 其他标量包装成单元素数组。
        let mut values = match input {
            EvalValue::Array(items) => items.clone(),
            EvalValue::String(bytes) if bytes.is_empty() => Vec::new(),
            other => vec![other.clone()],
        };

        let result = match function {
            0xA4 => {
                // Value 原生相等性去重，保留首次出现顺序。
                let mut seen: Vec<EvalValue> = Vec::new();
                values.retain(|value| {
                    if seen.contains(value) {
                        false
                    } else {
                        seen.push(value.clone());
                        true
                    }
                });

                EvalValue::Int(values.len() as i32 as i64)
            }
            0x1F => {
                let reverse = args.get(1).is_some_and(|v| v.truthy());
                let numeric = args.get(2).is_some_and(|v| v.truthy());

                // sort_by 是稳定排序。字符串模式按 CP932 字节序比较；
                // 数值模式按 CrySirror as_float() + total_cmp 比较。
                values.sort_by(|a, b| {
                    let ordering = if numeric {
                        crys_value_as_float(a).total_cmp(&crys_value_as_float(b))
                    } else {
                        crys_value_as_str(a).cmp(&crys_value_as_str(b))
                    };

                    if reverse {
                        ordering.reverse()
                    } else {
                        ordering
                    }
                });

                EvalValue::Int(0)
            }
            _ => return Err(EvalError::HostFunctionRequired(function)),
        };

        self.write_db_output(&target, EvalValue::Array(values))?;
        Ok(result)
    }

    fn trim_array(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        let function = FUNC_TRIM_ARRAY;
        if entry.operands.len() != 1 {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "one",
                actual: entry.operands.len(),
            });
        }

        // TrimArray 的第一个参数同时是输入和输出变量。
        // 必须从原始 PARAM_VAR 取得目标，不能只使用已求值的值。
        let target = Self::db_output_target(&entry.operands[0])?;
        let input = self.evaluate_param(&entry.operands[0])?;
        let output = trim_array_function(function, &[input])?;
        let output = self.crys_declared_output(&target, output);

        self.write_db_output(&target, output)?;
        Ok(EvalValue::Bool(true))
    }

    /// DeleteArray(0x44)：DeleteArray(数组变量, 位置, 个数)。CrySirror 语义：
    /// 所有实参必须可读；目标按 Value::as_array；位置负数按 0、超出夹到长度；
    /// 个数缺省 1、负数按 0、超出夹到剩余长度；写回按声明类型转换；返回 Bool(true)。
    fn delete_array(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        let function = 0x44;
        let Some(first_param) = entry.operands.first() else {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "an array variable",
                actual: 0,
            });
        };
        let target = Self::db_output_target(first_param)?;
        let mut values = Vec::with_capacity(entry.operands.len());
        for param in &entry.operands {
            values.push(self.evaluate_param(param)?);
        }
        let mut items = crys_value_as_array(&values[0]);
        let at = usize::try_from(values.get(1).map_or(0, crys_value_as_int))
            .unwrap_or(0)
            .min(items.len());
        let count = usize::try_from(values.get(2).map_or(1, crys_value_as_int))
            .unwrap_or(0)
            .min(items.len() - at);
        items.drain(at..at + count);

        let declared_name = self
            .lvalue_refs
            .get(&target)
            .map(|reference| reference.root.clone())
            .unwrap_or_else(|| target.clone());
        let output = match self.context.declared_types.get(&declared_name).copied() {
            Some(type_id) => crys_coerce_for_declared_array_type(EvalValue::Array(items), type_id),
            None => EvalValue::Array(items),
        };
        self.write_db_output(&target, output)?;
        Ok(EvalValue::Bool(true))
    }

    /// GetDisplayMode(0x41)：GetDisplayMode(下标, 宽变量, 高变量, 位深变量, 刷新率变量)。
    /// 证据：0038/0068 在 `While i < @DisplayModeCount` 里调用，随后用 wd/ht/bp 拼 "宽x高x位深 "，`ref > 0` 时再追加 "Hz"。
    /// 显示模式表由宿主经 memory_db::set_display_modes 注入，@DisplayModeCount 由宿主同时定义（见
    /// VmProjectRuntime::set_display_modes）；下标超出表（含表为空）时报错，不造默认值。
    fn get_display_mode(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        let function = 0x41;

        // CrySirror: n(0) = args.get(0).map_or(0, Value::as_int).
        let index = match entry.operands.first() {
            Some(param) => crys_value_as_int(&self.evaluate_param(param)?),
            None => 0,
        };

        // Invalid index returns false before resolving any output references.
        let Some((width, height, bpp, refresh)) = crate::memory_db::get_display_mode(index) else {
            return Ok(EvalValue::Bool(false));
        };

        // CrySirror resolves and writes output references sequentially.
        // A later invalid/missing reference does not roll back earlier writes.
        // Extra arguments are ignored.
        let values = [width, height, bpp, refresh];
        for (offset, value) in values.into_iter().enumerate() {
            let arg_index = offset + 1;
            let param =
                entry
                    .operands
                    .get(arg_index)
                    .ok_or(EvalError::InvalidFunctionArguments {
                        function,
                        expected: "index and four output variables",
                        actual: entry.operands.len(),
                    })?;
            let target = Self::db_output_target(param)?;
            self.write_db_output(&target, EvalValue::Int(i64::from(value as i32)))?;
        }

        Ok(EvalValue::Bool(true))
    }

    fn fill_mem(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        // CrySirror：FillMem(数组变量, 值)。值缺省为 Int(0)；目标是非空数组时每个顶层元素都换成该值，
        // 否则（标量、空数组、未定义）直接写入该值；按声明类型写回；返回 Bool(true)。
        let function = FUNC_FILL_MEM;
        let Some(first_param) = entry.operands.first() else {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "an array variable and a fill value",
                actual: 0,
            });
        };
        let target = Self::db_output_target(first_param)?;
        let args = self.evaluate_operands_lenient(entry)?;
        let value = args.get(1).cloned().unwrap_or(EvalValue::Int(0));
        let filled = match args.first() {
            Some(EvalValue::Array(items)) if !items.is_empty() => {
                EvalValue::Array(vec![value; items.len()])
            }
            _ => value,
        };
        let output = self.crys_declared_output(&target, filled);
        self.write_db_output(&target, output)?;
        Ok(EvalValue::Bool(true))
    }

    fn string_to_array(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        // CrySirror：StringToArray(文本, 数组变量[, 分隔符])。文本按 as_str（数组以 CRLF 连接），
        // 分隔符为空或缺省时用 "\r\n"，空文本得到空数组，不去末尾空元素（脚本靠 TrimArray 清理），
        // 按声明类型写回，返回元素个数。
        let function = FUNC_STRING_TO_ARRAY;
        if entry.operands.len() < 2 {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "source string and an output array variable[, delimiter]",
                actual: entry.operands.len(),
            });
        }
        let target = Self::db_output_target(&entry.operands[1])?;
        let args = self.evaluate_operands_lenient(entry)?;
        let text = crys_value_as_str(&args[0]);
        let sep = args
            .get(2)
            .map(crys_value_as_str)
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| b"\r\n".to_vec());
        let parts: Vec<EvalValue> = if text.is_empty() {
            Vec::new()
        } else {
            split_cp932(&text, &sep)
                .into_iter()
                .map(EvalValue::String)
                .collect()
        };
        let count = parts.len() as i64;
        let output = self.crys_declared_output(&target, EvalValue::Array(parts));
        self.write_db_output(&target, output)?;
        Ok(EvalValue::Int(count))
    }

    /// LoadTextFile(0x48)：官方签名 LoadTextFile(fileName, &text [, bArray])。
    /// operands[0]=路径，operands[1]=目标变量引用。反汇编可能反转，故自适应。
    /// ToScreenY(0x24)：沿 PR_PARENT 链累加 PR_TOP，返回屏幕 Y 坐标。
    /// 真实调用（0116/0092）：ToScreenY(Var "メッセージボックス土台" | "メッセージボックス", Int 0)。
    /// 直接读 object_properties 原始值，绕过 get_object_property 的 HOST_STUB 伪造。
    fn to_screen_y(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        self.to_screen_axis(entry, PR_TOP, false)
    }

    /// ToScreenX(组件, offset_x)：沿 PR_PARENT 链累加 PR_LEFT（属性 3）。
    fn to_screen_x(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        self.to_screen_axis(entry, PR_LEFT, false)
    }

    /// ToClientY(组件, screen_y)：ToScreenY 的逆变换。
    fn to_client_y(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        self.to_screen_axis(entry, PR_TOP, true)
    }

    /// ToClientX(组件, screen_x)：ToScreenX 的逆变换。
    fn to_client_x(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        self.to_screen_axis(entry, PR_LEFT, true)
    }

    /// GetCheck / SetCheck：菜单项的 Checked 位，独立于 GetSelected 的 Selected 位。
    /// CrySirror 的 item_name 接受菜单项名称、整数下标，或可解析为整数的字符串。
    fn check_menu_item(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        let function = entry.func.ok_or(EvalError::MissingFunctionId)?;
        let args = self.evaluate_operands(&entry.operands)?;
        let expected = if function == 0x18 { 2 } else { 3 };
        require_function_count(
            function,
            &args,
            expected,
            if expected == 2 { "two" } else { "three" },
        )?;
        let menu = expect_string(&args[0])?;

        // CrySirror silently returns false/true for a missing object on Get/Set respectively.
        if !self.context.object_exists(menu) {
            return Ok(EvalValue::Bool(function == 0x19));
        }

        let item_value = &args[1];
        let item_name = match item_value {
            EvalValue::Int(index) => self.context.menu_item_name(menu, *index).ok(),
            other => {
                let text = crys_value_as_str(other);
                if self.context.menu_item_index(menu, &text).is_ok() {
                    Some(text)
                } else {
                    crys_parse_int(&text)
                        .and_then(|index| self.context.menu_item_name(menu, i64::from(index)).ok())
                }
            }
        };

        // The native setter uses unwrap_or_default() when a menu item cannot be resolved.
        // The getter consequently reads false for an unresolved item, as in CrySirror.
        if function == 0x18 && item_name.is_none() {
            return Ok(EvalValue::Bool(false));
        }
        let mut resolved = args;
        resolved[1] = EvalValue::String(item_name.unwrap_or_default());
        host_ui_function(function, &resolved)
    }

    /// GetVarType(0x82)：返回变量的 VarNew 声明类型码（Int=1、Float=2、Flag=3、Str=4）；
    /// 未找到变量或没有声明元数据时返回 0。CrySirror 对 Var 参数优先使用引用名，
    /// 但当被引用值是非空字符串时，按该字符串内容查找变量名。
    fn get_var_type(&self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        let Some(first) = entry.operands.first() else {
            return Err(EvalError::InvalidFunctionArguments {
                function: 0x82,
                expected: "at least one variable name",
                actual: 0,
            });
        };

        // CrySirror reads every argument even though only argument 1 is used.
        let values = self.evaluate_operands(&entry.operands)?;
        let value = &values[0];

        let name = match (&first.type_id, &first.value) {
            (&PARAM_VAR, ParamValue::StringBytes(raw_name)) => {
                if let EvalValue::String(contents) = value {
                    if !contents.is_empty() {
                        contents.clone()
                    } else if let Some(reference) = self.lvalue_refs.get(raw_name) {
                        reference.root.clone()
                    } else if self.context.contains(raw_name) {
                        raw_name.clone()
                    } else {
                        crys_value_as_str(value)
                    }
                } else if let Some(reference) = self.lvalue_refs.get(raw_name) {
                    reference.root.clone()
                } else if self.context.contains(raw_name) {
                    raw_name.clone()
                } else {
                    crys_value_as_str(value)
                }
            }
            _ => crys_value_as_str(value),
        };

        let type_id = if self.context.contains(&name) {
            self.context.declared_type(&name).unwrap_or(0)
        } else {
            0
        };
        Ok(EvalValue::Int(i64::from(type_id)))
    }

    /// GetSelected(0x92)：读取菜单项状态，签名为 GetSelected(menu, item)。
    /// 无记录时未选中；返回 Int 0/1，供 If/Calc 条件判断。
    fn get_selected(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        // CrySirror：menu 经 as_str，多余参数忽略；item 为名称或下标，这里取其文本。
        if entry.operands.len() < 2 {
            return Err(EvalError::InvalidFunctionArguments {
                function: 0x92,
                expected: "menu name, item name",
                actual: entry.operands.len(),
            });
        }

        let menu = crys_value_as_str(&self.evaluate_param(&entry.operands[0])?);
        let item = crys_value_as_str(&self.evaluate_param(&entry.operands[1])?);

        Ok(EvalValue::Int(
            if crate::host_ui::is_selected(&menu, &item).unwrap_or(false) {
                1
            } else {
                0
            },
        ))
    }

    /// ListCompo(0x20)：登记列表控件。无头模式仅记录，返回 0。
    /// 控件名参数缺失或类型不对时报错，不再吞掉（原实现是 `if let Ok` 后恒返回 0）。
    fn list_compo(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        if let Some(first) = entry.operands.first() {
            if let (&PARAM_VAR, ParamValue::StringBytes(var)) = (&first.type_id, &first.value) {
                let var = var.clone();
                let mut kind: i64 = 0;
                let mut parent: Option<Vec<u8>> = None;
                // CrySirror：n(1) / s(2) 一律经 as_int / as_str 转换；父控件名 "ALL" 表示不过滤。
                if let Some(op) = entry.operands.get(1) {
                    kind = crys_value_as_int(&self.evaluate_param(op)?);
                }
                if let Some(op) = entry.operands.get(2) {
                    let text = crys_value_as_str(&self.evaluate_param(op)?);
                    parent = if text == b"ALL" { None } else { Some(text) };
                }
                let all: Vec<Vec<u8>> = self.context.objects().iter().cloned().collect();
                let mut names: Vec<Vec<u8>> = Vec::new();
                for obj in all {
                    if obj.is_empty() || obj == [1u8] {
                        continue;
                    }
                    let keep = match &parent {
                        Some(p) => match self.context.get_prop_value(&obj, PR_PARENT as i64) {
                            Ok(EvalValue::String(s)) => s.as_slice() == p.as_slice(),
                            _ => false,
                        },
                        None => !self.context.object_in_cabinet(&obj).unwrap_or(false),
                    };
                    if !keep {
                        continue;
                    }
                    if kind != 0 {
                        match self.context.get_object_property(&obj, 140) {
                            Some(EvalValue::Int(t)) if *t == kind => {}
                            _ => continue,
                        }
                    }
                    names.push(obj);
                }
                // CrySirror 按对象创建序号（serial）排序，而不是按名字。
                names.sort_by(|a, b| {
                    let sa = self.context.object_meta.get(a).map_or(0, |m| m.serial);
                    let sb = self.context.object_meta.get(b).map_or(0, |m| m.serial);
                    sa.cmp(&sb).then_with(|| a.cmp(b))
                });
                let count = names.len() as i64;
                self.context.set(
                    var,
                    EvalValue::Array(names.into_iter().map(EvalValue::String).collect()),
                );
                return Ok(EvalValue::Int(count));
            }
        }
        let name = self.single_name_arg(entry, 0x20, "控件名")?;
        self.context.set_ui_control(name, 0);
        Ok(EvalValue::Int(0))
    }

    /// 普通同步求值路径中的 SaveScreen(0x89) 参数校验。
    /// Runtime 的可暂停求值路径会先截获该函数并生成宿主截图请求；
    /// 此处仅保留同步求值时的参数验证，不负责发起截图请求。
    fn save_screen(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        match entry.operands.len() {
            1 => match self.evaluate_param(&entry.operands[0])? {
                EvalValue::String(_) => Ok(EvalValue::Int(0)),
                other => Err(EvalError::TypeMismatch {
                    expected: "String path",
                    actual: value_type(&other),
                }),
            },
            3 => {
                let path = self.evaluate_param(&entry.operands[0])?;
                let _cx = self.evaluate_param(&entry.operands[1])?;
                let _cy = self.evaluate_param(&entry.operands[2])?;
                match path {
                    EvalValue::String(_) => Ok(EvalValue::Int(0)),
                    other => Err(EvalError::TypeMismatch {
                        expected: "String path",
                        actual: value_type(&other),
                    }),
                }
            }
            actual => Err(EvalError::InvalidFunctionArguments {
                function: 0x89,
                expected: "one or three arguments (path[, cx, cy])",
                actual,
            }),
        }
    }

    /// 解析单个控件名参数。
    fn single_name_arg(
        &mut self,
        entry: &OpeData,
        function: u8,
        expected: &'static str,
    ) -> Result<Vec<u8>, EvalError> {
        let op = match entry.operands.first() {
            Some(op) => op,
            None => {
                return Err(EvalError::InvalidFunctionArguments {
                    function,
                    expected,
                    actual: 0,
                })
            }
        };
        match self.evaluate_param(op)? {
            EvalValue::String(b) => Ok(b),
            other => Err(EvalError::TypeMismatch {
                expected: "String",
                actual: value_type(&other),
            }),
        }
    }

    /// Delete/JDelete/Insert/JInsert：保留原始 PARAM_VAR 引用并写回目标。
    fn string_ref_function(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        let function = entry.func.ok_or(EvalError::MissingFunctionId)?;
        if !(0x09..=0x0C).contains(&function) {
            return Err(EvalError::HostFunctionRequired(function));
        }

        // CrySirror 只读前三个参数，多余参数忽略。
        if entry.operands.len() < 3 {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "three arguments",
                actual: entry.operands.len(),
            });
        }

        let target_index = if function == 0x09 || function == 0x0A {
            0
        } else {
            1
        };

        let target = &entry.operands[target_index];
        // CrySirror 语义：目标是变量时写回；不是变量（字面量等）时只返回结果。
        let name: Option<Vec<u8>> = match (&target.type_id, &target.value) {
            (&PARAM_VAR, ParamValue::StringBytes(name)) => Some(name.clone()),
            _ => None,
        };

        let current_value = self.evaluate_param(target)?;
        let current = crys_value_as_str(&current_value);

        let (out, index) = match function {
            // Delete(string_var, index, count): Shift-JIS byte offsets.
            0x09 => {
                let index = self.evaluate_param(&entry.operands[1])?.as_int()?;
                let count = self.evaluate_param(&entry.operands[2])?.as_int()?;
                let mut out = current.clone();

                if index >= 1 && count > 0 {
                    let start = usize::try_from(index - 1).unwrap_or(usize::MAX);
                    if start < out.len() {
                        let count = usize::try_from(count).unwrap_or(usize::MAX);
                        let end = start.saturating_add(count).min(out.len());
                        out.drain(start..end);
                    }
                }
                (out, index)
            }

            // JDelete(string_var, index, count): Unicode character offsets.
            0x0A => {
                let index = self.evaluate_param(&entry.operands[1])?.as_int()?;
                let count = self.evaluate_param(&entry.operands[2])?.as_int()?;
                let decoded = encoding_rs::SHIFT_JIS
                    .decode_without_bom_handling(&current)
                    .0;
                let mut chars: Vec<char> = decoded.chars().collect();

                if index >= 1 && count > 0 {
                    let start = usize::try_from(index - 1).unwrap_or(usize::MAX);
                    if start < chars.len() {
                        let count = usize::try_from(count).unwrap_or(usize::MAX);
                        let end = start.saturating_add(count).min(chars.len());
                        chars.drain(start..end);
                    }
                }

                let text: String = chars.into_iter().collect();
                let encoded = encoding_rs::SHIFT_JIS.encode(&text).0.into_owned();
                (encoded, index)
            }

            // Insert(insert_text, string_var, index): Shift-JIS byte offsets.
            0x0B => {
                let insert_value = self.evaluate_param(&entry.operands[0])?;
                let insert_bytes = &crys_value_as_str(&insert_value);
                let index = self.evaluate_param(&entry.operands[2])?.as_int()?;

                let mut out = current.clone();
                let position = if index < 1 {
                    0
                } else {
                    usize::try_from(index - 1)
                        .unwrap_or(usize::MAX)
                        .min(out.len())
                };
                out.splice(position..position, insert_bytes.iter().copied());
                (out, index)
            }

            // JInsert(insert_text, string_var, index): Unicode character offsets.
            0x0C => {
                let insert_value = self.evaluate_param(&entry.operands[0])?;
                let insert_bytes = &crys_value_as_str(&insert_value);
                let index = self.evaluate_param(&entry.operands[2])?.as_int()?;

                let source = encoding_rs::SHIFT_JIS
                    .decode_without_bom_handling(&current)
                    .0;
                let inserted = encoding_rs::SHIFT_JIS
                    .decode_without_bom_handling(insert_bytes)
                    .0;

                let mut chars: Vec<char> = source.chars().collect();
                let insert_chars: Vec<char> = inserted.chars().collect();
                let position = if index < 1 {
                    0
                } else {
                    usize::try_from(index - 1)
                        .unwrap_or(usize::MAX)
                        .min(chars.len())
                };
                chars.splice(position..position, insert_chars);

                let text: String = chars.into_iter().collect();
                let encoded = encoding_rs::SHIFT_JIS.encode(&text).0.into_owned();
                (encoded, index)
            }

            _ => unreachable!(),
        };

        let value = EvalValue::String(out);

        // 数组元素代理必须先于临时变量处理，否则会覆盖代理而非数组元素。
        if let Some(name) = name {
            if self.lvalue_refs.contains_key(&name) {
                self.write_lvalue(&name, value.clone())?;
            } else if name.starts_with(b"____") {
                self.temporaries.insert(name, value.clone());
            } else {
                let stored = self.context.coerce_for_declared(&name, value.clone());
                self.context.set(name, stored);
            }
        }

        let _ = index;
        Ok(value)
    }

    fn to_screen_axis(
        &mut self,
        entry: &OpeData,
        axis_prop: u8,
        to_client: bool,
    ) -> Result<EvalValue, EvalError> {
        if entry.operands.len() != 2 {
            let function = entry.func.ok_or(EvalError::MissingFunctionId)?;
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "two arguments: component, offset_y",
                actual: entry.operands.len(),
            });
        }

        // 按正常表达式求值两操作数：PARAM_STR 得直接组件名，PARAM_VAR 查变量/临时变量内容。
        // 真实 LSB 中两操作数顺序可能与反汇编顺序相反，一个必须为字符串（组件名），另一个必须为整数（offset_y）。
        let v0 = self.evaluate_param(&entry.operands[0])?;
        let v1 = self.evaluate_param(&entry.operands[1])?;
        let (component, offset_y) = match (v0, v1) {
            (EvalValue::String(c), other) => {
                let off = crys_value_as_int(&other);
                (c, off)
            }
            (other, EvalValue::String(c)) => {
                let off = crys_value_as_int(&other);
                (c, off)
            }
            (other, _) => {
                return Err(EvalError::TypeMismatch {
                    expected: "String",
                    actual: value_type(&other),
                });
            }
        };

        if component.is_empty() || !self.context.object_exists(&component) {
            return Err(EvalError::UnknownObjectProperty {
                object: component,
                property: axis_prop,
            });
        }

        let root_component = component.clone();
        let mut total: i64 = 0;
        let mut current = component;
        let mut visited: HashSet<Vec<u8>> = HashSet::new();
        let mut reached_root = false;

        for _ in 0..MAX_PARENT_DEPTH {
            if !visited.insert(current.clone()) {
                return Err(EvalError::UnknownObjectProperty {
                    object: current,
                    property: PR_PARENT,
                });
            }
            let (top, parent) = {
                let props = self.context.object_properties.get(&current);
                let top = match props.and_then(|p| p.get(&axis_prop)) {
                    Some(EvalValue::Int(v)) => *v,
                    Some(EvalValue::Float(f)) => *f as i64,
                    None => 0,
                    Some(_) => return Err(EvalError::InvalidParameterType(axis_prop)),
                };
                let parent_name = self.context.object_parent_name(&current)?;
                let parent = if parent_name.is_empty() || parent_name == [1u8] {
                    None
                } else {
                    Some(parent_name)
                };
                (top, parent)
            };
            total = total.checked_add(top).ok_or(EvalError::IntegerOverflow)?;
            match parent {
                None => {
                    reached_root = true;
                    break;
                }
                Some(p) => {
                    if !self.context.object_exists(&p) {
                        return Err(EvalError::UnknownObjectProperty {
                            object: p,
                            property: axis_prop,
                        });
                    }
                    current = p;
                }
            }
        }

        if !reached_root {
            return Err(EvalError::ParentChainDepthExceeded {
                object: root_component,
                max_depth: MAX_PARENT_DEPTH,
            });
        }

        let result = if to_client {
            offset_y.checked_sub(total)
        } else {
            total.checked_add(offset_y)
        }
        .ok_or(EvalError::IntegerOverflow)?;
        Ok(EvalValue::Int(result))
    }

    /// DBGetTable(index, name_out, status_out)。
    /// 后两个参数是输出变量，不能先经 evaluate_operands 转成普通值。

    /// VarExists(0x32)，对齐 CrySirror：参数不要求可读（未声明变量按空串）；
    /// 若第 1 参是变量且其值不是非空字符串，则检查“该变量自身的名字”，
    /// 否则检查 s(0) 给出的变量名。
    fn var_exists(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        let function = FUNC_VAR_EXISTS;
        if entry.operands.is_empty() {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "at least one",
                actual: 0,
            });
        }
        let values = self.evaluate_operands_lenient(entry)?;
        let nonempty_string = matches!(&values[0], EvalValue::String(s) if !s.is_empty());
        let name = match (&entry.operands[0].type_id, &entry.operands[0].value) {
            (&PARAM_VAR, ParamValue::StringBytes(own)) if !nonempty_string => own.clone(),
            _ => crys_value_as_str(&values[0]),
        };
        Ok(EvalValue::Bool(self.context.contains(&name)))
    }

    /// DecodeDate / DecodeTime 的后三个参数是 by-ref 输出变量。
    /// 必须在 evaluate_operands() 之前处理，以保留原始变量引用。
    fn decode_date_time(
        &mut self,
        entry: &OpeData,
        decode_date: bool,
    ) -> Result<EvalValue, EvalError> {
        let function = entry.func.ok_or(EvalError::MissingFunctionId)?;

        // CrySirror 只读 refs[1..=3]，多余参数忽略。
        if entry.operands.len() < 4 {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "at least four",
                actual: entry.operands.len(),
            });
        }

        let serial = self.evaluate_param(&entry.operands[0])?;
        let serial = crysirror_value_as_f64(&serial)?;
        let (date, hms, _) = crysirror_decode_date(serial)?;

        let targets = [
            Self::db_output_target(&entry.operands[1])?,
            Self::db_output_target(&entry.operands[2])?,
            Self::db_output_target(&entry.operands[3])?,
        ];

        let values = if decode_date {
            [date.year(), date.month() as i32, date.day() as i32]
        } else {
            hms
        };

        for (target, value) in targets.iter().zip(values) {
            self.write_db_output(target, EvalValue::Int(i64::from(value)))?;
        }

        Ok(EvalValue::Int(0))
    }

    /// ListSaveCaption(0x86)：输出存档标题数组与槽位号数组，返回槽位数量。
    /// CrySirror 先解析两个输出引用，再枚举宿主存档槽；宿主按槽位号升序返回。
    /// 本地 GameSave 成功时会将每个槽（包括空标题）登记到 memory_db 的 caption registry。
    /// 所有实参均先求值；未定义的 VAR 输出/额外参数依 CrySirror reads_all_args=false 规则按空串处理。
    fn list_save_caption(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        let function = 0x86;
        if entry.operands.len() < 2 {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "two output variables",
                actual: entry.operands.len(),
            });
        }

        // CrySirror 的 expr evaluator 会在调用前读取全部参数；ListSaveCaption 的
        // outputs 本身允许是尚未声明的变量，因此使用 lenient evaluator。
        let _args = self.evaluate_operands_lenient(entry)?;
        let captions_target = Self::db_output_target(&entry.operands[0])?;
        let numbers_target = Self::db_output_target(&entry.operands[1])?;

        let slots = crate::memory_db::list_save_captions();
        let count = slots.len() as i64;
        let captions = EvalValue::Array(
            slots
                .iter()
                .map(|(_, caption)| EvalValue::String(caption.clone()))
                .collect(),
        );
        let numbers = EvalValue::Array(
            slots
                .iter()
                .map(|(slot, _)| EvalValue::Int(*slot))
                .collect(),
        );

        // write_var in CrySirror applies the variable's declared element type.
        let captions = self.crys_declared_output(&captions_target, captions);
        let numbers = self.crys_declared_output(&numbers_target, numbers);
        self.write_db_output(&captions_target, captions)?;
        self.write_db_output(&numbers_target, numbers)?;

        Ok(EvalValue::Int(count))
    }

    fn db_get_table(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        let function = 0xA0;

        // CrySirror：只要求下标参数；找不到表时返回 false，不碰输出变量；
        // 找到表后才解析并写入第 2、3 个输出变量（多余参数忽略）。
        if entry.operands.is_empty() {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "at least one",
                actual: 0,
            });
        }

        let index_value = self.evaluate_param(&entry.operands[0])?;
        let index = crys_value_as_int(&index_value);

        let Some((table_name, status)) = usize::try_from(index)
            .ok()
            .and_then(|_| crate::memory_db::table_at(index))
        else {
            return Ok(EvalValue::Bool(false));
        };

        let param = |i: usize| {
            entry
                .operands
                .get(i)
                .ok_or(EvalError::InvalidFunctionArguments {
                    function,
                    expected: "index, name output, status output",
                    actual: entry.operands.len(),
                })
        };
        let name_target = Self::db_output_target(param(1)?)?;
        self.write_db_output(&name_target, EvalValue::String(table_name))?;
        let status_target = Self::db_output_target(param(2)?)?;
        self.write_db_output(&status_target, EvalValue::Bool(status))?;

        Ok(EvalValue::Bool(true))
    }

    fn db_output_target(param: &Param) -> Result<Vec<u8>, EvalError> {
        if param.type_id != PARAM_VAR {
            return Err(EvalError::InvalidParameterType(param.type_id));
        }

        match &param.value {
            ParamValue::StringBytes(name) => Ok(name.clone()),
            _ => Err(EvalError::InvalidParameterType(param.type_id)),
        }
    }

    /// 写回普通变量、临时变量或已登记的数组元素 lvalue。
    fn write_db_output(&mut self, name: &[u8], value: EvalValue) -> Result<(), EvalError> {
        if self.lvalue_refs.contains_key(name) {
            return self.write_lvalue(name, value);
        }

        if name.starts_with(b"____") {
            self.temporaries.insert(name.to_vec(), value);
        } else {
            self.context.set(name.to_vec(), value);
        }

        Ok(())
    }

    fn load_text_file(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        if entry.operands.len() != 2 {
            let function = entry.func.ok_or(EvalError::MissingFunctionId)?;
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "two arguments (bArray 尚未实现)",
                actual: entry.operands.len(),
            });
        }

        // 真实 LSB 证据（0034_START.lsb）：operands[0]=目标变量, operands[1]=路径
        let target_param = &entry.operands[0];
        let path_param = &entry.operands[1];

        let path = match self.evaluate_param(path_param)? {
            EvalValue::String(b) => b,
            EvalValue::Null => Vec::new(),
            other => {
                return Err(EvalError::TypeMismatch {
                    expected: "String",
                    actual: value_type(&other),
                })
            }
        };

        let target_name = match (&target_param.type_id, &target_param.value) {
            (&PARAM_VAR, ParamValue::StringBytes(name)) => name.clone(),
            _ => return Err(EvalError::InvalidParameterType(target_param.type_id)),
        };

        match crate::memory_db::get_file(&path) {
            Some(raw) => {
                // CrySirror：text.lines() -> 字符串数组写入目标变量，返回行数（字节按 CP932 原样保留）。
                // 保留的偏离：文件不存在时返回 false 并登记缺失（宿主按需加载协议），CrySirror 在此报错。
                let lines = crys_text_lines(&raw);
                let count = lines.len() as i64;
                let output = self.crys_declared_output(&target_name, EvalValue::Array(lines));
                self.write_db_output(&target_name, output)?;
                Ok(EvalValue::Int(count))
            }
            None => Ok(EvalValue::Bool(false)),
        }
    }

    fn push_variables(&mut self, args: &[EvalValue]) -> Result<EvalValue, EvalError> {
        if self.context.variable_stack.len() >= 1024 {
            return Err(EvalError::InvalidFunctionArguments {
                function: 0x9B,
                expected: "fewer than 1024 nested PushVar groups",
                actual: self.context.variable_stack.len(),
            });
        }
        let mut group = Vec::with_capacity(args.len());
        for arg in args {
            let target_text = crys_value_as_str(arg);
            let (name, indices) = parse_variable_target(&target_text, self.context)?;
            let root = self
                .context
                .get(&name)
                .ok_or_else(|| EvalError::UnknownVariable(name.clone()))?;
            let value = read_variable_element(root, &indices);
            group.push(VariableBackup {
                name,
                indices,
                value,
            });
        }
        self.context.variable_stack.push(group);
        Ok(EvalValue::Bool(true))
    }

    fn pop_variables(&mut self) -> Result<EvalValue, EvalError> {
        let Some(group) = self.context.variable_stack.last().cloned() else {
            return Ok(EvalValue::Bool(false));
        };
        // CrySirror restores targets in PushVar order. On an invalid later
        // target, earlier writes remain applied and the group stays on stack.
        for backup in &group {
            let fill = match self.context.declared_types.get(&backup.name).copied() {
                Some(1) => EvalValue::Int(0),
                Some(2) => EvalValue::Float(0.0),
                Some(3) => EvalValue::Bool(false),
                Some(4) => EvalValue::String(Vec::new()),
                _ => EvalValue::String(Vec::new()),
            };
            let value = self.crys_declared_output(&backup.name, backup.value.clone());
            let Some(root) = self.context.variables.get_mut(&backup.name) else {
                return Err(EvalError::UnknownVariable(backup.name.clone()));
            };
            write_variable_element(root, &backup.indices, value, &fill)?;
        }
        self.context.variable_stack.pop();
        Ok(EvalValue::Bool(true))
    }

    fn create_object(&mut self, args: &[EvalValue]) -> Result<EvalValue, EvalError> {
        if args.len() < 2 {
            return Err(EvalError::InvalidFunctionArguments {
                function: 0xA1,
                expected: "at least two",
                actual: args.len(),
            });
        }
        let class_id = crys_value_as_int(&args[0]);
        let (kind, visual) = match class_id {
            2 => (0x08, true),   // BoxNew
            3 => (0x1E, true),   // Button
            4 => (0x17, true),   // Cinema
            5 => (0x2B, true),   // EditNew
            6 => (0x25, true),   // FireNew
            8 => (0x09, true),   // ImgNew
            9 => (0x18, true),   // Caption
            11 => (0x2C, true),  // MemoNew
            12 => (0x19, true),  // Menu
            13 => (0x0A, true),  // MesNew
            14 => (0x24, true),  // ParticleNew
            15 => (0x0B, false), // Timer
            16 => (0x0C, true),  // Movie
            17 => (0x2A, false), // Sound
            18 => (0x30, true),  // MapImgNew
            19 => (0x31, true),  // WaveNew
            20 => (0x32, true),  // TileNew
            21 => (0x33, true),  // SliderNew
            22 => (0x34, true),  // ScrollbarNew
            23 => (0x35, true),  // GaugeNew
            24 => (0x36, true),  // CgCaption
            25 => (0x38, true),  // PrevMenuNew
            // PropMotion and SaveCabinet are registered in CrySirror's class
            // table but create_values intentionally rejects them as ordinary objects.
            26 | 27 => return Err(EvalError::HostFunctionRequired(0xA1)),
            _ => return Ok(EvalValue::Bool(false)),
        };
        if self.context.objects.len() >= 16_384 {
            return Err(EvalError::InvalidFunctionArguments {
                function: 0xA1,
                expected: "fewer than 16384 objects",
                actual: self.context.objects.len(),
            });
        }
        let name = crys_value_as_str(&args[1]);
        if !name.is_empty() && self.context.object_exists(&name) {
            if visual {
                let mut stem = name.clone();
                if let Some(pos) = stem.iter().rposition(|b| *b == b'_') {
                    let suffix = &stem[pos + 1..];
                    if !suffix.is_empty()
                        && std::str::from_utf8(suffix)
                            .ok()
                            .and_then(|s| s.parse::<i32>().ok())
                            .is_some_and(|n| n >= 2)
                    {
                        stem.truncate(pos);
                    }
                }
                let mut n = 2u32;
                loop {
                    let mut candidate = stem.clone();
                    candidate.push(b'_');
                    candidate.extend_from_slice(n.to_string().as_bytes());
                    if !self.context.object_exists(&candidate) {
                        self.context.rename_object_key(&name, candidate);
                        break;
                    }
                    n = n.saturating_add(1);
                    if n == u32::MAX {
                        return Err(EvalError::IntegerOverflow);
                    }
                }
            } else {
                self.context.delete_object_recursive(&name);
            }
        }
        let internal_name = if name.is_empty() {
            let mut candidate;
            loop {
                candidate = format!(
                    "\u{1}#{}",
                    self.context.next_object_serial.saturating_add(1)
                )
                .into_bytes();
                if !self.context.object_exists(&candidate) {
                    break;
                }
                self.context.next_object_serial = self.context.next_object_serial.saturating_add(1);
            }
            candidate
        } else {
            name.clone()
        };
        self.context
            .register_object_with_kind(internal_name.clone(), kind);
        self.context
            .set_object_property(&internal_name, 0, EvalValue::String(name));
        self.context
            .set_object_property(&internal_name, 11, EvalValue::Int(255));
        if let Some(parent) = args.get(2) {
            self.context.set_object_property(
                &internal_name,
                PR_PARENT,
                EvalValue::String(crys_value_as_str(parent)),
            );
        }
        Ok(EvalValue::Bool(true))
    }

    fn ime_function(&mut self, function: u8, args: &[EvalValue]) -> Result<EvalValue, EvalError> {
        if args.is_empty() {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "at least one",
                actual: 0,
            });
        }
        let name = crys_value_as_str(&args[0]);
        if !self.context.object_exists(&name) {
            return Ok(EvalValue::Bool(false));
        }
        let is_edit = self
            .context
            .object_meta
            .get(&name)
            .is_some_and(|meta| meta.kind == 0x2B);
        if !is_edit {
            let requested = if function == 0xA7 {
                args.get(1).is_some_and(EvalValue::truthy)
            } else {
                false
            };
            return Ok(EvalValue::Bool(function == 0xA7 && !requested));
        }
        // The browser/Android IME is a host-owned state. Do not fabricate a
        // successful result until a platform InputMethod request is wired.
        Err(EvalError::HostFunctionRequired(function))
    }

    fn call_function(
        &mut self,
        function: Option<u8>,
        args: &[EvalValue],
    ) -> Result<EvalValue, EvalError> {
        let function = function.ok_or(EvalError::MissingFunctionId)?;

        match function {
            0x9B => self.push_variables(args),
            0x9C => self.pop_variables(),
            0xA1 => self.create_object(args),
            0xA2 => {
                let Some(argument) = args.first() else {
                    return Err(EvalError::InvalidFunctionArguments {
                        function,
                        expected: "at least one",
                        actual: 0,
                    });
                };
                let name = crys_value_as_str(argument);
                Ok(EvalValue::Bool(self.context.delete_object_recursive(&name)))
            }
            0xA6 | 0xA7 => self.ime_function(function, args),
            // These require the resource/LCM presenter or a real modal host.
            0x97 | 0xA8 | 0xA9 | 0xAA => Err(EvalError::HostFunctionRequired(function)),
            0x9D => {
                require_function_count(function, args, 1, "one")?;
                if !self.context.delete_stack_enabled {
                    return Err(EvalError::HostFunctionRequired(function));
                }
                let requested = args[0].as_int()?;
                let depth = self
                    .context
                    .get(b"@StackCount")
                    .and_then(|v| v.as_int().ok())
                    .unwrap_or(0);
                // CrySirror 的 frames[0] 是根帧；本项目的 call_stack 不存根帧，
                // 因此脚本层编号从 1 开始，转换成内部 0-based 下标时减一。
                let valid = requested >= 1 && requested < depth;
                if valid {
                    self.context
                        .delete_stack_requests
                        .push((requested - 1) as usize);
                }
                Ok(EvalValue::Bool(valid))
            }

            FUNC_SET_PROP => {
                require_function_count(function, args, 3, "three")?;

                let object = expect_string(&args[0])?;
                let property_id = args[1].as_int()?;
                let property = u8::try_from(property_id)
                    .map_err(|_| EvalError::InvalidObjectPropertyId(property_id))?;

                if !self.context.object_exists(object) {
                    if host_stub_active() {
                        log_missing_set_target(object, property);
                        return Ok(EvalValue::Null);
                    }
                    return Err(EvalError::UnknownObject(object.to_vec()));
                }

                self.context
                    .set_object_property(object, property, args[2].clone());

                // SetProp 命令无返回值；不臆造 Bool(true)。
                Ok(EvalValue::Null)
            }

            FUNC_GET_PROP => {
                require_function_count(function, args, 2, "two")?;

                let object = expect_string(&args[0])?;
                let property_id = args[1].as_int()?;
                self.context.get_prop_value(object, property_id)
            }

            // FixStr(0x40)：按 CrySirror 语义扫描 CP932 字节，删除末尾孤立前导字节，
            // 再执行 Shift-JIS 解码/编码往返。
            0x40 => {
                crys_require_arg(function, args, 0)?;
                let mut bytes = crys_value_as_str(&args[0]);
                let mut i = 0;
                while i < bytes.len() {
                    let lead = matches!(bytes[i], 0x81..=0x9F | 0xE0..=0xFC);
                    if lead && i + 1 >= bytes.len() {
                        bytes.truncate(i);
                        break;
                    }
                    i += if lead { 2 } else { 1 };
                }
                let decoded = encoding_rs::SHIFT_JIS.decode_without_bom_handling(&bytes).0;
                let encoded = encoding_rs::SHIFT_JIS.encode(&decoded).0.into_owned();
                Ok(EvalValue::String(encoded))
            }

            // AssignTemp(0x54)：把值写入 @Temp，供紧随其后的 EditNew 以 @Temp 引用（0072/0092 各一处）。
            // AssignTemp(0x54)，对齐 CrySirror：参数是目标的“名字文本”（可带 `[下标]`），
            // 目标变量存在且不是 @Temp 自己时，把 @Temp 绑定过去并返回 true，否则返回 false。
            // 语料：0072/0092 `AssignTemp(__ss[3])` 之后 `x = @Temp`，读到的是被绑定变量的值。
            0x54 => {
                crys_require_arg(function, args, 0)?;
                let text = String::from_utf8_lossy(&crys_value_as_str(&args[0])).into_owned();
                let (name, indices) = match text.find('[') {
                    None => (text.clone(), Vec::new()),
                    Some(open) => {
                        let mut indices = Vec::new();
                        let mut rest = &text[open..];
                        while let Some(stripped) = rest.strip_prefix('[') {
                            let Some(close) = stripped.find(']') else {
                                return Err(EvalError::InvalidFunctionArguments {
                                    function,
                                    expected: "index closed by ]",
                                    actual: 1,
                                });
                            };
                            let inner = stripped[..close].trim();
                            let value = if !inner.is_empty()
                                && inner.chars().all(|c| c.is_ascii_digit() || c == '-')
                            {
                                inner.parse::<i64>().unwrap_or(0)
                            } else {
                                self.context
                                    .get(inner.as_bytes())
                                    .map(|v| crys_value_as_int(v))
                                    .ok_or_else(|| {
                                        EvalError::UnknownVariable(inner.as_bytes().to_vec())
                                    })?
                            };
                            match usize::try_from(value) {
                                Ok(i) => indices.push(i),
                                Err(_) => return Ok(EvalValue::Bool(false)),
                            }
                            rest = &stripped[close + 1..];
                        }
                        (text[..open].trim().to_owned(), indices)
                    }
                };
                let ok =
                    !name.eq_ignore_ascii_case("@temp") && self.context.contains(name.as_bytes());
                if ok {
                    self.context.bind_temp(name.into_bytes(), indices);
                }
                Ok(EvalValue::Bool(ok))
            }

            // GetSaveCaption(0x1B)：读取存档槽的标题；该槽无存档则为空串
            // （0057 的脚本自己就有 `If S == ""` 分支处理“无存档”）。槽内容由宿主经 memory_db 注入。
            0x1B => {
                require_function_count(function, args, 1, "one")?;
                let slot = args[0].as_int()?;
                Ok(EvalValue::String(
                    crate::memory_db::get_save_caption(slot).unwrap_or_default(),
                ))
            }

            // CopyFile(0x9E)：CopyFile(来源, 目标)，在宿主虚拟文件库里拷贝。
            // 证据：0049/0071 `CopyFile("mem:__savescr.gal", "save:__savescr" ++ 槽号 ++ ".gal")`，紧跟 GameSave。
            // 来源必须已存在于虚拟文件库（"mem:__savescr.gal" 应由宿主在截图时写入），否则报错，不凭空造文件。
            0x9E => {
                require_function_count(function, args, 2, "two")?;
                let src = expect_string(&args[0])?;
                let dst = expect_string(&args[1])?;
                if !crate::memory_db::file_exists(src) {
                    return Err(EvalError::InvalidFunctionArguments {
                        function,
                        expected: "source file present in the host virtual file store",
                        actual: 0,
                    });
                }
                let data = crate::memory_db::get_file(src).unwrap_or_default();
                crate::memory_db::add_file(dst, &data);
                Ok(EvalValue::Bool(true))
            }

            // SetWallPaper(0x7D)：SetWallPaper(路径, 模式)，0092 里 `pos` 取 1 或 2。VM 只记录请求，由宿主执行。
            0x7D => {
                require_function_count(function, args, 2, "two")?;
                let path = expect_string(&args[0])?.to_vec();
                let mode = args[1].as_int()?;
                push_host_action(HostAction::SetWallPaper { path, mode });
                Ok(EvalValue::Null)
            }

            // OpenUrl(0x87)：0092 `Elseif @ParamStr[0] == "OPENURL"` -> OpenUrl(@ParamStr[1])。VM 只记录请求，由宿主执行。
            0x87 => {
                require_function_count(function, args, 1, "one")?;
                let url = expect_string(&args[0])?.to_vec();
                push_host_action(HostAction::OpenUrl { url });
                Ok(EvalValue::Null)
            }

            0x45 | 0x9A => {
                require_function_count(function, args, 1, "one")?;
                let object = expect_string(&args[0])?;
                // 推断：对象不存在时 InPrimary / InCabinet 都为 false。
                // 证据：0044 ■オプションメニュー pc11 在标题画面对可能不存在的 "テキスト顔" 调用 InPrimary，且在不短路的 And 中。
                if !self.context.object_exists(object) {
                    return Ok(EvalValue::Bool(false));
                }
                if function == 0x45 {
                    Ok(EvalValue::Bool(self.context.object_in_primary(object)))
                } else {
                    Ok(EvalValue::Bool(self.context.object_in_cabinet(object)?))
                }
            }

            FUNC_ARRAY_TO_STRING => array_to_string(function, args),
            FUNC_ADD_DELIMITER => add_delimiter(function, args),
            FUNC_COPY => copy_function(function, args, false),
            FUNC_IS_DELIMITER => {
                crys_require_arg(function, args, 0)?;
                crys_require_arg(function, args, 1)?;
                crys_require_arg(function, args, 2)?;

                // CrySirror: raw CP932 byte indexing, 1-based.
                let delimiters = expect_string(&args[0])?;
                let source = expect_string(&args[1])?;
                let index = crys_value_as_int(&args[2]);

                let result = index
                    .checked_sub(1)
                    .and_then(|position| usize::try_from(position).ok())
                    .and_then(|position| source.get(position))
                    .is_some_and(|byte| delimiters.contains(byte));

                Ok(EvalValue::Bool(result))
            }

            FUNC_JCOPY => copy_function(function, args, true),

            FUNC_LENGTH => {
                crys_require_arg(function, args, 0)?;
                Ok(EvalValue::Int(crys_value_as_str(&args[0]).len() as i64))
            }
            FUNC_JLENGTH => {
                crys_require_arg(function, args, 0)?;
                let text = crys_value_as_str(&args[0]);
                let decoded = encoding_rs::SHIFT_JIS.decode_without_bom_handling(&text).0;
                Ok(EvalValue::Int(decoded.chars().count() as i64))
            }
            FUNC_NOT => {
                let value = args.first().ok_or(EvalError::InvalidFunctionArguments {
                    function,
                    expected: "one",
                    actual: args.len(),
                })?;

                // CrySirror: Int uses i32 bitwise NOT; all other types use truthy().
                match value {
                    EvalValue::Int(v) => Ok(EvalValue::Int(i64::from(!(*v as i32)))),
                    other => Ok(EvalValue::Bool(!other.truthy())),
                }
            }

            FUNC_GET_ARRAY_SIZE => {
                // CrySirror GetArraySize：数组 → 最外层长度；空字符串 → 0；其他标量 → 1。
                // 多余参数（含旧的“维度”参数）被忽略；语料中 66 处调用全是单参数。
                let size = match args.first() {
                    Some(EvalValue::Array(items)) => items.len() as i64,
                    Some(EvalValue::String(bytes)) if bytes.is_empty() => 0,
                    Some(EvalValue::Null) | None => 0,
                    Some(_) => 1,
                };
                Ok(EvalValue::Int(size))
            }

            FUNC_MIN | FUNC_MAX => numeric_extreme(function, args, function == FUNC_MIN),

            FUNC_STR_TO_INT_DEF => {
                crys_require_arg(function, args, 0)?;
                crys_require_arg(function, args, 1)?;

                let text = crys_value_as_str(&args[0]);
                let parsed = crys_parse_int(&text);
                let fallback = crys_value_as_int(&args[1]);

                Ok(EvalValue::Int(i64::from(parsed.unwrap_or(fallback as i32))))
            }

            // CrySirror Pure math functions: always return Float.
            0x27..=0x2E | 0x31 | 0x80..=0x81 => float_math_function(function, args),

            FUNC_ABS => abs_function(function, args),

            0x0D | 0x0E | 0x0F | 0x10 | 0x11 | 0x12 | 0x1E | 0x26 | 0x49 | 0x4A | 0x4B | 0x4C
            | 0x4D | 0x4E | 0x4F | 0x55 | 0x56 | 0x50 | 0x53 | 0x8B | 0x98 | 0x99 => {
                str_func::call(function, args)
            }
            0x57
            | 0x58
            | 0x59
            | 0x5A
            | 0x5B
            | 0x5C
            | 0x5D
            | 0x5E
            | 0x60
            | 0x61
            | 0x62
            | 0x63
            | 0x64
            | 0x5F
            | 0x65..=0x6A
            | 0x6B
            | 0x6C..=0x73
            | 0x74
            | 0x75
            | 0x76
            | 0x77
            | 0x78
            | 0x79
            | 0x7A
            | 0x7B
            | 0x7C
            | 0x9F => db_function(function, args),

            FUNC_GET_ITEM => {
                require_function_count(function, args, 2, "two")?;
                let menu = expect_string(&args[0])?;
                let index = args[1].as_int()?;
                self.context
                    .menu_item_name(menu, index)
                    .map(EvalValue::String)
            }

            // GetGroupIndex(菜单, 项)：项的 <Group>（0 = 无分组）。非 0 的语义尚无证据，显式报错。
            // 推断：没有分组信息（Menu 文本项、或 .lpm 项没有 <Group> 标签）等价于 0。
            // 证据：0087 ■選択実行 pc144 `GetGroupIndex(@Sender, 项) == 0` 才会写 選択値；床边 `休む` 的菜单是 Menu 文本项，
            // 没有任何分组概念，真实游戏里它必须走这个分支才能被选中。
            FUNC_GET_GROUP_INDEX => {
                require_function_count(function, args, 2, "two")?;
                let menu = expect_string(&args[0])?;
                let entries = self.context.menu_entries(menu)?;
                let position = match &args[1] {
                    EvalValue::Int(i) => {
                        usize::try_from(*i).map_err(|_| EvalError::InvalidArrayIndex(*i))?
                    }
                    other => {
                        let name = expect_string(other)?;
                        entries
                            .iter()
                            .position(|e| e.name.as_slice() == name)
                            .ok_or_else(|| EvalError::MenuItemNotFound {
                                menu: menu.to_vec(),
                                item: name.to_vec(),
                            })?
                    }
                };
                let entry = entries.get(position).ok_or(EvalError::IndexOutOfRange {
                    index: position,
                    len: entries.len(),
                })?;
                match entry.group {
                    Some(0) | None => Ok(EvalValue::Int(0)),
                    group => Err(EvalError::MenuGroupUnsupported {
                        menu: menu.to_vec(),
                        item: entry.name.clone(),
                        group,
                    }),
                }
            }

            FUNC_INDEX_OF_MENU => {
                require_function_count(function, args, 2, "two")?;
                let menu = expect_string(&args[0])?;
                let item = expect_string(&args[1])?;
                self.context.menu_item_index(menu, item).map(EvalValue::Int)
            }

            // 项目参数为整数时按下标解析成项名；字符串名字保持原有行为。
            0x83 | 0x84 | 0x8C | 0x8D | 0x93 if matches!(args.get(1), Some(EvalValue::Int(_))) => {
                let menu = expect_string(&args[0])?;
                let index = args[1].as_int()?;
                let item = self.context.menu_item_name(menu, index)?;
                let mut resolved = args.to_vec();
                resolved[1] = EvalValue::String(item);
                host_ui_function(function, &resolved)
            }

            0x83 | 0x84 | 0x8C | 0x8D | 0x8E | 0x8F | 0x90 | 0x93 => {
                host_ui_function(function, args)
            }

            // CrySirror 日期函数：LiveMaker 日期序列以 1899-12-30 为纪元。
            0x33 => crysirror_encode_date(function, args),

            0x34 => crysirror_encode_time(function, args),

            0x37..=0x3F => {
                require_function_count(function, args, 1, "one")?;
                let serial = crysirror_value_as_f64(&args[0])?;
                let (date, hms, weekday) = crysirror_decode_date(serial)?;

                match function {
                    0x37 => Ok(EvalValue::Int(i64::from(date.year()))),
                    0x38 => Ok(EvalValue::Int(i64::from(date.month()))),
                    0x39 => Ok(EvalValue::Int(i64::from(date.day()))),
                    0x3A => Ok(EvalValue::Int(i64::from(hms[0]))),
                    0x3B => Ok(EvalValue::Int(i64::from(hms[1]))),
                    0x3C => Ok(EvalValue::Int(i64::from(hms[2]))),
                    0x3D => Ok(EvalValue::Int((weekday + 1) as i64)),
                    0x3E => {
                        const DAYS: [&str; 7] = [
                            "Sunday",
                            "Monday",
                            "Tuesday",
                            "Wednesday",
                            "Thursday",
                            "Friday",
                            "Saturday",
                        ];
                        Ok(EvalValue::String(DAYS[weekday].as_bytes().to_vec()))
                    }
                    0x3F => {
                        const DAYS: [&str; 7] = ["日", "月", "火", "水", "木", "金", "土"];
                        let (bytes, _, _) = encoding_rs::SHIFT_JIS.encode(DAYS[weekday]);
                        Ok(EvalValue::String(bytes.into_owned()))
                    }
                    _ => unreachable!(),
                }
            }

            FUNC_RANDOM => {
                // CrySirror consumes one random sample for both Random() and Random(n).
                let r = next_random_unit();

                match args.first() {
                    None => Ok(EvalValue::Float(r)),
                    Some(value) => {
                        // Match Value::as_int(): Float truncation, Bool 0/1,
                        // String parsing with invalid values becoming 0,
                        // and Array conversion through its first element.
                        let n = db_set_rec_no_value_to_int(value).max(0) as i32;
                        Ok(EvalValue::Int((r * f64::from(n)) as i32 as i64))
                    }
                }
            }

            FUNC_EXISTS => {
                // CrySirror Exists：s(0)，任意类型转字符串，多余参数忽略。
                crys_require_arg(function, args, 0)?;

                let name = crys_value_as_str(&args[0]);
                Ok(EvalValue::Bool(self.context.name_exists(&name)))
            }

            FUNC_FILE_EXISTS => {
                // CrySirror s(0)：任意类型转字符串，多余参数忽略。
                crys_require_arg(function, args, 0)?;
                let path = crys_value_as_str(&args[0]);
                Ok(EvalValue::Bool(crate::memory_db::file_exists(&path)))
            }

            FUNC_VAR_EXISTS => {
                require_function_count(function, args, 1, "one")?;

                let name = expect_string(&args[0])?;
                Ok(EvalValue::Bool(self.context.contains(name)))
            }

            FUNC_INT_TO_STR => int_to_str_function(function, args),

            0x01 => int_to_hex_function(function, args),

            FUNC_INT => {
                // CrySirror Int：as_float().trunc() as i32（超范围时饱和）。
                crys_require_arg(function, args, 0)?;
                Ok(EvalValue::Int(i64::from(
                    crys_value_as_float(&args[0]).trunc() as i32,
                )))
            }

            FUNC_STRING_OF_CHAR => {
                crys_require_arg(function, args, 0)?;
                crys_require_arg(function, args, 1)?;

                let text = crys_value_as_str(&args[0]);
                let decoded = encoding_rs::SHIFT_JIS.decode_without_bom_handling(&text).0;
                let ch = decoded.chars().next().unwrap_or(' ');
                let count = crys_value_as_int(&args[1]).clamp(0, 1 << 20) as usize;
                let ch_text = ch.to_string();
                let encoded = encoding_rs::SHIFT_JIS.encode(&ch_text).0;

                let mut out = Vec::with_capacity(encoded.len().saturating_mul(count));
                for _ in 0..count {
                    out.extend_from_slice(&encoded);
                }
                Ok(EvalValue::String(out))
            }

            _ => {
                if host_stub_enabled() {
                    log_host_call(function, args);
                    Ok(host_stub_value(function))
                } else {
                    Err(EvalError::HostFunctionRequired(function))
                }
            }
        }
    }
}

// GetArraySize(array) returns the product of the dimensions.
// Dimensions are inferred by following the first element because EvalValue
// currently stores nested vectors without explicit shape metadata.
fn array_total_size(value: &EvalValue) -> Result<usize, EvalError> {
    let EvalValue::Array(items) = value else {
        return Err(EvalError::TypeMismatch {
            expected: "Array",
            actual: value_type(value),
        });
    };

    if items.is_empty() {
        return Ok(0);
    }

    let child_size = match &items[0] {
        EvalValue::Array(_) => array_total_size(&items[0])?,
        _ => 1,
    };

    items
        .len()
        .checked_mul(child_size)
        .ok_or(EvalError::InvalidArrayAccess)
}

// GetArraySize(array, dimension) uses a zero-based dimension index.
fn array_dimension_size(value: &EvalValue, dimension: usize) -> Result<usize, EvalError> {
    let mut current = value;

    for _ in 0..dimension {
        let EvalValue::Array(items) = current else {
            return Err(EvalError::InvalidArrayAccess);
        };

        current = items.first().ok_or(EvalError::InvalidArrayAccess)?;
    }

    match current {
        EvalValue::Array(items) => Ok(items.len()),
        _ => Err(EvalError::InvalidArrayAccess),
    }
}

fn resize_array_dimensions(previous: Option<EvalValue>, dimensions: &[usize]) -> EvalValue {
    let Some((&size, remaining)) = dimensions.split_first() else {
        return previous.unwrap_or(EvalValue::Null);
    };

    let mut items = match previous {
        Some(EvalValue::Array(items)) => items,
        _ => Vec::new(),
    };

    items.resize_with(size, || EvalValue::Null);

    if !remaining.is_empty() {
        for item in &mut items {
            let old = std::mem::replace(item, EvalValue::Null);
            *item = resize_array_dimensions(Some(old), remaining);
        }
    }

    EvalValue::Array(items)
}

fn add_delimiter(function: u8, args: &[EvalValue]) -> Result<EvalValue, EvalError> {
    if args.len() < 2 {
        return Err(EvalError::InvalidFunctionArguments {
            function,
            expected: "at least two",
            actual: args.len(),
        });
    }

    // LiveMaker AddDelimiter(Delimiter, String):
    // append only when the source is non-empty and does not already end
    // with the delimiter.
    crys_require_arg(function, args, 0)?;
    crys_require_arg(function, args, 1)?;

    let delimiter = crys_value_as_str(&args[0]);
    let source = crys_value_as_str(&args[1]);

    if source.is_empty() || source.ends_with(&delimiter) {
        return Ok(EvalValue::String(source));
    }

    let mut result = Vec::with_capacity(source.len() + delimiter.len());
    result.extend_from_slice(&source);
    result.extend_from_slice(&delimiter);

    Ok(EvalValue::String(result))
}

fn array_to_string(function: u8, args: &[EvalValue]) -> Result<EvalValue, EvalError> {
    // CrySirror：分隔符缺省 "\r\n"；第 1 参数按 as_array（标量单元素、空字符串为空），
    // 每个元素按 as_str 连接，不要求元素是字符串。
    let _ = function;
    let sep: Vec<u8> = args
        .get(1)
        .map(crys_value_as_str)
        .unwrap_or_else(|| b"\r\n".to_vec());
    let items = args.first().map(crys_value_as_array).unwrap_or_default();
    let mut output = Vec::new();
    for (index, item) in items.iter().enumerate() {
        if index != 0 {
            output.extend_from_slice(&sep);
        }
        output.extend_from_slice(&crys_value_as_str(item));
    }
    Ok(EvalValue::String(output))
}

fn require_function_count(
    function: u8,
    args: &[EvalValue],
    expected: usize,
    description: &'static str,
) -> Result<(), EvalError> {
    if args.len() != expected {
        return Err(EvalError::InvalidFunctionArguments {
            function,
            expected: description,
            actual: args.len(),
        });
    }
    Ok(())
}

fn numeric_extreme(
    function: u8,
    args: &[EvalValue],
    minimum: bool,
) -> Result<EvalValue, EvalError> {
    crys_require_arg(function, args, 0)?;
    crys_require_arg(function, args, 1)?;

    let a = crys_value_as_int(&args[0]);
    let b = crys_value_as_int(&args[1]);

    Ok(EvalValue::Int(if minimum { a.min(b) } else { a.max(b) }))
}

/// CrySirror value.rs parse_int(): parse decimal, `$`-prefixed hex,
/// or a floating-point string truncated toward zero.
fn crys_parse_int(bytes: &[u8]) -> Option<i32> {
    let text = encoding_rs::SHIFT_JIS.decode_without_bom_handling(bytes).0;
    let text = text.trim();

    if let Some(hex) = text.strip_prefix('$') {
        return i64::from_str_radix(hex, 16).ok().map(|value| value as i32);
    }

    text.parse::<i64>()
        .ok()
        .map(|value| value as i32)
        .or_else(|| text.parse::<f64>().ok().map(|value| value.trunc() as i32))
}

// Return byte offsets for each CP932 character boundary.
// The first element is always 0; the last is bytes.len().
fn cp932_character_offsets(bytes: &[u8]) -> Vec<usize> {
    let mut offsets = vec![0];
    let mut index = 0;

    while index < bytes.len() {
        let byte = bytes[index];
        let is_lead = matches!(byte, 0x81..=0x9F | 0xE0..=0xFC);

        if is_lead && index + 1 < bytes.len() {
            index += 2;
        } else {
            index += 1;
        }

        offsets.push(index);
    }

    offsets
}

// Copy(source, start, count), with a 1-based start position.
// Copy uses byte offsets; JCopy uses CP932 character offsets.
fn copy_function(function: u8, args: &[EvalValue], japanese: bool) -> Result<EvalValue, EvalError> {
    crys_require_arg(function, args, 2)?;

    // CrySirror first converts source through Value::as_str().
    // Keep the established byte-slice / CP932-character-slice behavior below.
    let bytes = crys_value_as_str(&args[0]);
    let start = crys_value_as_int(&args[1]);
    let count = crys_value_as_int(&args[2]);

    // CrySirror copy()：起始位置取 index.max(1)（0 或负数按 1，Delphi 语义）；个数 <=0 为空。
    if count <= 0 {
        return Ok(EvalValue::String(Vec::new()));
    }
    let start = start.max(1);

    let start_index = usize::try_from(start - 1).unwrap_or(usize::MAX);
    let count = usize::try_from(count).unwrap_or(usize::MAX);

    if japanese {
        let offsets = cp932_character_offsets(&bytes);
        let character_count = offsets.len() - 1;

        if start_index >= character_count {
            return Ok(EvalValue::String(Vec::new()));
        }

        let end_index = start_index.saturating_add(count).min(character_count);
        let byte_start = offsets[start_index];
        let byte_end = offsets[end_index];

        Ok(EvalValue::String(bytes[byte_start..byte_end].to_vec()))
    } else {
        if start_index >= bytes.len() {
            return Ok(EvalValue::String(Vec::new()));
        }

        let end_index = start_index.saturating_add(count).min(bytes.len());

        Ok(EvalValue::String(bytes[start_index..end_index].to_vec()))
    }
}

// Count CP932 characters in the original byte representation.
// ASCII and half-width katakana occupy one byte; ordinary CP932
// lead-byte sequences occupy two bytes.
fn cp932_character_count(bytes: &[u8]) -> usize {
    cp932_character_offsets(bytes).len() - 1
}

fn require_count(
    operator: u8,
    operands: &[EvalValue],
    expected: usize,
    description: &'static str,
) -> Result<(), EvalError> {
    if operands.len() != expected {
        return Err(EvalError::InvalidOperandCount {
            operator,
            expected: description,
            actual: operands.len(),
        });
    }
    Ok(())
}

fn expect_string(value: &EvalValue) -> Result<&[u8], EvalError> {
    match value {
        EvalValue::String(bytes) => Ok(bytes),
        other => Err(EvalError::TypeMismatch {
            expected: "String",
            actual: value_type(other),
        }),
    }
}

fn values_equal(a: &EvalValue, b: &EvalValue) -> bool {
    match (a, b) {
        // LiveMaker 把 0/1 常量编码为 PARAM_FLAG (Bool)，与 Int 变量比较时需按 0/1 等价。
        (EvalValue::Bool(flag), EvalValue::Int(n)) | (EvalValue::Int(n), EvalValue::Bool(flag)) => {
            *n == i64::from(*flag)
        }
        (EvalValue::Int(i), EvalValue::Float(f)) | (EvalValue::Float(f), EvalValue::Int(i)) => {
            (*i as f64) == *f
        }
        (EvalValue::Int(i), EvalValue::Float80(raw))
        | (EvalValue::Float80(raw), EvalValue::Int(i)) => (*i as f64) == float80_to_f64(raw),
        (EvalValue::Float(f), EvalValue::Float80(raw))
        | (EvalValue::Float80(raw), EvalValue::Float(f)) => *f == float80_to_f64(raw),
        (EvalValue::Float80(lhs), EvalValue::Float80(rhs)) => {
            float80_to_f64(lhs) == float80_to_f64(rhs)
        }
        _ => a == b,
    }
}

fn is_plus_numeric(value: &EvalValue) -> bool {
    matches!(
        value,
        EvalValue::Int(_) | EvalValue::Float(_) | EvalValue::Float80(_) | EvalValue::Bool(_)
    )
}

fn plus_as_int(value: &EvalValue) -> Result<i64, EvalError> {
    Ok(match value {
        EvalValue::Int(v) => *v,
        EvalValue::Bool(v) => i64::from(*v),
        EvalValue::Float(v) => v.trunc() as i64,
        EvalValue::Float80(raw) => float80_to_f64(raw).trunc() as i64,
        EvalValue::String(bytes) => {
            let decoded = encoding_rs::SHIFT_JIS.decode_without_bom_handling(bytes).0;
            let trimmed = decoded.trim();
            if trimmed.eq_ignore_ascii_case("true") {
                1
            } else {
                trimmed
                    .parse::<i64>()
                    .or_else(|_| trimmed.parse::<f64>().map(|v| v.trunc() as i64))
                    .unwrap_or(0)
            }
        }
        EvalValue::Array(values) => {
            if let Some(first) = values.first() {
                plus_as_int(first)?
            } else {
                0
            }
        }
        EvalValue::Null => 0,
    })
}

fn plus_as_f64(value: &EvalValue) -> Result<f64, EvalError> {
    Ok(match value {
        EvalValue::Float(v) => *v,
        EvalValue::Float80(raw) => float80_to_f64(raw),
        EvalValue::String(bytes) => {
            let decoded = encoding_rs::SHIFT_JIS.decode_without_bom_handling(bytes).0;
            decoded
                .trim()
                .parse::<f64>()
                .unwrap_or(plus_as_int(value)? as f64)
        }
        _ => plus_as_int(value)? as f64,
    })
}

fn plus_to_string_bytes(value: &EvalValue) -> Vec<u8> {
    match value {
        EvalValue::String(bytes) => bytes.clone(),
        EvalValue::Int(v) => v.to_string().into_bytes(),
        EvalValue::Float(v) => format_float_str(*v).into_bytes(),
        EvalValue::Float80(raw) => format_float_str(float80_to_f64(raw)).into_bytes(),
        EvalValue::Bool(true) => b"TRUE".to_vec(),
        EvalValue::Bool(false) => b"FALSE".to_vec(),
        EvalValue::Null => Vec::new(),
        EvalValue::Array(values) => values
            .iter()
            .map(plus_to_string_bytes)
            .collect::<Vec<_>>()
            .join(&b'\r'),
    }
}

/// CrySirror Value::as_float():
/// Float 原样返回；String 先解析 f64，失败后退回 as_int；其他类型走 as_int。
fn crysirror_value_as_f64(value: &EvalValue) -> Result<f64, EvalError> {
    match value {
        EvalValue::Float(v) => Ok(*v),
        EvalValue::Float80(raw) => Ok(float80_to_f64(raw)),
        EvalValue::String(bytes) => {
            let decoded = encoding_rs::SHIFT_JIS.decode_without_bom_handling(bytes).0;
            let trimmed = decoded.trim();
            Ok(trimmed
                .parse::<f64>()
                .unwrap_or_else(|_| f64::from(db_set_rec_no_value_to_int(value) as i32)))
        }
        other => Ok(f64::from(db_set_rec_no_value_to_int(other) as i32)),
    }
}

fn crysirror_value_as_i32(value: &EvalValue) -> i32 {
    db_set_rec_no_value_to_int(value) as i32
}

fn crysirror_invalid_date() -> EvalError {
    EvalError::TypeMismatch {
        expected: "valid LiveMaker date/time",
        actual: "invalid value",
    }
}

fn crysirror_date_epoch() -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(1899, 12, 30).expect("valid LiveMaker date epoch")
}

fn crysirror_encode_date(function: u8, args: &[EvalValue]) -> Result<EvalValue, EvalError> {
    require_function_count(function, args, 3, "three")?;

    let year = crysirror_value_as_i32(&args[0]);
    let month = crysirror_value_as_i32(&args[1]) as u32;
    let day = crysirror_value_as_i32(&args[2]) as u32;

    let date =
        chrono::NaiveDate::from_ymd_opt(year, month, day).ok_or_else(crysirror_invalid_date)?;

    let days = (date - crysirror_date_epoch()).num_days();
    Ok(EvalValue::Float(days as f64))
}

fn crysirror_encode_time(function: u8, args: &[EvalValue]) -> Result<EvalValue, EvalError> {
    require_function_count(function, args, 3, "three")?;

    let hour = crysirror_value_as_i32(&args[0]) as u32;
    let minute = crysirror_value_as_i32(&args[1]) as u32;
    let second = crysirror_value_as_i32(&args[2]) as u32;

    let time =
        chrono::NaiveTime::from_hms_opt(hour, minute, second).ok_or_else(crysirror_invalid_date)?;

    Ok(EvalValue::Float(
        f64::from(time.num_seconds_from_midnight()) / 86400.0,
    ))
}

/// 返回 (日期, 时分秒, 星期索引)；星期索引 Sunday=0。
fn crysirror_decode_date(serial: f64) -> Result<(chrono::NaiveDate, [i32; 3], usize), EvalError> {
    if !serial.is_finite() || serial.abs() >= 4_000_000.0 {
        return Err(crysirror_invalid_date());
    }

    let millis = (serial.abs().fract() * 86_400_000.0).round() as i64;
    let days = serial.trunc() as i64 + millis / 86_400_000;
    let seconds = ((millis % 86_400_000) / 1000) as i32;

    let date = crysirror_date_epoch()
        .checked_add_signed(chrono::Duration::days(days))
        .ok_or_else(crysirror_invalid_date)?;

    let hms = [seconds / 3600, seconds / 60 % 60, seconds % 60];
    let weekday = date.weekday().num_days_from_sunday() as usize;

    Ok((date, hms, weekday))
}

fn number_as_f64(value: &EvalValue) -> Result<f64, EvalError> {
    match value {
        EvalValue::Int(v) => Ok(*v as f64),
        EvalValue::Float(v) => Ok(*v),
        EvalValue::Float80(raw) => Ok(float80_to_f64(raw)),
        other => Err(EvalError::TypeMismatch {
            expected: "numeric",
            actual: value_type(other),
        }),
    }
}

fn parse_variable_target(
    text: &[u8],
    context: &EvalContext,
) -> Result<(Vec<u8>, Vec<i64>), EvalError> {
    let Some(open) = text.iter().position(|b| *b == b'[') else {
        return Ok((text.to_vec(), Vec::new()));
    };
    let name = trim_ascii(&text[..open]).to_vec();
    let mut indices = Vec::new();
    let mut rest = &text[open..];
    while let Some(after_open) = rest.strip_prefix(b"[") {
        let Some(close) = after_open.iter().position(|b| *b == b']') else {
            return Err(EvalError::InvalidFunctionArguments {
                function: 0x9B,
                expected: "balanced variable index brackets",
                actual: 1,
            });
        };
        let inner = trim_ascii(&after_open[..close]);
        let index = if !inner.is_empty() && inner.iter().all(|b| b.is_ascii_digit() || *b == b'-') {
            crys_parse_int(inner).map(i64::from).unwrap_or(0)
        } else {
            context.get(inner).map(crys_value_as_int).unwrap_or(0)
        };
        indices.push(index);
        rest = &after_open[close + 1..];
    }
    if !rest.is_empty() {
        return Err(EvalError::InvalidFunctionArguments {
            function: 0x9B,
            expected: "variable[index] syntax",
            actual: 1,
        });
    }
    Ok((name, indices))
}

fn read_variable_element(root: &EvalValue, indices: &[i64]) -> EvalValue {
    let mut current = root.clone();
    for &index in indices {
        current = match current {
            EvalValue::Array(items) => usize::try_from(index)
                .ok()
                .and_then(|i| items.get(i).cloned())
                .unwrap_or_else(|| EvalValue::String(Vec::new())),
            other if index == 0 => other,
            _ => EvalValue::String(Vec::new()),
        };
    }
    current
}

fn write_variable_element(
    current: &mut EvalValue,
    indices: &[i64],
    value: EvalValue,
    fill: &EvalValue,
) -> Result<(), EvalError> {
    let Some((&index, remaining)) = indices.split_first() else {
        *current = value;
        return Ok(());
    };
    let index = usize::try_from(index).map_err(|_| EvalError::InvalidArrayIndex(index))?;
    if index >= 1 << 20 {
        return Err(EvalError::InvalidArrayIndex(index as i64));
    }
    if !matches!(current, EvalValue::Array(_)) {
        let old = std::mem::replace(current, EvalValue::Array(Vec::new()));
        if !matches!(&old, EvalValue::String(bytes) if bytes.is_empty()) {
            *current = EvalValue::Array(vec![old]);
        }
    }
    let EvalValue::Array(items) = current else {
        unreachable!()
    };
    while items.len() <= index {
        items.push(fill.clone());
    }
    write_variable_element(&mut items[index], remaining, value, fill)
}

fn trim_ascii(mut bytes: &[u8]) -> &[u8] {
    while bytes.first().is_some_and(|b| b.is_ascii_whitespace()) {
        bytes = &bytes[1..];
    }
    while bytes.last().is_some_and(|b| b.is_ascii_whitespace()) {
        bytes = &bytes[..bytes.len() - 1];
    }
    bytes
}

fn read_array_path(root: &EvalValue, indices: &[usize]) -> Result<EvalValue, EvalError> {
    let mut current = root;

    for &index in indices {
        match current {
            EvalValue::Array(items) => {
                current = items.get(index).ok_or(EvalError::IndexOutOfRange {
                    index,
                    len: items.len(),
                })?;
            }
            _ => return Err(EvalError::InvalidArrayAccess),
        }
    }

    Ok(current.clone())
}

fn write_array_path(
    current: &mut EvalValue,
    indices: &[usize],
    value: EvalValue,
) -> Result<(), EvalError> {
    let Some((&index, remaining)) = indices.split_first() else {
        *current = value;
        return Ok(());
    };

    match current {
        EvalValue::Array(items) => {
            let len = items.len();
            let child = items
                .get_mut(index)
                .ok_or(EvalError::IndexOutOfRange { index, len })?;
            write_array_path(child, remaining, value)
        }
        _ => Err(EvalError::InvalidArrayAccess),
    }
}

pub fn evaluate(parser: &LiveParser, context: &mut EvalContext) -> Result<EvalValue, EvalError> {
    LiveEvaluator::new(context).evaluate(parser)
}

pub fn evaluate_bool(parser: &LiveParser, context: &mut EvalContext) -> Result<bool, EvalError> {
    evaluate(parser, context)?.as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn param(type_id: u8, value: ParamValue) -> Param {
        Param { type_id, value }
    }

    fn entry(type_id: u8, name: &[u8], operands: Vec<Param>) -> OpeData {
        OpeData {
            type_id,
            name: name.to_vec(),
            func: None,
            operands,
        }
    }

    fn parser(entries: Vec<OpeData>) -> LiveParser {
        LiveParser { entries }
    }

    fn int(value: i32) -> Param {
        param(PARAM_INT, ParamValue::Int(value))
    }

    fn var(name: &[u8]) -> Param {
        param(PARAM_VAR, ParamValue::StringBytes(name.to_vec()))
    }

    fn flag(value: u8) -> Param {
        param(PARAM_FLAG, ParamValue::Flag(value))
    }

    fn string(value: &[u8]) -> Param {
        param(PARAM_STR, ParamValue::StringBytes(value.to_vec()))
    }

    fn func_entry(name: &[u8], func: u8, operands: Vec<Param>) -> OpeData {
        OpeData {
            type_id: 11,
            name: name.to_vec(),
            func: Some(func),
            operands,
        }
    }

    #[test]
    fn to_client_xy_are_inverse_of_to_screen_xy() {
        let mut ctx = EvalContext::new();
        ctx.register_object(b"parent".to_vec());
        ctx.register_object(b"child".to_vec());
        ctx.set_object_property(b"parent", PR_LEFT, EvalValue::Int(120));
        ctx.set_object_property(b"parent", PR_TOP, EvalValue::Int(45));
        ctx.set_object_property(b"child", PR_PARENT, EvalValue::String(b"parent".to_vec()));
        ctx.set_object_property(b"child", PR_LEFT, EvalValue::Int(30));
        ctx.set_object_property(b"child", PR_TOP, EvalValue::Int(15));
        let screen_x = evaluate(
            &parser(vec![func_entry(
                b"____x",
                0x23,
                vec![string(b"child"), int(7)],
            )]),
            &mut ctx,
        )
        .unwrap();
        let client_x = evaluate(
            &parser(vec![func_entry(
                b"____x2",
                0x21,
                vec![string(b"child"), int(157)],
            )]),
            &mut ctx,
        )
        .unwrap();
        let screen_y = evaluate(
            &parser(vec![func_entry(
                b"____y",
                0x24,
                vec![string(b"child"), int(9)],
            )]),
            &mut ctx,
        )
        .unwrap();
        let client_y = evaluate(
            &parser(vec![func_entry(
                b"____y2",
                0x22,
                vec![string(b"child"), int(69)],
            )]),
            &mut ctx,
        )
        .unwrap();
        assert_eq!(screen_x, EvalValue::Int(157));
        assert_eq!(client_x, EvalValue::Int(7));
        assert_eq!(screen_y, EvalValue::Int(69));
        assert_eq!(client_y, EvalValue::Int(9));
    }

    #[test]
    fn pushvar_popvar_restore_scalars_arrays_and_nesting() {
        let mut ctx = EvalContext::new();
        ctx.set(b"counter".to_vec(), EvalValue::Int(7));
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![EvalValue::Int(1), EvalValue::Int(2)]),
        );
        let push = parser(vec![func_entry(
            b"____push",
            0x9B,
            vec![string(b"counter"), string(b"items[1]")],
        )]);
        assert_eq!(evaluate(&push, &mut ctx).unwrap(), EvalValue::Bool(true));
        ctx.set(b"counter".to_vec(), EvalValue::Int(99));
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![EvalValue::Int(8), EvalValue::Int(9)]),
        );
        // Nested groups restore in strict LIFO order.
        assert_eq!(evaluate(&push, &mut ctx).unwrap(), EvalValue::Bool(true));
        ctx.set(b"counter".to_vec(), EvalValue::Int(111));
        let pop = parser(vec![func_entry(b"____pop", 0x9C, vec![])]);
        assert_eq!(evaluate(&pop, &mut ctx).unwrap(), EvalValue::Bool(true));
        assert_eq!(ctx.get(b"counter"), Some(&EvalValue::Int(99)));
        assert_eq!(evaluate(&pop, &mut ctx).unwrap(), EvalValue::Bool(true));
        assert_eq!(ctx.get(b"counter"), Some(&EvalValue::Int(7)));
        assert_eq!(
            ctx.get(b"items"),
            Some(&EvalValue::Array(vec![
                EvalValue::Int(8),
                EvalValue::Int(2)
            ]))
        );
        assert_eq!(evaluate(&pop, &mut ctx).unwrap(), EvalValue::Bool(false));
    }

    #[test]
    fn pushvar_popvar_supports_array_growth_and_empty_element_restore() {
        let mut ctx = EvalContext::new();
        ctx.set(b"items".to_vec(), EvalValue::Array(vec![EvalValue::Int(1)]));
        let push = parser(vec![func_entry(
            b"____push",
            0x9B,
            vec![string(b"items[3]")],
        )]);
        evaluate(&push, &mut ctx).unwrap();
        ctx.set(b"items".to_vec(), EvalValue::Array(vec![EvalValue::Int(8)]));
        let pop = parser(vec![func_entry(b"____pop", 0x9C, vec![])]);
        evaluate(&pop, &mut ctx).unwrap();
        assert_eq!(
            ctx.get(b"items"),
            Some(&EvalValue::Array(vec![
                EvalValue::Int(8),
                EvalValue::String(Vec::new()),
                EvalValue::String(Vec::new()),
                EvalValue::String(Vec::new())
            ]))
        );
    }

    #[test]
    fn pushvar_popvar_rejects_negative_restore_after_prior_targets_are_restored() {
        let mut ctx = EvalContext::new();
        ctx.set(b"first".to_vec(), EvalValue::Int(1));
        ctx.set(b"items".to_vec(), EvalValue::Array(vec![EvalValue::Int(2)]));
        let push = parser(vec![func_entry(
            b"____push",
            0x9B,
            vec![string(b"first"), string(b"items[-1]")],
        )]);
        evaluate(&push, &mut ctx).unwrap();
        ctx.set(b"first".to_vec(), EvalValue::Int(9));
        let pop = parser(vec![func_entry(b"____pop", 0x9C, vec![])]);
        assert!(matches!(
            evaluate(&pop, &mut ctx),
            Err(EvalError::InvalidArrayIndex(-1))
        ));
        // CrySirror processes the group in order: the first target is restored,
        // the invalid second target errors, and the group remains available.
        assert_eq!(ctx.get(b"first"), Some(&EvalValue::Int(1)));
    }

    #[test]
    fn create_object_maps_class_ids_and_delete_is_recursive() {
        let mut ctx = EvalContext::new();
        let create_parent = parser(vec![func_entry(
            b"____a",
            0xA1,
            vec![int(2), string(b"parent")],
        )]);
        let create_child = parser(vec![func_entry(
            b"____b",
            0xA1,
            vec![int(8), string(b"child"), string(b"parent")],
        )]);
        assert_eq!(
            evaluate(&create_parent, &mut ctx).unwrap(),
            EvalValue::Bool(true)
        );
        assert_eq!(
            evaluate(&create_child, &mut ctx).unwrap(),
            EvalValue::Bool(true)
        );
        assert!(ctx.object_exists(b"parent"));
        assert!(ctx.object_exists(b"child"));
        assert_eq!(
            ctx.object_meta.get(&b"parent"[..]).map(|meta| meta.kind),
            Some(0x08)
        );
        assert_eq!(
            ctx.object_meta.get(&b"child"[..]).map(|meta| meta.kind),
            Some(0x09)
        );
        assert_eq!(ctx.object_children(b"parent"), vec![b"child".to_vec()]);
        let delete = parser(vec![func_entry(b"____d", 0xA2, vec![string(b"parent")])]);
        assert_eq!(evaluate(&delete, &mut ctx).unwrap(), EvalValue::Bool(true));
        assert!(!ctx.object_exists(b"parent"));
        assert!(!ctx.object_exists(b"child"));
        assert_eq!(evaluate(&delete, &mut ctx).unwrap(), EvalValue::Bool(false));
    }

    #[test]
    fn create_object_visual_name_collision_renames_existing_object() {
        let mut ctx = EvalContext::new();
        ctx.register_object_with_kind(b"sprite".to_vec(), 0x09);
        let create = parser(vec![func_entry(
            b"____new",
            0xA1,
            vec![int(8), string(b"sprite")],
        )]);
        assert_eq!(evaluate(&create, &mut ctx).unwrap(), EvalValue::Bool(true));
        assert!(ctx.object_exists(b"sprite"));
        assert!(ctx.object_exists(b"sprite_2"));
    }

    #[test]
    fn ime_functions_match_base_control_semantics_and_require_edit_host() {
        let mut ctx = EvalContext::new();
        let get_missing = parser(vec![func_entry(b"____get", 0xA6, vec![string(b"missing")])]);
        assert_eq!(
            evaluate(&get_missing, &mut ctx).unwrap(),
            EvalValue::Bool(false)
        );

        ctx.register_object_with_kind(b"box".to_vec(), 0x08);
        let get_box = parser(vec![func_entry(b"____get", 0xA6, vec![string(b"box")])]);
        assert_eq!(
            evaluate(&get_box, &mut ctx).unwrap(),
            EvalValue::Bool(false)
        );
        let set_closed_implicit = parser(vec![func_entry(b"____set0", 0xA7, vec![string(b"box")])]);
        assert_eq!(
            evaluate(&set_closed_implicit, &mut ctx).unwrap(),
            EvalValue::Bool(true)
        );
        let set_closed = parser(vec![func_entry(
            b"____set",
            0xA7,
            vec![string(b"box"), int(0)],
        )]);
        assert_eq!(
            evaluate(&set_closed, &mut ctx).unwrap(),
            EvalValue::Bool(true)
        );
        let set_open = parser(vec![func_entry(
            b"____set",
            0xA7,
            vec![string(b"box"), int(1)],
        )]);
        assert_eq!(
            evaluate(&set_open, &mut ctx).unwrap(),
            EvalValue::Bool(false)
        );

        ctx.register_object_with_kind(b"edit".to_vec(), 0x2B);
        let get_edit = parser(vec![func_entry(b"____edit", 0xA6, vec![string(b"edit")])]);
        assert!(matches!(
            evaluate(&get_edit, &mut ctx),
            Err(EvalError::HostFunctionRequired(0xA6))
        ));
    }

    #[test]
    fn in_primary_in_cabinet_follow_parent_chain() {
        let call = |id: u8, name: &[u8], ctx: &mut EvalContext| {
            let p = LiveParser {
                entries: vec![func_entry(b"____r", id, vec![string(name)])],
            };
            evaluate(&p, ctx)
        };
        let mut ctx = EvalContext::new();
        ctx.register_object(vec![1u8]);
        ctx.register_object(b"base".to_vec());
        ctx.register_object(b"child".to_vec());
        // 未设 PR_PARENT：根为 Primary（与 ToScreenX 的既有约定一致）
        assert_eq!(
            call(0x45, b"base", &mut ctx).unwrap(),
            EvalValue::Bool(true)
        );
        assert_eq!(
            call(0x9A, b"base", &mut ctx).unwrap(),
            EvalValue::Bool(false)
        );
        // 0075 的写法：InPrimary 为真后把对象挪进 \x01
        ctx.set_object_property(b"base", PR_PARENT, EvalValue::String(vec![1u8]));
        assert_eq!(
            call(0x45, b"base", &mut ctx).unwrap(),
            EvalValue::Bool(false)
        );
        assert_eq!(
            call(0x9A, b"base", &mut ctx).unwrap(),
            EvalValue::Bool(false)
        );
        // [1] 是另一屏幕，不是 Cabinet；子对象跟随父对象所在屏幕。
        ctx.set_object_property(b"child", PR_PARENT, EvalValue::String(b"base".to_vec()));
        assert_eq!(
            call(0x9A, b"child", &mut ctx).unwrap(),
            EvalValue::Bool(false)
        );
        // 还原为 ""
        ctx.set_object_property(b"base", PR_PARENT, EvalValue::String(Vec::new()));
        assert_eq!(
            call(0x45, b"child", &mut ctx).unwrap(),
            EvalValue::Bool(true)
        );
        // 不存在的对象：两者都为 false（推断，见 0x45 | 0x9A 分支的注释）
        assert_eq!(
            call(0x45, b"nope", &mut ctx).unwrap(),
            EvalValue::Bool(false)
        );
        assert_eq!(
            call(0x9A, b"nope", &mut ctx).unwrap(),
            EvalValue::Bool(false)
        );
    }

    #[test]
    fn in_primary_rejects_broken_cyclic_and_invalid_parent_chains() {
        let call = |name: &[u8], ctx: &mut EvalContext| {
            let p = LiveParser {
                entries: vec![func_entry(b"____r", 0x45, vec![string(name)])],
            };
            evaluate(&p, ctx)
        };

        let mut ctx = EvalContext::new();
        ctx.register_object(vec![1u8]);
        ctx.register_object(b"broken".to_vec());
        ctx.register_object(b"cycle_a".to_vec());
        ctx.register_object(b"cycle_b".to_vec());
        ctx.register_object(b"invalid".to_vec());
        ctx.register_object(b"normal_parent".to_vec());
        ctx.register_object(b"normal_child".to_vec());

        // CrySirror resolve_parent：未知父对象名回退到 Primary screen。
        ctx.set_object_property(b"broken", PR_PARENT, EvalValue::String(b"ghost".to_vec()));
        assert_eq!(call(b"broken", &mut ctx).unwrap(), EvalValue::Bool(true));

        // 父链循环：不能误判为 Primary。
        ctx.set_object_property(
            b"cycle_a",
            PR_PARENT,
            EvalValue::String(b"cycle_b".to_vec()),
        );
        ctx.set_object_property(
            b"cycle_b",
            PR_PARENT,
            EvalValue::String(b"cycle_a".to_vec()),
        );
        assert_eq!(call(b"cycle_a", &mut ctx).unwrap(), EvalValue::Bool(false));

        // PR_PARENT 类型错误：布尔查询返回 false，不把异常当成 Primary。
        ctx.set_object_property(b"invalid", PR_PARENT, EvalValue::Int(123));
        assert_eq!(call(b"invalid", &mut ctx).unwrap(), EvalValue::Bool(false));

        // 正常父子链最终落在 Primary 根，子对象仍属于 Primary。
        ctx.set_object_property(
            b"normal_child",
            PR_PARENT,
            EvalValue::String(b"normal_parent".to_vec()),
        );
        assert_eq!(
            call(b"normal_child", &mut ctx).unwrap(),
            EvalValue::Bool(true)
        );

        // 父对象进入 Cabinet 后，子对象不再属于 Primary。
        ctx.set_object_property(b"normal_parent", PR_PARENT, EvalValue::String(vec![1u8]));
        assert_eq!(
            call(b"normal_child", &mut ctx).unwrap(),
            EvalValue::Bool(false)
        );

        // 不存在的对象仍返回 false。
        assert_eq!(call(b"missing", &mut ctx).unwrap(), EvalValue::Bool(false));
    }

    #[test]
    fn copy_array_and_copy_mem_write_value_verbatim_like_crysirror() {
        let call = |f: u8, dst: &[u8], src: &[u8], ctx: &mut EvalContext| {
            let p = LiveParser {
                entries: vec![func_entry(b"____r", f, vec![var(dst), var(src)])],
            };
            evaluate(&p, ctx)
        };
        let mut ctx = EvalContext::new();
        let arr = EvalValue::Array(vec![EvalValue::Int(1), EvalValue::Int(2)]);
        ctx.set(b"src".to_vec(), arr.clone());
        call(0x46, b"dst", b"src", &mut ctx).unwrap();
        assert_eq!(ctx.get(b"dst"), Some(&arr));
        // 值语义：之后改来源不影响目标
        ctx.set(b"src".to_vec(), EvalValue::Array(vec![]));
        assert_eq!(ctx.get(b"dst"), Some(&arr));
        // 来源读不到 -> 空字符串，不报错
        call(0x46, b"d2", b"missing", &mut ctx).unwrap();
        assert_eq!(ctx.get(b"d2"), Some(&EvalValue::String(Vec::new())));
        // 标量原样写入
        ctx.set(b"scalar".to_vec(), EvalValue::Int(3));
        call(0x46, b"d3", b"scalar", &mut ctx).unwrap();
        assert_eq!(ctx.get(b"d3"), Some(&EvalValue::Int(3)));
        // 字符串不拆行，原样复制
        let text = EvalValue::String(b"a\r\nb\r\n".to_vec());
        ctx.set(b"txt".to_vec(), text.clone());
        call(0x46, b"d4", b"txt", &mut ctx).unwrap();
        assert_eq!(ctx.get(b"d4"), Some(&text));
        // CopyMem 与 CopyArray 相同：目标不必预先存在，也不要求等长
        ctx.set(b"src".to_vec(), arr.clone());
        ctx.set(b"short".to_vec(), EvalValue::Array(vec![EvalValue::Int(0)]));
        call(0x17, b"short", b"src", &mut ctx).unwrap();
        assert_eq!(ctx.get(b"short"), Some(&arr));
        call(0x17, b"fresh", b"src", &mut ctx).unwrap();
        assert_eq!(ctx.get(b"fresh"), Some(&arr));
    }

    #[test]
    fn string_to_array_matches_crysirror_default_separator_and_count() {
        let run = |ops: Vec<_>, ctx: &mut EvalContext| {
            let p = LiveParser {
                entries: vec![func_entry(b"____r", FUNC_STRING_TO_ARRAY, ops)],
            };
            evaluate(&p, ctx)
        };
        let strs = |v: &[&[u8]]| {
            EvalValue::Array(v.iter().map(|x| EvalValue::String(x.to_vec())).collect())
        };
        let mut ctx = EvalContext::new();
        // 默认 CRLF，不去末尾空元素
        run(vec![string(b"a\r\nb\r\n"), var(b"out")], &mut ctx).unwrap();
        assert_eq!(ctx.get(b"out"), Some(&strs(&[b"a", b"b", b""])));
        // 只有 LF 的文本不拆
        run(vec![string(b"a\nb"), var(b"out")], &mut ctx).unwrap();
        assert_eq!(ctx.get(b"out"), Some(&strs(&[b"a\nb"])));
        // 空文本 -> 空数组
        run(vec![string(b""), var(b"out")], &mut ctx).unwrap();
        assert_eq!(ctx.get(b"out"), Some(&EvalValue::Array(vec![])));
        // 显式分隔符
        run(vec![string(b"x,y,,z"), var(b"out"), string(b",")], &mut ctx).unwrap();
        assert_eq!(ctx.get(b"out"), Some(&strs(&[b"x", b"y", b"", b"z"])));
        // 分隔符为空 -> 回到 CRLF
        run(vec![string(b"p\r\nq"), var(b"out"), string(b"")], &mut ctx).unwrap();
        assert_eq!(ctx.get(b"out"), Some(&strs(&[b"p", b"q"])));
        // 源是数组 -> 以 CRLF 连接后再拆（等价于逐元素字符串化）
        ctx.set(
            b"srcarr".to_vec(),
            EvalValue::Array(vec![EvalValue::Int(1), EvalValue::Int(2)]),
        );
        run(vec![var(b"srcarr"), var(b"out")], &mut ctx).unwrap();
        assert_eq!(ctx.get(b"out"), Some(&strs(&[b"1", b"2"])));
        // 源变量读不到 -> 空字符串 -> 空数组
        run(vec![var(b"nope"), var(b"out")], &mut ctx).unwrap();
        assert_eq!(ctx.get(b"out"), Some(&EvalValue::Array(vec![])));
    }

    #[test]
    fn fill_mem_matches_crysirror_flat_fill() {
        let run = |ops: Vec<_>, ctx: &mut EvalContext| {
            let p = LiveParser {
                entries: vec![func_entry(b"____r", FUNC_FILL_MEM, ops)],
            };
            evaluate(&p, ctx)
        };
        let ints = |v: &[i64]| EvalValue::Array(v.iter().map(|x| EvalValue::Int(*x)).collect());
        let mut ctx = EvalContext::new();
        ctx.set(b"a".to_vec(), ints(&[1, 2, 3]));
        run(vec![var(b"a"), int(0)], &mut ctx).unwrap();
        assert_eq!(ctx.get(b"a"), Some(&ints(&[0, 0, 0])));
        // 嵌套数组：每个顶层元素整体换成值（不递归）
        ctx.set(
            b"n".to_vec(),
            EvalValue::Array(vec![ints(&[1]), ints(&[2, 3])]),
        );
        run(vec![var(b"n"), int(9)], &mut ctx).unwrap();
        assert_eq!(ctx.get(b"n"), Some(&ints(&[9, 9])));
        // 空数组或未定义：直接写入该值
        ctx.set(b"e".to_vec(), EvalValue::Array(vec![]));
        run(vec![var(b"e"), int(7)], &mut ctx).unwrap();
        assert_eq!(ctx.get(b"e"), Some(&EvalValue::Int(7)));
        run(vec![var(b"fresh"), int(5)], &mut ctx).unwrap();
        assert_eq!(ctx.get(b"fresh"), Some(&EvalValue::Int(5)));
        // 值缺省 -> Int(0)
        ctx.set(b"d".to_vec(), ints(&[4, 4]));
        run(vec![var(b"d")], &mut ctx).unwrap();
        assert_eq!(ctx.get(b"d"), Some(&ints(&[0, 0])));
    }

    #[test]
    fn get_var_type_matches_crysirror_declaration_codes_and_name_resolution() {
        let query = |param: Param, ctx: &mut EvalContext| {
            let parser = LiveParser {
                entries: vec![func_entry(b"____type", 0x82, vec![param])],
            };
            evaluate(&parser, ctx)
        };
        let mut ctx = EvalContext::new();
        let declarations = [
            (b"nullish".as_slice(), 0u8, EvalValue::Null),
            (b"integer".as_slice(), 1u8, EvalValue::Int(7)),
            (b"floating".as_slice(), 2u8, EvalValue::Float80([0; 10])),
            (b"boolean".as_slice(), 3u8, EvalValue::Bool(true)),
            (
                b"string".as_slice(),
                4u8,
                EvalValue::String(b"text".to_vec()),
            ),
        ];
        for (name, type_id, value) in declarations {
            ctx.declare_type(name, type_id);
            ctx.set(name.to_vec(), value);
            assert_eq!(
                query(string(name), &mut ctx).unwrap(),
                EvalValue::Int(i64::from(type_id)),
                "type code for {}",
                String::from_utf8_lossy(name),
            );
        }

        // An explicit string is a variable-name lookup; missing names map to 0.
        assert_eq!(
            query(string(b"not_declared"), &mut ctx).unwrap(),
            EvalValue::Int(0)
        );

        // A non-string Var argument uses its reference name.
        assert_eq!(query(var(b"integer"), &mut ctx).unwrap(), EvalValue::Int(1));

        // CrySirror's reference rule: a non-empty string value is itself treated as the name.
        ctx.declare_type(b"name_holder", 4);
        ctx.set(
            b"name_holder".to_vec(),
            EvalValue::String(b"integer".to_vec()),
        );
        assert_eq!(
            query(var(b"name_holder"), &mut ctx).unwrap(),
            EvalValue::Int(1)
        );

        // An empty string falls back to the referenced variable's own name.
        ctx.set(b"empty_holder".to_vec(), EvalValue::String(Vec::new()));
        ctx.declare_type(b"empty_holder", 4);
        assert_eq!(
            query(var(b"empty_holder"), &mut ctx).unwrap(),
            EvalValue::Int(4)
        );
    }

    #[test]
    fn get_var_type_rejects_missing_argument_and_evaluates_extra_arguments() {
        let mut ctx = EvalContext::new();
        let missing = LiveParser {
            entries: vec![func_entry(b"____type", 0x82, vec![])],
        };
        assert!(matches!(
            evaluate(&missing, &mut ctx),
            Err(EvalError::InvalidFunctionArguments { function: 0x82, .. })
        ));

        ctx.declare_type(b"n", 1);
        ctx.set(b"n".to_vec(), EvalValue::Int(3));
        let with_extra = LiveParser {
            entries: vec![func_entry(
                b"____type",
                0x82,
                vec![string(b"n"), var(b"missing_extra")],
            )],
        };
        assert!(matches!(
            evaluate(&with_extra, &mut ctx),
            Err(EvalError::UnknownVariable(name)) if name == b"missing_extra"
        ));
    }

    #[test]
    fn float_into_declared_int_truncates_and_into_declared_str_stringifies() {
        let mut ctx = EvalContext::new();
        ctx.declare_type(b"i", 1);
        ctx.declare_type(b"s", 4);
        ctx.declare_type(b"f", 0);
        // (21 + 20 - 1) / 20 = 2.0；(10 + 20 - 1) / 20 = 1.45 -> 1
        assert_eq!(
            ctx.coerce_for_declared(b"i", EvalValue::Float(1.45)),
            EvalValue::Int(1)
        );
        assert_eq!(
            ctx.coerce_for_declared(b"s", EvalValue::Float(1.0)),
            EvalValue::String(b"1".to_vec())
        );
        // 非 Float 值、未声明或其他类型的变量不动
        assert_eq!(
            ctx.coerce_for_declared(b"i", EvalValue::Int(7)),
            EvalValue::Int(7)
        );
        assert_eq!(
            ctx.coerce_for_declared(b"s", EvalValue::Int(7)),
            EvalValue::Int(7)
        );
        assert_eq!(
            ctx.coerce_for_declared(b"f", EvalValue::Float(1.5)),
            EvalValue::Float(1.5)
        );
        assert_eq!(
            ctx.coerce_for_declared(b"nope", EvalValue::Float(1.5)),
            EvalValue::Float(1.5)
        );
    }

    #[test]
    fn group_index_of_an_item_without_group_info_is_zero() {
        let p = parser(vec![func_entry(
            b"____arg",
            FUNC_GET_GROUP_INDEX,
            vec![string(b"m"), string(b"A")],
        )]);
        let mut ctx = EvalContext::new();
        ctx.register_object(b"m".to_vec());
        ctx.set_menu_kind(b"m", Some(crate::menu_items::MenuKind::Text));
        ctx.set_object_property(b"m", PR_TEXT, EvalValue::String(b"A".to_vec()));
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(0));
    }

    #[test]
    fn fix_str_matches_crysirror_cp932_scan_and_string_conversion() {
        let run = |param| {
            let p = LiveParser {
                entries: vec![func_entry(b"____r", 0x40, vec![param])],
            };
            evaluate(&p, &mut EvalContext::new()).unwrap()
        };
        let s = |b: &[u8]| EvalValue::String(b.to_vec());
        let roundtrip = |b: &[u8]| {
            let decoded = encoding_rs::SHIFT_JIS.decode_without_bom_handling(b).0;
            EvalValue::String(encoding_rs::SHIFT_JIS.encode(&decoded).0.into_owned())
        };

        assert_eq!(run(string(b"ab\x82")), s(b"ab"));
        assert_eq!(run(string(b"ab\x82\xa0")), roundtrip(b"ab\x82\xa0"));
        assert_eq!(run(string(b"abc")), s(b"abc"));
        assert_eq!(run(string(b"")), s(b""));
        assert_eq!(run(string(b"\x82")), s(b""));

        // 上游只检查 lead 后是否存在字节，不验证 trail 的合法性。
        assert_eq!(run(string(b"ab\x82A")), roundtrip(b"ab\x82A"));
        assert_eq!(run(string(b"\x82\x82")), roundtrip(b"\x82\x82"));

        // Value::as_str() 转换语义：Int(123) -> "123"。
        assert_eq!(run(int(123)), s(b"123"));
    }

    #[test]
    fn assign_temp_binds_at_temp_to_the_named_variable() {
        let mut ctx = EvalContext::new();
        ctx.set(b"hero".to_vec(), EvalValue::Int(5));
        ctx.set(
            b"list".to_vec(),
            EvalValue::Array(vec![EvalValue::Int(1), EvalValue::Int(2)]),
        );
        let bind = |ctx: &mut EvalContext, name: &[u8]| {
            let p = LiveParser {
                entries: vec![func_entry(b"____r", 0x54, vec![string(name)])],
            };
            evaluate(&p, ctx).unwrap()
        };
        // 不存在的变量：返回 false，不绑定。
        assert_eq!(bind(&mut ctx, b"nobody"), EvalValue::Bool(false));
        // 绑定到变量：读写 @Temp 即读写 hero。
        assert_eq!(bind(&mut ctx, b"hero"), EvalValue::Bool(true));
        let read = LiveParser {
            entries: vec![OpeData {
                type_id: 1,
                name: b"____x".to_vec(),
                func: None,
                operands: vec![var(b"@Temp")],
            }],
        };
        assert_eq!(evaluate(&read, &mut ctx).unwrap(), EvalValue::Int(5));
        ctx.set(b"@Temp".to_vec(), EvalValue::Int(9));
        assert_eq!(ctx.get(b"hero"), Some(&EvalValue::Int(9)));
        // 带下标。
        assert_eq!(bind(&mut ctx, b"list[1]"), EvalValue::Bool(true));
        assert_eq!(evaluate(&read, &mut ctx).unwrap(), EvalValue::Int(2));
        ctx.set(b"@Temp".to_vec(), EvalValue::Int(7));
        assert_eq!(
            ctx.get(b"list"),
            Some(&EvalValue::Array(vec![
                EvalValue::Int(1),
                EvalValue::Int(7)
            ]))
        );
        // @Temp 自己不能当目标。
        assert_eq!(bind(&mut ctx, b"@Temp"), EvalValue::Bool(false));
    }

    #[test]
    fn list_save_caption_writes_sorted_caption_and_slot_arrays() {
        crate::memory_db::clear_save_captions();
        crate::memory_db::set_save_caption(12, b"twelve");
        crate::memory_db::set_save_caption(2, b"two");
        crate::memory_db::set_save_caption(7, b"");

        let parser = LiveParser {
            entries: vec![func_entry(
                b"____count",
                0x86,
                vec![var(b"captions"), var(b"slot_numbers")],
            )],
        };
        let mut ctx = EvalContext::new();
        assert_eq!(evaluate(&parser, &mut ctx).unwrap(), EvalValue::Int(3));
        assert_eq!(
            ctx.get(b"captions"),
            Some(&EvalValue::Array(vec![
                EvalValue::String(b"two".to_vec()),
                EvalValue::String(Vec::new()),
                EvalValue::String(b"twelve".to_vec()),
            ]))
        );
        assert_eq!(
            ctx.get(b"slot_numbers"),
            Some(&EvalValue::Array(vec![
                EvalValue::Int(2),
                EvalValue::Int(7),
                EvalValue::Int(12),
            ]))
        );
    }

    #[test]
    fn list_save_caption_returns_empty_arrays_without_saved_slots() {
        crate::memory_db::clear_save_captions();
        let parser = LiveParser {
            entries: vec![func_entry(
                b"____count",
                0x86,
                vec![var(b"captions"), var(b"slot_numbers")],
            )],
        };
        let mut ctx = EvalContext::new();
        assert_eq!(evaluate(&parser, &mut ctx).unwrap(), EvalValue::Int(0));
        assert_eq!(ctx.get(b"captions"), Some(&EvalValue::Array(Vec::new())));
        assert_eq!(
            ctx.get(b"slot_numbers"),
            Some(&EvalValue::Array(Vec::new()))
        );
    }

    #[test]
    fn list_save_caption_requires_two_variable_outputs_and_reads_extra_args() {
        crate::memory_db::clear_save_captions();
        let mut ctx = EvalContext::new();
        let too_few = LiveParser {
            entries: vec![func_entry(b"____count", 0x86, vec![var(b"captions")])],
        };
        assert!(matches!(
            evaluate(&too_few, &mut ctx),
            Err(EvalError::InvalidFunctionArguments { function: 0x86, .. })
        ));

        let wrong_output_kind = LiveParser {
            entries: vec![func_entry(
                b"____count",
                0x86,
                vec![string(b"captions"), var(b"slot_numbers")],
            )],
        };
        assert!(matches!(
            evaluate(&wrong_output_kind, &mut ctx),
            Err(EvalError::InvalidParameterType(PARAM_STR))
        ));

        let extra_unreadable = LiveParser {
            entries: vec![func_entry(
                b"____count",
                0x86,
                vec![var(b"captions"), var(b"slot_numbers"), var(b"must_be_read")],
            )],
        };
        assert_eq!(
            evaluate(&extra_unreadable, &mut ctx).unwrap(),
            EvalValue::Int(0)
        );
    }

    #[test]
    fn get_save_caption_is_empty_without_save_and_uses_injected_caption() {
        let run = |slot: i32| {
            let p = LiveParser {
                entries: vec![func_entry(b"____r", 0x1B, vec![int(slot)])],
            };
            evaluate(&p, &mut EvalContext::new()).unwrap()
        };
        assert_eq!(run(7), EvalValue::String(Vec::new()));
        crate::memory_db::set_save_caption(7, b"slot seven");
        assert_eq!(run(7), EvalValue::String(b"slot seven".to_vec()));
    }

    #[test]
    fn insert_array_matches_crysirror_clamp_and_no_flatten() {
        let arr = |v: &[i64]| EvalValue::Array(v.iter().map(|x| EvalValue::Int(*x)).collect());
        let run = |ctx: &mut EvalContext, ops: Vec<_>| {
            let p = LiveParser {
                entries: vec![func_entry(b"____r", 0x43, ops)],
            };
            evaluate(&p, ctx)
        };
        // 中间插入
        let mut ctx = EvalContext::new();
        ctx.set(b"arr".to_vec(), arr(&[10, 20, 30]));
        run(&mut ctx, vec![var(b"arr"), int(1), int(99)]).unwrap();
        assert_eq!(ctx.get(b"arr"), Some(&arr(&[10, 99, 20, 30])));
        // 超出长度 -> 末尾；负数 -> 开头
        run(&mut ctx, vec![var(b"arr"), int(99), int(7)]).unwrap();
        assert_eq!(ctx.get(b"arr"), Some(&arr(&[10, 99, 20, 30, 7])));
        run(&mut ctx, vec![var(b"arr"), int(-5), int(1)]).unwrap();
        assert_eq!(ctx.get(b"arr"), Some(&arr(&[1, 10, 99, 20, 30, 7])));
        // 缺省第 3 参数 -> 插入空字符串
        let mut ctx = EvalContext::new();
        ctx.set(b"arr".to_vec(), arr(&[5]));
        run(&mut ctx, vec![var(b"arr"), int(0)]).unwrap();
        assert_eq!(
            ctx.get(b"arr"),
            Some(&EvalValue::Array(vec![
                EvalValue::String(Vec::new()),
                EvalValue::Int(5)
            ]))
        );
        // 数组值不展开
        let mut ctx = EvalContext::new();
        ctx.set(b"arr".to_vec(), arr(&[1, 2]));
        ctx.set(b"src".to_vec(), arr(&[8, 9]));
        run(&mut ctx, vec![var(b"arr"), int(1), var(b"src")]).unwrap();
        assert_eq!(
            ctx.get(b"arr"),
            Some(&EvalValue::Array(vec![
                EvalValue::Int(1),
                arr(&[8, 9]),
                EvalValue::Int(2)
            ]))
        );
        // 目标变量不存在 -> 报错（所有实参必须可读）
        let mut ctx = EvalContext::new();
        assert!(run(&mut ctx, vec![var(b"nope"), int(0), int(1)]).is_err());
    }

    #[test]
    fn delete_array_matches_crysirror_clamp_and_default_count() {
        let arr = |v: &[i64]| EvalValue::Array(v.iter().map(|x| EvalValue::Int(*x)).collect());
        let run = |ctx: &mut EvalContext, ops: Vec<_>| {
            let p = LiveParser {
                entries: vec![func_entry(b"____r", 0x44, ops)],
            };
            evaluate(&p, ctx)
        };
        let mut ctx = EvalContext::new();
        ctx.set(b"arr".to_vec(), arr(&[10, 20, 30, 40]));
        run(&mut ctx, vec![var(b"arr"), int(0), int(1)]).unwrap();
        assert_eq!(ctx.get(b"arr"), Some(&arr(&[20, 30, 40])));
        // 个数缺省 = 1
        run(&mut ctx, vec![var(b"arr"), int(0)]).unwrap();
        assert_eq!(ctx.get(b"arr"), Some(&arr(&[30, 40])));
        // 个数超出 -> 夹到剩余长度
        run(&mut ctx, vec![var(b"arr"), int(1), int(99)]).unwrap();
        assert_eq!(ctx.get(b"arr"), Some(&arr(&[30])));
        // 位置超出 -> 夹到末尾，什么都不删
        run(&mut ctx, vec![var(b"arr"), int(99), int(1)]).unwrap();
        assert_eq!(ctx.get(b"arr"), Some(&arr(&[30])));
        // 个数为负 -> 0
        run(&mut ctx, vec![var(b"arr"), int(0), int(-3)]).unwrap();
        assert_eq!(ctx.get(b"arr"), Some(&arr(&[30])));
        // 位置为负 -> 按 0
        run(&mut ctx, vec![var(b"arr"), int(-1), int(1)]).unwrap();
        assert_eq!(ctx.get(b"arr"), Some(&arr(&[])));
        // 空字符串目标 -> as_array = []，写回空数组
        let mut ctx = EvalContext::new();
        ctx.set(b"s".to_vec(), EvalValue::String(Vec::new()));
        run(&mut ctx, vec![var(b"s"), int(0), int(1)]).unwrap();
        assert_eq!(ctx.get(b"s"), Some(&arr(&[])));
        // 目标变量不存在 -> 报错
        let mut ctx = EvalContext::new();
        assert!(run(&mut ctx, vec![var(b"nope"), int(0), int(1)]).is_err());
    }

    #[test]
    fn resumable_file_dialog_matches_crysirror_open_save_and_cancel_semantics() {
        let open_filter = b"Text files|*.txt;*.dat|All files|*.*";
        let save_filter = b"Save files|*.sav";
        let p = parser(vec![
            func_entry(
                b"____open_result",
                0x94,
                vec![var(b"chosen_open"), string(open_filter)],
            ),
            func_entry(
                b"____save_result",
                0x95,
                vec![var(b"chosen_save"), string(save_filter)],
            ),
        ]);
        let mut ctx = EvalContext::new();
        let mut evaluator = LiveEvaluator::new(&mut ctx);

        let first = evaluator.evaluate_resumable(&p, None, false).unwrap();
        let continuation = match first {
            EvalProgress::FileDialogRequested {
                request,
                continuation,
            } => {
                assert_eq!(request.function, 0x94);
                assert_eq!(request.filter, open_filter);
                continuation
            }
            other => panic!("expected SelectOpenFile request, got {:?}", other),
        };

        let second = evaluator
            .evaluate_resumable_file_dialog(
                &p,
                continuation,
                Some(b"G:\\picked\\input.txt".to_vec()),
            )
            .unwrap();
        let continuation = match second {
            EvalProgress::FileDialogRequested {
                request,
                continuation,
            } => {
                assert_eq!(request.function, 0x95);
                assert_eq!(request.filter, save_filter);
                continuation
            }
            other => panic!("expected SelectSaveFile request, got {:?}", other),
        };
        assert_eq!(
            evaluator.context.get(b"chosen_open"),
            Some(&EvalValue::String(b"G:\\picked\\input.txt".to_vec()))
        );

        let complete = evaluator
            .evaluate_resumable_file_dialog(&p, continuation, None)
            .unwrap();
        assert!(matches!(
            complete,
            EvalProgress::Complete(EvalValue::Bool(false))
        ));
        assert!(evaluator.context.get(b"chosen_save").is_none());
    }

    #[test]
    fn file_dialog_requires_output_variable_and_defaults_missing_filter() {
        for operands in [vec![], vec![string(b"not-a-variable")]] {
            let p = parser(vec![func_entry(b"____r", 0x94, operands)]);
            let mut ctx = EvalContext::new();
            let mut evaluator = LiveEvaluator::new(&mut ctx);
            assert!(evaluator.evaluate_resumable(&p, None, false).is_err());
        }

        // CrySirror uses an empty filter when argument 2 is omitted.
        let p = parser(vec![func_entry(b"____r", 0x94, vec![var(b"selected")])]);
        let mut ctx = EvalContext::new();
        let mut evaluator = LiveEvaluator::new(&mut ctx);
        match evaluator.evaluate_resumable(&p, None, false).unwrap() {
            EvalProgress::FileDialogRequested { request, .. } => {
                assert_eq!(request.function, 0x94);
                assert!(request.filter.is_empty());
            }
            other => panic!("expected empty-filter file dialog request, got {:?}", other),
        }
    }

    #[test]
    fn resumable_select_directory_matches_crysirror_folder_path_semantics() {
        let p = parser(vec![
            func_entry(b"____directory", 0x96, vec![var(b"selected_directory")]),
            func_entry(
                b"____directory_cancel",
                0x96,
                vec![var(b"cancelled_directory")],
            ),
        ]);
        let mut ctx = EvalContext::new();
        let mut evaluator = LiveEvaluator::new(&mut ctx);

        let first = evaluator.evaluate_resumable(&p, None, false).unwrap();
        let continuation = match first {
            EvalProgress::FileDialogRequested {
                request,
                continuation,
            } => {
                assert_eq!(request.function, 0x96);
                assert!(request.filter.is_empty());
                continuation
            }
            other => panic!("expected SelectDirectory request, got {:?}", other),
        };

        let second = evaluator
            .evaluate_resumable_file_dialog(&p, continuation, Some(b"S:\\exports".to_vec()))
            .unwrap();
        let continuation = match second {
            EvalProgress::FileDialogRequested {
                request,
                continuation,
            } => {
                assert_eq!(request.function, 0x96);
                continuation
            }
            other => panic!("expected second SelectDirectory request, got {:?}", other),
        };
        assert_eq!(
            evaluator.context.get(b"selected_directory"),
            Some(&EvalValue::String(b"S:\\exports\\".to_vec()))
        );

        let complete = evaluator
            .evaluate_resumable_file_dialog(&p, continuation, None)
            .unwrap();
        assert!(matches!(
            complete,
            EvalProgress::Complete(EvalValue::Bool(false))
        ));
        assert!(evaluator.context.get(b"cancelled_directory").is_none());
    }

    #[test]
    fn select_directory_requires_output_variable_but_filter_is_optional() {
        let p = parser(vec![func_entry(b"____directory", 0x96, vec![])]);
        let mut ctx = EvalContext::new();
        let mut evaluator = LiveEvaluator::new(&mut ctx);
        assert!(evaluator.evaluate_resumable(&p, None, false).is_err());

        let p = parser(vec![func_entry(
            b"____directory",
            0x96,
            vec![string(b"not-a-variable")],
        )]);
        let mut ctx = EvalContext::new();
        let mut evaluator = LiveEvaluator::new(&mut ctx);
        assert!(evaluator.evaluate_resumable(&p, None, false).is_err());
    }

    #[test]
    fn resumable_save_screen_handles_two_requests_in_one_calc() {
        let p = parser(vec![
            func_entry(b"____first", 0x89, vec![string(b"mem:first.gal")]),
            func_entry(b"____second", 0x89, vec![string(b"mem:second.gal")]),
        ]);
        let mut ctx = EvalContext::new();
        let mut evaluator = LiveEvaluator::new(&mut ctx);

        let first = evaluator.evaluate_resumable(&p, None, false).unwrap();
        let continuation = match first {
            EvalProgress::HostRequest {
                request,
                continuation,
            } => {
                assert_eq!(request.path, b"mem:first.gal");
                continuation
            }
            other => panic!("expected first host request, got {:?}", other),
        };

        let second = evaluator
            .evaluate_resumable(&p, Some(continuation), true)
            .unwrap();
        let continuation = match second {
            EvalProgress::HostRequest {
                request,
                continuation,
            } => {
                assert_eq!(request.path, b"mem:second.gal");
                assert_eq!(
                    continuation.temporaries.get(b"____first".as_slice()),
                    Some(&EvalValue::Int(0))
                );
                continuation
            }
            other => panic!("expected second host request, got {:?}", other),
        };

        let complete = evaluator
            .evaluate_resumable(&p, Some(continuation), true)
            .unwrap();
        assert!(matches!(
            complete,
            EvalProgress::Complete(EvalValue::Int(0))
        ));
    }

    #[test]
    fn list_compo_and_save_screen_reject_bad_arguments() {
        // ListCompo 仍按控件名登记。
        let p = parser(vec![func_entry(b"____r", 0x20, vec![])]);
        assert!(evaluate(&p, &mut EvalContext::new()).is_err());
        let mut ctx = EvalContext::new();
        let p = parser(vec![func_entry(b"____r", 0x20, vec![string(b"ctl")])]);
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(0));
        assert_eq!(ctx.get_ui_control(b"ctl"), 0);

        // SaveScreen 的参数是虚拟文件路径，不是控件名。
        for args in [
            vec![string(b"mem:__savescr.gal")],
            vec![string(b"mem:__savescr.gal"), int(320), int(240)],
        ] {
            let p = parser(vec![func_entry(b"____r", 0x89, args)]);
            let mut ctx = EvalContext::new();
            assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(0));
            assert!(!ctx
                .ui_controls
                .contains_key(b"mem:__savescr.gal".as_slice()));
        }

        for args in [vec![], vec![string(b"x"), int(1)]] {
            let p = parser(vec![func_entry(b"____r", 0x89, args)]);
            assert!(evaluate(&p, &mut EvalContext::new()).is_err());
        }
    }

    #[test]
    fn get_display_mode_matches_crysirror_reference_semantics() {
        crate::memory_db::set_display_modes(&[
            (800, 600, 32, 60),
            (1024, 768, 16, 0),
            (
                i64::MAX,
                i64::MIN,
                i64::from(i32::MAX) + 1,
                i64::from(i32::MIN) - 1,
            ),
        ]);

        let call = |operands: Vec<Param>, ctx: &mut EvalContext| {
            let p = LiveParser {
                entries: vec![func_entry(b"____r", 0x41, operands)],
            };
            evaluate(&p, ctx)
        };

        // Successful lookup writes all four outputs and returns Flag(true).
        // Bool index conversion follows CrySirror Value::as_int().
        let mut ctx = EvalContext::new();
        assert_eq!(
            call(
                vec![
                    flag(1),
                    var(b"wd"),
                    var(b"ht"),
                    var(b"bp"),
                    var(b"rf"),
                    string(b"ignored extra argument"),
                ],
                &mut ctx,
            )
            .unwrap(),
            EvalValue::Bool(true),
        );
        assert_eq!(ctx.get(b"wd"), Some(&EvalValue::Int(1024)));
        assert_eq!(ctx.get(b"ht"), Some(&EvalValue::Int(768)));
        assert_eq!(ctx.get(b"bp"), Some(&EvalValue::Int(16)));
        assert_eq!(ctx.get(b"rf"), Some(&EvalValue::Int(0)));

        // i64 mode fields are narrowed to i32 before being returned as Int.
        assert_eq!(
            call(
                vec![
                    int(2),
                    var(b"wide_w"),
                    var(b"wide_h"),
                    var(b"wide_bpp"),
                    var(b"wide_hz"),
                ],
                &mut ctx,
            )
            .unwrap(),
            EvalValue::Bool(true),
        );
        assert_eq!(ctx.get(b"wide_w"), Some(&EvalValue::Int(-1)));
        assert_eq!(ctx.get(b"wide_h"), Some(&EvalValue::Int(0)));
        assert_eq!(
            ctx.get(b"wide_bpp"),
            Some(&EvalValue::Int(i64::from(i32::MIN))),
        );
        assert_eq!(
            ctx.get(b"wide_hz"),
            Some(&EvalValue::Int(i64::from(i32::MAX))),
        );

        // Invalid index returns false without validating output references.
        ctx.set(b"sentinel".to_vec(), EvalValue::Int(99));
        assert_eq!(
            call(
                vec![int(-1), var(b"sentinel"), string(b"not an output variable")],
                &mut ctx,
            )
            .unwrap(),
            EvalValue::Bool(false),
        );
        assert_eq!(ctx.get(b"sentinel"), Some(&EvalValue::Int(99)));
        assert_eq!(
            call(vec![int(99)], &mut ctx).unwrap(),
            EvalValue::Bool(false),
        );

        // A valid mode writes outputs in order. A later invalid output
        // reference must not roll back the first successful write.
        let mut partial = EvalContext::new();
        assert!(call(
            vec![int(0), var(b"written_first"), string(b"not a variable")],
            &mut partial,
        )
        .is_err());
        assert_eq!(partial.get(b"written_first"), Some(&EvalValue::Int(800)),);

        // Missing later outputs also preserve earlier writes.
        let mut missing = EvalContext::new();
        assert!(call(vec![int(0), var(b"written_before_missing")], &mut missing).is_err());
        assert_eq!(
            missing.get(b"written_before_missing"),
            Some(&EvalValue::Int(800)),
        );

        // Empty table plus omitted index: n(0) defaults to zero,
        // then the missing mode returns false before output validation.
        crate::memory_db::set_display_modes(&[]);
        assert_eq!(call(vec![], &mut ctx).unwrap(), EvalValue::Bool(false),);
    }

    #[test]
    fn display_mode_copy_file_wallpaper_and_open_url() {
        // GetDisplayMode：宿主注入表；越界/空表报错
        crate::memory_db::set_display_modes(&[(800, 600, 32, 60), (1024, 768, 16, 0)]);
        let call = |idx: i32, ctx: &mut EvalContext| {
            let p = LiveParser {
                entries: vec![func_entry(
                    b"____r",
                    0x41,
                    vec![int(idx), var(b"wd"), var(b"ht"), var(b"bp"), var(b"rf")],
                )],
            };
            evaluate(&p, ctx)
        };
        let mut ctx = EvalContext::new();
        assert_eq!(call(1, &mut ctx).unwrap(), EvalValue::Bool(true));
        assert_eq!(ctx.get(b"wd"), Some(&EvalValue::Int(1024)));
        assert_eq!(ctx.get(b"bp"), Some(&EvalValue::Int(16)));
        assert_eq!(ctx.get(b"rf"), Some(&EvalValue::Int(0)));
        assert_eq!(call(2, &mut ctx).unwrap(), EvalValue::Bool(false));
        crate::memory_db::set_display_modes(&[]);
        assert_eq!(call(0, &mut ctx).unwrap(), EvalValue::Bool(false));

        // CopyFile：来源不存在报错；存在则拷贝到目标
        let copy = |src: &[u8], dst: &[u8]| {
            let p = LiveParser {
                entries: vec![func_entry(b"____r", 0x9E, vec![string(src), string(dst)])],
            };
            evaluate(&p, &mut EvalContext::new())
        };
        assert!(copy(b"mem:__nope.gal", b"save:x.gal").is_err());
        crate::memory_db::add_file(b"mem:__savescr.gal", b"PIXELS");
        assert_eq!(
            copy(b"mem:__savescr.gal", b"save:__savescr3.gal").unwrap(),
            EvalValue::Bool(true)
        );
        assert_eq!(
            crate::memory_db::get_file(b"save:__savescr3.gal"),
            Some(b"PIXELS".to_vec())
        );

        // SetWallPaper / OpenUrl：记录宿主动作
        drain_host_actions();
        let p = LiveParser {
            entries: vec![func_entry(b"____r", 0x7D, vec![string(b"bg.png"), int(2)])],
        };
        evaluate(&p, &mut EvalContext::new()).unwrap();
        let p = LiveParser {
            entries: vec![func_entry(b"____r", 0x87, vec![string(b"http://x")])],
        };
        evaluate(&p, &mut EvalContext::new()).unwrap();
        assert_eq!(
            drain_host_actions(),
            vec![
                HostAction::SetWallPaper {
                    path: b"bg.png".to_vec(),
                    mode: 2
                },
                HostAction::OpenUrl {
                    url: b"http://x".to_vec()
                },
            ]
        );
        let p = LiveParser {
            entries: vec![func_entry(b"____r", 0x87, vec![])],
        };
        assert!(evaluate(&p, &mut EvalContext::new()).is_err());
    }

    #[test]
    fn string_replace_accepts_flag_and_int_for_replace_all() {
        let run = |flag: Param| {
            let p = LiveParser {
                entries: vec![func_entry(
                    b"____r",
                    0x53,
                    vec![string(b"a-b-c"), string(b"-"), string(b"+"), flag],
                )],
            };
            evaluate(&p, &mut EvalContext::new()).unwrap()
        };
        let s = |b: &[u8]| EvalValue::String(b.to_vec());
        // Flag(1)=全部替换，Flag(0)=只替换第一处（与语料里的 Flag 形态一致）
        assert_eq!(run(param(PARAM_FLAG, ParamValue::Flag(1))), s(b"a+b+c"));
        assert_eq!(run(param(PARAM_FLAG, ParamValue::Flag(0))), s(b"a+b-c"));
        assert_eq!(run(int(0)), s(b"a+b-c"));
    }

    #[test]
    fn load_text_file_writes_lines_array_and_returns_count() {
        crate::memory_db::add_file(b"lines_basic.txt", b"hello");
        crate::memory_db::add_file(b"lines_mixed.txt", b"a\r\nb\nc\r\n");
        crate::memory_db::add_file(b"lines_empty.txt", b"");
        crate::memory_db::add_file(b"lines_cr.txt", b"x\ry\n\nz");
        let run = |path: &[u8], ctx: &mut EvalContext| {
            let p = parser(vec![func_entry(
                b"____r",
                0x48,
                vec![var(b"target"), string(path)],
            )]);
            evaluate(&p, ctx)
        };
        let strs = |v: &[&[u8]]| {
            EvalValue::Array(v.iter().map(|x| EvalValue::String(x.to_vec())).collect())
        };
        let mut ctx = EvalContext::new();
        assert_eq!(
            run(b"lines_basic.txt", &mut ctx).unwrap(),
            EvalValue::Int(1)
        );
        assert_eq!(ctx.get(b"target"), Some(&strs(&[b"hello"])));
        assert_eq!(
            run(b"lines_mixed.txt", &mut ctx).unwrap(),
            EvalValue::Int(3)
        );
        assert_eq!(ctx.get(b"target"), Some(&strs(&[b"a", b"b", b"c"])));
        assert_eq!(
            run(b"lines_empty.txt", &mut ctx).unwrap(),
            EvalValue::Int(0)
        );
        assert_eq!(ctx.get(b"target"), Some(&EvalValue::Array(vec![])));
        // 孤立 \r 留在行内，空行保留
        assert_eq!(run(b"lines_cr.txt", &mut ctx).unwrap(), EvalValue::Int(3));
        assert_eq!(ctx.get(b"target"), Some(&strs(&[b"x\ry", b"", b"z"])));
    }

    #[test]
    fn load_text_file_missing_returns_false_and_keeps_old() {
        let _ = crate::memory_db::drain_missing_files();
        let mut ctx = EvalContext::new();
        ctx.set(b"target".to_vec(), EvalValue::String(b"old".to_vec()));
        let p = parser(vec![func_entry(
            b"____r",
            0x48,
            vec![var(b"target"), string(b"no_such_0x48.txt")],
        )]);
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Bool(false));
        assert_eq!(
            ctx.get(b"target"),
            Some(&EvalValue::String(b"old".to_vec()))
        );
        let missing = crate::memory_db::drain_missing_files();
        assert!(missing.contains(&crate::memory_db::normalize_path(b"no_such_0x48.txt")));
    }

    #[test]
    fn load_text_file_cp932_bytes_preserved() {
        let cp932 = vec![0x83, 0x65, 0x83, 0x58, 0x83, 0x67]; // "テスト"
        crate::memory_db::add_file(b"load_cp932.txt", &cp932);
        let mut ctx = EvalContext::new();
        let p = parser(vec![func_entry(
            b"____r",
            0x48,
            vec![var(b"t"), string(b"load_cp932.txt")],
        )]);
        evaluate(&p, &mut ctx).unwrap();
        assert_eq!(
            ctx.get(b"t"),
            Some(&EvalValue::Array(vec![EvalValue::String(cp932)]))
        );
    }

    #[test]
    fn load_text_file_wrong_operand_count_errors() {
        let mut ctx = EvalContext::new();
        let too_few = parser(vec![func_entry(b"____r", 0x48, vec![var(b"t")])]);
        assert!(matches!(
            evaluate(&too_few, &mut ctx),
            Err(EvalError::InvalidFunctionArguments { .. })
        ));
        let too_many = parser(vec![func_entry(
            b"____r",
            0x48,
            vec![var(b"t"), string(b"x"), int(1)],
        )]);
        assert!(matches!(
            evaluate(&too_many, &mut ctx),
            Err(EvalError::InvalidFunctionArguments { .. })
        ));
    }

    #[test]
    fn load_text_file_path_via_var_operand() {
        crate::memory_db::add_file(b"via_var.txt", b"content");
        let mut ctx = EvalContext::new();
        ctx.set(
            b"path_var".to_vec(),
            EvalValue::String(b"via_var.txt".to_vec()),
        );
        let p = parser(vec![func_entry(
            b"____r",
            0x48,
            vec![var(b"target"), var(b"path_var")],
        )]);
        evaluate(&p, &mut ctx).unwrap();
        assert_eq!(
            ctx.get(b"target"),
            Some(&EvalValue::Array(vec![EvalValue::String(
                b"content".to_vec()
            )]))
        );
    }

    #[test]
    fn file_exists_checks_injected_file_with_normalized_path() {
        let _ = crate::memory_db::drain_missing_files();
        crate::memory_db::add_file(b"Assets\\Probe.TXT", b"present");

        let mut ctx = EvalContext::new();
        ctx.set(
            b"file_path".to_vec(),
            EvalValue::String(b"ASSETS/probe.txt".to_vec()),
        );
        let p = parser(vec![func_entry(
            b"____r",
            FUNC_FILE_EXISTS,
            vec![var(b"file_path")],
        )]);

        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Bool(true));
        assert!(crate::memory_db::drain_missing_files().is_empty());
    }

    #[test]
    fn file_exists_missing_returns_false_without_recording_missing_file() {
        let _ = crate::memory_db::drain_missing_files();
        let mut ctx = EvalContext::new();
        let p = parser(vec![func_entry(
            b"____r",
            FUNC_FILE_EXISTS,
            vec![string(b"not_in_virtual_fs.dat")],
        )]);

        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Bool(false));
        assert!(crate::memory_db::drain_missing_files().is_empty());
    }

    #[test]
    fn file_exists_requires_an_argument_and_ignores_extras() {
        let mut ctx = EvalContext::new();
        let too_few = parser(vec![func_entry(b"____r", FUNC_FILE_EXISTS, vec![])]);
        let too_many = parser(vec![func_entry(
            b"____r",
            FUNC_FILE_EXISTS,
            vec![string(b"a"), string(b"b")],
        )]);

        assert!(matches!(
            evaluate(&too_few, &mut ctx),
            Err(EvalError::InvalidFunctionArguments { .. })
        ));
        // CrySirror 忽略多余参数。
        assert_eq!(
            evaluate(&too_many, &mut ctx).unwrap(),
            EvalValue::Bool(false)
        );
    }

    #[test]
    fn ui_control_store_roundtrip() {
        let mut c = EvalContext::new();
        assert_eq!(c.get_ui_control(b"chk1"), 0);
        c.set_ui_control(b"chk1", 1);
        assert_eq!(c.get_ui_control(b"chk1"), 1);
        c.set_ui_control(b"chk1", 0);
        assert_eq!(c.get_ui_control(b"chk1"), 0);
    }

    #[test]
    fn to_screen_y_no_parent() {
        let mut ctx = EvalContext::new();
        ctx.register_object(b"c".to_vec());
        ctx.set_object_property(b"c", PR_TOP, EvalValue::Int(100));
        let p = parser(vec![func_entry(b"____r", 0x24, vec![string(b"c"), int(0)])]);
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(100));
    }

    #[test]
    fn to_screen_y_single_parent() {
        let mut ctx = EvalContext::new();
        ctx.register_object(b"c".to_vec());
        ctx.register_object(b"p".to_vec());
        ctx.set_object_property(b"c", PR_TOP, EvalValue::Int(30));
        ctx.set_object_property(b"c", PR_PARENT, EvalValue::String(b"p".to_vec()));
        ctx.set_object_property(b"p", PR_TOP, EvalValue::Int(200));
        let p = parser(vec![func_entry(b"____r", 0x24, vec![string(b"c"), int(0)])]);
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(230));
    }

    #[test]
    fn to_screen_y_multi_level_parent() {
        let mut ctx = EvalContext::new();
        for n in [b"c".as_slice(), b"p", b"gp"] {
            ctx.register_object(n.to_vec());
        }
        ctx.set_object_property(b"c", PR_TOP, EvalValue::Int(10));
        ctx.set_object_property(b"c", PR_PARENT, EvalValue::String(b"p".to_vec()));
        ctx.set_object_property(b"p", PR_TOP, EvalValue::Int(20));
        ctx.set_object_property(b"p", PR_PARENT, EvalValue::String(b"gp".to_vec()));
        ctx.set_object_property(b"gp", PR_TOP, EvalValue::Int(300));
        let p = parser(vec![func_entry(b"____r", 0x24, vec![string(b"c"), int(0)])]);
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(330));
    }

    #[test]
    fn to_screen_y_offset_nonzero() {
        let mut ctx = EvalContext::new();
        ctx.register_object(b"c".to_vec());
        ctx.register_object(b"p".to_vec());
        ctx.set_object_property(b"c", PR_TOP, EvalValue::Int(30));
        ctx.set_object_property(b"c", PR_PARENT, EvalValue::String(b"p".to_vec()));
        ctx.set_object_property(b"p", PR_TOP, EvalValue::Int(200));
        let p = parser(vec![func_entry(
            b"____r",
            0x24,
            vec![string(b"c"), int(15)],
        )]);
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(245));
    }

    #[test]
    fn to_screen_y_missing_component_errors() {
        let mut ctx = EvalContext::new();
        let p = parser(vec![func_entry(
            b"____r",
            0x24,
            vec![string(b"no_such"), int(0)],
        )]);
        assert!(matches!(
            evaluate(&p, &mut ctx),
            Err(EvalError::UnknownObjectProperty { .. })
        ));
    }

    #[test]
    fn to_screen_y_unknown_parent_resolves_to_primary_screen() {
        let mut ctx = EvalContext::new();
        ctx.register_object(b"c".to_vec());
        ctx.set_object_property(b"c", PR_TOP, EvalValue::Int(10));
        // resolve_object_parent follows the CrySirror object-tree rule:
        // an unknown/non-visual parent name resolves to the current primary screen.
        ctx.set_object_property(b"c", PR_PARENT, EvalValue::String(b"ghost".to_vec()));
        let p = parser(vec![func_entry(b"____r", 0x24, vec![string(b"c"), int(0)])]);
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(10));
    }

    #[test]
    fn to_screen_y_var_holds_component_name() {
        let mut ctx = EvalContext::new();
        ctx.register_object(b"c".to_vec());
        ctx.register_object(b"p".to_vec());
        ctx.set_object_property(b"c", PR_TOP, EvalValue::Int(30));
        ctx.set_object_property(b"c", PR_PARENT, EvalValue::String(b"p".to_vec()));
        ctx.set_object_property(b"p", PR_TOP, EvalValue::Int(200));
        ctx.set(b"comp_var".to_vec(), EvalValue::String(b"c".to_vec()));
        ctx.set(b"off_var".to_vec(), EvalValue::Int(7));

        let p = parser(vec![func_entry(
            b"____r",
            0x24,
            vec![var(b"comp_var"), int(5)],
        )]);
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(235));

        let p_rev = parser(vec![func_entry(
            b"____r",
            0x24,
            vec![int(5), var(b"comp_var")],
        )]);
        assert_eq!(evaluate(&p_rev, &mut ctx).unwrap(), EvalValue::Int(235));

        let p_both_var = parser(vec![func_entry(
            b"____r",
            0x24,
            vec![var(b"comp_var"), var(b"off_var")],
        )]);
        assert_eq!(
            evaluate(&p_both_var, &mut ctx).unwrap(),
            EvalValue::Int(237)
        );

        let p_temp = parser(vec![
            entry(OpeDataType::To as u8, b"____0", vec![string(b"c")]),
            func_entry(b"____r", 0x24, vec![var(b"____0"), int(0)]),
        ]);
        assert_eq!(evaluate(&p_temp, &mut ctx).unwrap(), EvalValue::Int(230));
    }

    #[test]
    fn to_screen_y_direct_component_name_str_and_reversed() {
        let mut ctx = EvalContext::new();
        ctx.register_object(b"c".to_vec());
        ctx.set_object_property(b"c", PR_TOP, EvalValue::Int(120));
        let p = parser(vec![func_entry(b"____r", 0x24, vec![int(5), string(b"c")])]);
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(125));
    }

    #[test]
    fn to_screen_y_missing_variable_errors_without_fallback() {
        let mut ctx = EvalContext::new();
        // 即使存在同名对象，未定义变量也不得静默退化为直接对象名
        ctx.register_object(b"missing_var".to_vec());
        ctx.set_object_property(b"missing_var", PR_TOP, EvalValue::Int(99));
        let p = parser(vec![func_entry(
            b"____r",
            0x24,
            vec![var(b"missing_var"), int(0)],
        )]);
        assert!(matches!(
            evaluate(&p, &mut ctx),
            Err(EvalError::UnknownVariable(name)) if name == b"missing_var"
        ));
    }

    #[test]
    fn to_screen_y_invalid_variable_content_errors() {
        let mut ctx = EvalContext::new();
        ctx.register_object(Vec::new());
        ctx.set(b"int_var".to_vec(), EvalValue::Int(42));
        ctx.set(b"bool_var".to_vec(), EvalValue::Bool(true));
        ctx.set(b"null_var".to_vec(), EvalValue::Null);
        ctx.set(b"empty_var".to_vec(), EvalValue::String(Vec::new()));
        ctx.set(
            b"ghost_var".to_vec(),
            EvalValue::String(b"ghost_obj".to_vec()),
        );

        for v in [b"int_var".as_slice(), b"bool_var", b"null_var"] {
            let p = parser(vec![func_entry(b"____r", 0x24, vec![var(v), int(0)])]);
            assert!(matches!(
                evaluate(&p, &mut ctx),
                Err(EvalError::TypeMismatch {
                    expected: "String",
                    ..
                })
            ));
        }

        let p_empty = parser(vec![func_entry(
            b"____r",
            0x24,
            vec![var(b"empty_var"), int(0)],
        )]);
        assert!(matches!(
            evaluate(&p_empty, &mut ctx),
            Err(EvalError::UnknownObjectProperty { object, property: PR_TOP }) if object.is_empty()
        ));

        let p_ghost = parser(vec![func_entry(
            b"____r",
            0x24,
            vec![var(b"ghost_var"), int(0)],
        )]);
        assert!(matches!(
            evaluate(&p_ghost, &mut ctx),
            Err(EvalError::UnknownObjectProperty { object, property: PR_TOP }) if object == b"ghost_obj"
        ));
    }

    #[test]
    fn to_screen_y_normal_root_kinds_succeed() {
        for parent_val in [None, Some(EvalValue::String(Vec::new()))] {
            let mut ctx = EvalContext::new();
            ctx.register_object(b"root".to_vec());
            ctx.set_object_property(b"root", PR_TOP, EvalValue::Int(77));
            if let Some(pv) = parent_val {
                ctx.set_object_property(b"root", PR_PARENT, pv);
            }
            let p = parser(vec![func_entry(
                b"____r",
                0x24,
                vec![string(b"root"), int(3)],
            )]);
            assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(80));
        }
    }

    #[test]
    fn to_screen_y_rejects_non_string_parent_property() {
        let mut ctx = EvalContext::new();
        ctx.register_object(b"root".to_vec());
        ctx.set_object_property(b"root", PR_TOP, EvalValue::Int(77));
        ctx.set_object_property(b"root", PR_PARENT, EvalValue::Null);
        let p = parser(vec![func_entry(
            b"____r",
            0x24,
            vec![string(b"root"), int(3)],
        )]);
        assert!(matches!(
            evaluate(&p, &mut ctx),
            Err(EvalError::InvalidParameterType(PR_PARENT))
        ));
    }

    #[test]
    fn to_screen_y_exact_max_parent_depth_succeeds() {
        let mut ctx = EvalContext::new();
        // Register every node before assigning parent links. Parent references
        // are resolved when PR_PARENT is set; forward references become roots.
        for i in 0..MAX_PARENT_DEPTH {
            let name = format!("n{i}").into_bytes();
            ctx.register_object(name.clone());
            ctx.set_object_property(&name, PR_TOP, EvalValue::Int(10));
        }
        for i in 0..MAX_PARENT_DEPTH - 1 {
            let name = format!("n{i}").into_bytes();
            let parent = format!("n{}", i + 1).into_bytes();
            ctx.set_object_property(&name, PR_PARENT, EvalValue::String(parent));
        }
        let p = parser(vec![func_entry(
            b"____r",
            0x24,
            vec![string(b"n0"), int(5)],
        )]);
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::Int((MAX_PARENT_DEPTH as i64) * 10 + 5)
        );
    }

    #[test]
    fn to_screen_y_exceeding_max_parent_depth_errors_without_partial_result() {
        let mut ctx = EvalContext::new();
        let count = MAX_PARENT_DEPTH + 1;
        for i in 0..count {
            let name = format!("n{i}").into_bytes();
            ctx.register_object(name.clone());
            ctx.set_object_property(&name, PR_TOP, EvalValue::Int(10));
        }
        for i in 0..count - 1 {
            let name = format!("n{i}").into_bytes();
            let parent = format!("n{}", i + 1).into_bytes();
            ctx.set_object_property(&name, PR_PARENT, EvalValue::String(parent));
        }
        let p = parser(vec![func_entry(
            b"____r",
            0x24,
            vec![string(b"n0"), int(0)],
        )]);
        let res = evaluate(&p, &mut ctx);
        assert!(
            matches!(
                res,
                Err(EvalError::ParentChainDepthExceeded { ref object, max_depth })
                    if object == b"n0" && max_depth == MAX_PARENT_DEPTH
            ),
            "must error instead of returning partial coordinate, got {res:?}"
        );
    }

    #[test]
    fn host_stub_returns_empty_string_for_missing_pr_parent_only_when_enabled() {
        struct StubReset(bool);
        impl Drop for StubReset {
            fn drop(&mut self) {
                set_host_stub(self.0);
                let _ = drain_missing_props();
            }
        }

        let ctx = EvalContext::new();
        // 正式 VM（HOST_STUB=false）下不返回默认值
        assert_eq!(ctx.get_object_property(b"missing_box", PR_PARENT), None);

        let _guard = StubReset(host_stub_enabled());
        set_host_stub(true);
        assert_eq!(
            ctx.get_object_property(b"missing_box", PR_PARENT),
            Some(&EvalValue::String(Vec::new()))
        );
    }

    #[test]
    fn to_screen_y_parent_cycle_errors() {
        let mut ctx = EvalContext::new();
        ctx.register_object(b"a".to_vec());
        ctx.register_object(b"b".to_vec());
        ctx.set_object_property(b"a", PR_TOP, EvalValue::Int(10));
        ctx.set_object_property(b"a", PR_PARENT, EvalValue::String(b"b".to_vec()));
        ctx.set_object_property(b"b", PR_TOP, EvalValue::Int(20));
        ctx.set_object_property(b"b", PR_PARENT, EvalValue::String(b"a".to_vec()));
        let p = parser(vec![func_entry(b"____r", 0x24, vec![string(b"a"), int(0)])]);
        assert!(matches!(
            evaluate(&p, &mut ctx),
            Err(EvalError::UnknownObjectProperty { object, property: PR_PARENT }) if object == b"a"
        ));
    }

    #[test]
    fn get_prop_width_height_come_from_host_image_sizes_when_unset() {
        let get = |obj: &[u8], prop: i32| {
            let p = parser(vec![OpeData {
                type_id: 11,
                name: b"____result".to_vec(),
                func: Some(FUNC_GET_PROP),
                operands: vec![string(obj), int(prop)],
            }]);
            p
        };
        // 用真实 CP932 路径
        let path = encoding_rs::SHIFT_JIS
            .encode("グラフィック\\インターフェース\\コマンド枠\\会話背景（ドラクエ風）2.gal")
            .0
            .into_owned();
        crate::memory_db::set_image_sizes(&[(path.clone(), 600, 150)]);

        let mut ctx = EvalContext::new();
        ctx.register_object(b"base".to_vec());
        // 脚本里的来源路径缺少最前面的目录：按尾部匹配
        let short = encoding_rs::SHIFT_JIS
            .encode("コマンド枠\\会話背景（ドラクエ風）2.gal")
            .0
            .into_owned();
        ctx.set_object_property(b"base", PR_SOURCE, EvalValue::String(short));
        assert_eq!(
            evaluate(&get(b"base", 5), &mut ctx).unwrap(),
            EvalValue::Int(600)
        );
        assert_eq!(
            evaluate(&get(b"base", 6), &mut ctx).unwrap(),
            EvalValue::Int(150)
        );

        // 显式非 0 的值优先；显式 0 仍视为未设置
        ctx.set_object_property(b"base", 5, EvalValue::Int(320));
        assert_eq!(
            evaluate(&get(b"base", 5), &mut ctx).unwrap(),
            EvalValue::Int(320)
        );
        ctx.set_object_property(b"base", 5, EvalValue::Int(0));
        assert_eq!(
            evaluate(&get(b"base", 5), &mut ctx).unwrap(),
            EvalValue::Int(600)
        );

        // 没有 PR_SOURCE 或宿主尺寸时，回退到上游缺省 Int(0)。
        ctx.register_object(b"plain".to_vec());
        assert_eq!(
            evaluate(&get(b"plain", 5), &mut ctx).unwrap(),
            EvalValue::Int(0)
        );
        crate::memory_db::set_image_sizes(&[]);
    }

    #[test]
    fn get_prop_returns_registered_object_property() {
        let p = parser(vec![OpeData {
            type_id: 11,
            name: b"____result".to_vec(),
            func: Some(FUNC_GET_PROP),
            operands: vec![string(b"sprite"), int(6)],
        }]);

        let mut ctx = EvalContext::new();
        ctx.register_object(b"sprite".to_vec());
        ctx.set_object_property(b"sprite", 6, EvalValue::Int(1280));

        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(1280));
    }

    #[test]
    fn get_prop_missing_property_uses_upstream_default() {
        let p = parser(vec![OpeData {
            type_id: 11,
            name: b"____result".to_vec(),
            func: Some(FUNC_GET_PROP),
            operands: vec![string(b"sprite"), int(6)],
        }]);

        let mut ctx = EvalContext::new();
        ctx.register_object(b"sprite".to_vec());

        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(0));
    }

    #[test]
    fn get_prop_uses_upstream_defaults_and_missing_object_empty_string() {
        let get = |object: &[u8], property: i32| {
            parser(vec![OpeData {
                type_id: 11,
                name: b"____result".to_vec(),
                func: Some(FUNC_GET_PROP),
                operands: vec![string(object), int(property)],
            }])
        };

        let mut ctx = EvalContext::new();
        ctx.register_object(b"defaults".to_vec());

        for (property, expected) in [
            (1, EvalValue::String(Vec::new())),   // PARENT
            (2, EvalValue::String(Vec::new())),   // SOURCE
            (11, EvalValue::Int(255)),            // ALPHA
            (15, EvalValue::String(Vec::new())),  // FONTNAME
            (42, EvalValue::Int(255)),            // BRIGHTNESS
            (47, EvalValue::Bool(true)),          // VISIBLE
            (50, EvalValue::String(Vec::new())),  // TEXT
            (151, EvalValue::String(Vec::new())), // TAG
            (172, EvalValue::Int(0)),             // last valid property
        ] {
            assert_eq!(
                evaluate(&get(b"defaults", property), &mut ctx).unwrap(),
                expected,
                "property index {property}"
            );
        }

        assert_eq!(
            evaluate(&get(b"not-created", 50), &mut ctx).unwrap(),
            EvalValue::String(Vec::new())
        );
    }

    #[test]
    fn get_prop_rejects_property_index_173() {
        let p = parser(vec![OpeData {
            type_id: 11,
            name: b"____result".to_vec(),
            func: Some(FUNC_GET_PROP),
            operands: vec![string(b"sprite"), int(173)],
        }]);

        let mut ctx = EvalContext::new();
        ctx.register_object(b"sprite".to_vec());

        assert!(matches!(
            evaluate(&p, &mut ctx),
            Err(EvalError::InvalidObjectPropertyId(173))
        ));
    }

    #[test]
    fn get_prop_rejects_property_id_outside_u8_range() {
        let p = parser(vec![OpeData {
            type_id: 11,
            name: b"____result".to_vec(),
            func: Some(FUNC_GET_PROP),
            operands: vec![string(b"sprite"), int(256)],
        }]);

        let mut ctx = EvalContext::new();
        ctx.register_object(b"sprite".to_vec());

        assert!(matches!(
            evaluate(&p, &mut ctx),
            Err(EvalError::InvalidObjectPropertyId(256))
        ));
    }

    #[test]
    fn deleting_object_also_deletes_its_properties() {
        let mut ctx = EvalContext::new();
        ctx.register_object(b"sprite".to_vec());
        ctx.set_object_property(b"sprite", 6, EvalValue::Int(1280));

        assert!(ctx.delete_object(b"sprite"));
        assert!(!ctx.object_exists(b"sprite"));
        assert_eq!(ctx.get_object_property(b"sprite", 6), None);
    }

    #[test]
    fn is_delimiter_returns_true_when_byte_is_in_delimiter_set() {
        let p = parser(vec![OpeData {
            type_id: 11,
            name: b"____arg".to_vec(),
            func: Some(FUNC_IS_DELIMITER),
            operands: vec![string(b"-?"), string(b"-abc"), int(1)],
        }]);
        let mut ctx = EvalContext::new();

        assert_eq!(evaluate_bool(&p, &mut ctx).unwrap(), true);

        let p = parser(vec![OpeData {
            type_id: 11,
            name: b"____arg".to_vec(),
            func: Some(FUNC_IS_DELIMITER),
            operands: vec![string(b"-"), string(b"-abc"), int(1), int(999)],
        }]);
        let mut ctx = EvalContext::new();
        assert_eq!(evaluate_bool(&p, &mut ctx).unwrap(), true);
    }

    #[test]
    fn is_delimiter_returns_false_when_byte_is_not_in_set() {
        let p = parser(vec![OpeData {
            type_id: 11,
            name: b"____arg".to_vec(),
            func: Some(FUNC_IS_DELIMITER),
            operands: vec![string(b"-?"), string(b"abc"), int(1)],
        }]);
        let mut ctx = EvalContext::new();

        assert_eq!(evaluate_bool(&p, &mut ctx).unwrap(), false);
    }

    #[test]
    fn is_delimiter_uses_one_based_byte_position() {
        let p = parser(vec![OpeData {
            type_id: 11,
            name: b"____arg".to_vec(),
            func: Some(FUNC_IS_DELIMITER),
            operands: vec![string(b"-"), string(b"a-b"), int(2)],
        }]);
        let mut ctx = EvalContext::new();

        assert_eq!(evaluate_bool(&p, &mut ctx).unwrap(), true);
    }

    #[test]
    fn is_delimiter_returns_false_for_invalid_positions() {
        for index in [0, -1, 4, 100] {
            let p = parser(vec![OpeData {
                type_id: 11,
                name: b"____arg".to_vec(),
                func: Some(FUNC_IS_DELIMITER),
                operands: vec![string(b"-"), string(b"a-b"), int(index)],
            }]);
            let mut ctx = EvalContext::new();

            assert_eq!(
                evaluate_bool(&p, &mut ctx).unwrap(),
                false,
                "unexpected result for index {index}"
            );
        }
    }

    #[test]
    fn is_delimiter_uses_cp932_raw_byte_indexing() {
        let japanese = "あ".as_bytes();
        assert_eq!(japanese.len(), 3);

        let p = parser(vec![OpeData {
            type_id: 11,
            name: b"____arg".to_vec(),
            func: Some(FUNC_IS_DELIMITER),
            operands: vec![string(&[japanese[1]]), string(japanese), int(2)],
        }]);
        let mut ctx = EvalContext::new();

        assert_eq!(evaluate_bool(&p, &mut ctx).unwrap(), true);
    }

    #[test]
    fn is_delimiter_rejects_wrong_argument_count() {
        let p = parser(vec![OpeData {
            type_id: 11,
            name: b"____arg".to_vec(),
            func: Some(FUNC_IS_DELIMITER),
            operands: vec![string(b"-"), string(b"-abc")],
        }]);
        let mut ctx = EvalContext::new();

        assert_eq!(
            evaluate(&p, &mut ctx).unwrap_err(),
            EvalError::InvalidFunctionArguments {
                function: FUNC_IS_DELIMITER,
                expected: "more arguments",
                actual: 2,
            }
        );
    }

    #[test]
    fn evaluates_constant_boolean() {
        let p = parser(vec![entry(1, b"____arg", vec![flag(1)])]);
        let mut ctx = EvalContext::new();
        assert_eq!(evaluate_bool(&p, &mut ctx).unwrap(), true);
    }

    #[test]
    fn evaluates_temporary_variable_chain() {
        let p = parser(vec![
            entry(1, b"____a", vec![int(10)]),
            entry(2, b"____b", vec![var(b"____a"), int(5)]),
            entry(1, b"____arg", vec![var(b"____b")]),
        ]);
        let mut ctx = EvalContext::new();
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(15));
    }

    #[test]
    fn reads_game_variable_from_context() {
        let p = parser(vec![entry(1, b"____arg", vec![var(b"score")])]);
        let mut ctx = EvalContext::new();
        ctx.set(b"score".to_vec(), EvalValue::Int(42));
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(42));
    }

    #[test]
    fn evaluates_numeric_comparison() {
        let p = parser(vec![entry(13, b"____arg", vec![int(9), int(4)])]);
        let mut ctx = EvalContext::new();
        assert_eq!(evaluate_bool(&p, &mut ctx).unwrap(), true);
    }

    #[test]
    fn evaluates_boolean_and() {
        let p = parser(vec![entry(8, b"____arg", vec![flag(1), flag(0)])]);
        let mut ctx = EvalContext::new();
        assert_eq!(evaluate_bool(&p, &mut ctx).unwrap(), false);
    }

    #[test]
    fn concatenates_cp932_bytes() {
        let p = parser(vec![entry(
            19,
            b"____arg",
            vec![string(b"abc"), string(b"def")],
        )]);
        let mut ctx = EvalContext::new();
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(b"abcdef".to_vec())
        );
    }

    #[test]
    fn evaluates_array_access() {
        let p = parser(vec![
            entry(10, b"____element", vec![var(b"items"), int(1)]),
            entry(1, b"____arg", vec![var(b"____element")]),
        ]);
        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![EvalValue::Int(7), EvalValue::Int(19)]),
        );
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(19));
    }

    #[test]
    fn stub_array_oob_is_logged_and_errors_without_stub() {
        let build = |idx: i32| {
            parser(vec![
                entry(10, b"____element", vec![var(b"items"), int(idx)]),
                entry(1, b"____arg", vec![var(b"____element")]),
            ])
        };
        let mut ctx = EvalContext::new();
        ctx.set(b"items".to_vec(), EvalValue::Array(vec![EvalValue::Int(7)]));
        ctx.set(b"scalar".to_vec(), EvalValue::Int(3));

        set_host_stub(false);
        drain_stub_array_oob();
        assert!(matches!(
            evaluate(&build(5), &mut ctx),
            Err(EvalError::IndexOutOfRange { .. })
        ));
        assert!(drain_stub_array_oob().is_empty());

        set_host_stub(true);
        assert_eq!(evaluate(&build(5), &mut ctx).unwrap(), EvalValue::Int(0));
        assert_eq!(evaluate(&build(0), &mut ctx).unwrap(), EvalValue::Int(7));
        let p = parser(vec![
            entry(10, b"____element", vec![var(b"scalar"), int(0)]),
            entry(1, b"____arg", vec![var(b"____element")]),
        ]);
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(0));
        set_host_stub(false);
        assert_eq!(
            drain_stub_array_oob(),
            vec![("array", 5, 1), ("not-indexable", 0, 0)]
        );
    }

    #[test]
    fn assigns_array_element_through_dimto_proxy() {
        let p = parser(vec![
            entry(10, b"____d_0", vec![var(b"items"), int(1)]),
            entry(1, b"____d_0", vec![var(b"source")]),
        ]);

        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![EvalValue::Int(7), EvalValue::Int(19)]),
        );
        ctx.set(b"source".to_vec(), EvalValue::Int(42));

        evaluate(&p, &mut ctx).unwrap();

        assert_eq!(
            ctx.get(b"items"),
            Some(&EvalValue::Array(vec![
                EvalValue::Int(7),
                EvalValue::Int(42),
            ]))
        );
    }

    #[test]
    fn reads_right_value_then_writes_through_distinct_dimto_proxies() {
        let p = parser(vec![
            // Right-hand side: @ParamStr[1].
            entry(10, b"____d_0", vec![var(b"params"), int(1)]),
            // Left-hand side: items[0].
            entry(10, b"____d_1", vec![var(b"items"), int(0)]),
            // Assign the right-hand value through the left-hand proxy.
            entry(1, b"____d_1", vec![var(b"____d_0")]),
        ]);

        let mut ctx = EvalContext::new();
        ctx.set(
            b"params".to_vec(),
            EvalValue::Array(vec![EvalValue::Int(5), EvalValue::Int(88)]),
        );
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![EvalValue::Int(0), EvalValue::Int(1)]),
        );

        evaluate(&p, &mut ctx).unwrap();

        assert_eq!(
            ctx.get(b"items"),
            Some(&EvalValue::Array(vec![
                EvalValue::Int(88),
                EvalValue::Int(1),
            ]))
        );
    }

    #[test]
    fn writes_nested_array_element_through_dimto_proxy() {
        let p = parser(vec![
            entry(10, b"____d_0", vec![var(b"matrix"), int(1), int(0)]),
            entry(1, b"____d_0", vec![int(77)]),
        ]);

        let mut ctx = EvalContext::new();
        ctx.set(
            b"matrix".to_vec(),
            EvalValue::Array(vec![
                EvalValue::Array(vec![EvalValue::Int(1)]),
                EvalValue::Array(vec![EvalValue::Int(2)]),
            ]),
        );

        evaluate(&p, &mut ctx).unwrap();

        assert_eq!(
            ctx.get(b"matrix"),
            Some(&EvalValue::Array(vec![
                EvalValue::Array(vec![EvalValue::Int(1)]),
                EvalValue::Array(vec![EvalValue::Int(77)]),
            ]))
        );
    }

    #[test]
    fn dimto_references_do_not_leak_between_calc_evaluations() {
        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![EvalValue::Int(10)]),
        );

        let mut evaluator = LiveEvaluator::new(&mut ctx);

        let first = parser(vec![entry(10, b"____d_0", vec![var(b"items"), int(0)])]);
        evaluator.evaluate(&first).unwrap();

        let second = parser(vec![entry(1, b"____d_0", vec![int(99)])]);

        // The old proxy must have been cleared. This is now an ordinary
        // temporary assignment, not a write to items[0].
        evaluator.evaluate(&second).unwrap();

        assert_eq!(
            evaluator.context.get(b"items"),
            Some(&EvalValue::Array(vec![EvalValue::Int(10)]))
        );
    }

    #[test]
    fn add_array_appends_temporary_value() {
        let p = parser(vec![
            entry(1, b"____0", vec![string(b"alpha")]),
            function_entry(b"____1", FUNC_ADD_ARRAY, vec![var(b"items"), var(b"____0")]),
        ]);

        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![EvalValue::String(b"before".to_vec())]),
        );

        evaluate(&p, &mut ctx).unwrap();

        assert_eq!(
            ctx.get(b"items"),
            Some(&EvalValue::Array(vec![
                EvalValue::String(b"before".to_vec()),
                EvalValue::String(b"alpha".to_vec()),
            ]))
        );
    }

    #[test]
    fn add_array_preserves_mixed_element_types() {
        let p = parser(vec![function_entry(
            b"____0",
            FUNC_ADD_ARRAY,
            vec![var(b"items"), int(42)],
        )]);

        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![EvalValue::String(b"text".to_vec())]),
        );

        evaluate(&p, &mut ctx).unwrap();

        assert_eq!(
            ctx.get(b"items"),
            Some(&EvalValue::Array(vec![
                EvalValue::String(b"text".to_vec()),
                EvalValue::Int(42),
            ]))
        );
    }

    #[test]
    fn add_array_initializes_missing_target() {
        let p = parser(vec![function_entry(
            b"____0",
            FUNC_ADD_ARRAY,
            vec![var(b"items"), string(b"first")],
        )]);

        let mut ctx = EvalContext::new();
        evaluate(&p, &mut ctx).unwrap();

        assert_eq!(
            ctx.get(b"items"),
            Some(&EvalValue::Array(vec![EvalValue::String(
                b"first".to_vec()
            ),]))
        );
    }

    #[test]
    fn add_array_converts_scalar_target_to_singleton_array() {
        let p = parser(vec![function_entry(
            b"____0",
            FUNC_ADD_ARRAY,
            vec![var(b"items"), int(42)],
        )]);

        let mut ctx = EvalContext::new();
        ctx.set(b"items".to_vec(), EvalValue::Int(7));

        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(2));
        assert_eq!(
            ctx.get(b"items"),
            Some(&EvalValue::Array(vec![
                EvalValue::Int(7),
                EvalValue::Int(42),
            ]))
        );
    }

    #[test]
    fn add_array_without_second_argument_preserves_array_and_returns_length() {
        let p = parser(vec![function_entry(
            b"____0",
            FUNC_ADD_ARRAY,
            vec![var(b"items")],
        )]);

        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![EvalValue::Int(7), EvalValue::Int(8)]),
        );

        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(2));
        assert_eq!(
            ctx.get(b"items"),
            Some(&EvalValue::Array(vec![
                EvalValue::Int(7),
                EvalValue::Int(8)
            ]))
        );
    }

    #[test]
    fn add_array_matches_crysirror_fallback_flattening_and_return_count() {
        let mut ctx = EvalContext::new();
        ctx.set(b"items".to_vec(), EvalValue::String(b"seed".to_vec()));
        ctx.set(
            b"more".to_vec(),
            EvalValue::Array(vec![EvalValue::Int(7), EvalValue::String(b"tail".to_vec())]),
        );

        let p = parser(vec![function_entry(
            b"count",
            FUNC_ADD_ARRAY,
            vec![var(b"items"), var(b"more"), int(999)],
        )]);

        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(3));
        assert_eq!(
            ctx.get(b"items"),
            Some(&EvalValue::Array(vec![
                EvalValue::String(b"seed".to_vec()),
                EvalValue::Int(7),
                EvalValue::String(b"tail".to_vec()),
            ]))
        );
        assert_eq!(ctx.get(b"count"), Some(&EvalValue::Int(3)));

        // An unreadable first VAR becomes an empty string, then is written back.
        let p = parser(vec![function_entry(
            b"____0",
            FUNC_ADD_ARRAY,
            vec![var(b"not_initialized"), int(9)],
        )]);
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(1));
        assert_eq!(
            ctx.get(b"not_initialized"),
            Some(&EvalValue::Array(vec![EvalValue::Int(9)]))
        );

        // An unreadable second VAR becomes an empty string and is appended.
        ctx.set(b"empty_items".to_vec(), EvalValue::Array(Vec::new()));
        let p = parser(vec![function_entry(
            b"____0",
            FUNC_ADD_ARRAY,
            vec![var(b"empty_items"), var(b"missing_source")],
        )]);
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(1));
        assert_eq!(
            ctx.get(b"empty_items"),
            Some(&EvalValue::Array(vec![EvalValue::String(Vec::new())]))
        );

        // An empty source string converts to an empty array.
        ctx.set(b"empty_string".to_vec(), EvalValue::String(Vec::new()));
        let p = parser(vec![function_entry(
            b"____0",
            FUNC_ADD_ARRAY,
            vec![var(b"empty_string")],
        )]);
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(0));
        assert_eq!(
            ctx.get(b"empty_string"),
            Some(&EvalValue::Array(Vec::new()))
        );
    }

    #[test]
    fn add_array_coerces_array_elements_to_declared_target_type() {
        let mut int_ctx = EvalContext::new();
        int_ctx.declare_type(b"items", 1);
        int_ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![
                EvalValue::String(b"7".to_vec()),
                EvalValue::Float(3.8),
            ]),
        );

        let p = parser(vec![function_entry(
            b"____0",
            FUNC_ADD_ARRAY,
            vec![var(b"items"), flag(1)],
        )]);
        assert_eq!(evaluate(&p, &mut int_ctx).unwrap(), EvalValue::Int(3));
        assert_eq!(
            int_ctx.get(b"items"),
            Some(&EvalValue::Array(vec![
                EvalValue::Int(7),
                EvalValue::Int(3),
                EvalValue::Int(1),
            ]))
        );

        let mut str_ctx = EvalContext::new();
        str_ctx.declare_type(b"items", 4);
        str_ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![EvalValue::Int(42), EvalValue::Bool(true)]),
        );

        let p = parser(vec![function_entry(
            b"____0",
            FUNC_ADD_ARRAY,
            vec![var(b"items"), int(9)],
        )]);
        assert_eq!(evaluate(&p, &mut str_ctx).unwrap(), EvalValue::Int(3));
        assert_eq!(
            str_ctx.get(b"items"),
            Some(&EvalValue::Array(vec![
                EvalValue::String(b"42".to_vec()),
                EvalValue::String(b"TRUE".to_vec()),
                EvalValue::String(b"9".to_vec()),
            ]))
        );
    }

    fn set_array_creates_one_dimensional_array() {
        let p = parser(vec![function_entry(
            b"____0",
            FUNC_SET_ARRAY,
            vec![var(b"items"), int(3)],
        )]);

        let mut ctx = EvalContext::new();
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Null);
        assert_eq!(
            ctx.get(b"items"),
            Some(&EvalValue::Array(vec![
                EvalValue::Null,
                EvalValue::Null,
                EvalValue::Null,
            ]))
        );
    }

    #[test]
    fn set_array_preserves_existing_elements_when_resizing() {
        let p = parser(vec![function_entry(
            b"____0",
            FUNC_SET_ARRAY,
            vec![var(b"items"), int(3)],
        )]);

        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![EvalValue::Int(10), EvalValue::Int(20)]),
        );

        evaluate(&p, &mut ctx).unwrap();

        assert_eq!(
            ctx.get(b"items"),
            Some(&EvalValue::Array(vec![
                EvalValue::Int(10),
                EvalValue::Int(20),
                EvalValue::Null,
            ]))
        );
    }

    #[test]
    fn set_array_truncates_when_shrinking() {
        let p = parser(vec![function_entry(
            b"____0",
            FUNC_SET_ARRAY,
            vec![var(b"items"), int(2)],
        )]);

        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![
                EvalValue::Int(10),
                EvalValue::Int(20),
                EvalValue::Int(30),
            ]),
        );

        evaluate(&p, &mut ctx).unwrap();

        assert_eq!(
            ctx.get(b"items"),
            Some(&EvalValue::Array(vec![
                EvalValue::Int(10),
                EvalValue::Int(20),
            ]))
        );
    }

    #[test]
    fn set_array_growing_keeps_existing_elements() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_SET_ARRAY,
            vec![var(b"flags"), int(9)],
        )]);
        let mut ctx = EvalContext::new();
        let old: Vec<EvalValue> = (1..=8i64).map(EvalValue::Int).collect();
        ctx.set(b"flags".to_vec(), EvalValue::Array(old.clone()));
        evaluate(&p, &mut ctx).unwrap();
        let Some(EvalValue::Array(now)) = ctx.get(b"flags") else {
            panic!("flags should still be an array");
        };
        assert_eq!(now.len(), 9);
        assert_eq!(&now[..8], &old[..]);
    }

    #[test]
    fn set_array_creates_nested_dimensions() {
        let p = parser(vec![function_entry(
            b"____0",
            FUNC_SET_ARRAY,
            vec![var(b"matrix"), int(2), int(3)],
        )]);

        let mut ctx = EvalContext::new();
        evaluate(&p, &mut ctx).unwrap();

        assert_eq!(
            ctx.get(b"matrix"),
            Some(&EvalValue::Array(vec![
                EvalValue::Array(vec![EvalValue::Null, EvalValue::Null, EvalValue::Null,]),
                EvalValue::Array(vec![EvalValue::Null, EvalValue::Null, EvalValue::Null,]),
            ]))
        );
    }

    #[test]
    fn set_array_rejects_negative_dimension() {
        let p = parser(vec![function_entry(
            b"____0",
            FUNC_SET_ARRAY,
            vec![var(b"items"), int(-1)],
        )]);

        let mut ctx = EvalContext::new();
        assert!(evaluate(&p, &mut ctx).is_err());
    }

    #[test]
    fn supports_get_array_size() {
        let p = parser(vec![OpeData {
            type_id: 11,
            name: b"____arg".to_vec(),
            func: Some(FUNC_GET_ARRAY_SIZE),
            operands: vec![var(b"items")],
        }]);
        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![EvalValue::Int(1), EvalValue::Int(2)]),
        );
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(2));
    }

    #[test]
    fn get_array_size_returns_outer_length_like_crysirror() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_GET_ARRAY_SIZE,
            vec![var(b"items")],
        )]);
        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![
                EvalValue::Array(vec![
                    EvalValue::Int(1),
                    EvalValue::Int(2),
                    EvalValue::Int(3),
                ]),
                EvalValue::Array(vec![
                    EvalValue::Int(4),
                    EvalValue::Int(5),
                    EvalValue::Int(6),
                ]),
            ]),
        );

        // CrySirror：只返回最外层长度（旧实现返回各维乘积 6）。
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(2));
    }

    #[test]
    fn get_array_size_ignores_extra_dimension_argument() {
        // CrySirror 忽略第 2 个参数；语料里 66 处调用全是单参数。
        for (dimension, expected) in [(0, 2), (1, 2)] {
            let p = parser(vec![function_entry(
                b"____arg",
                FUNC_GET_ARRAY_SIZE,
                vec![var(b"items"), int(dimension)],
            )]);
            let mut ctx = EvalContext::new();
            ctx.set(
                b"items".to_vec(),
                EvalValue::Array(vec![
                    EvalValue::Array(vec![
                        EvalValue::Int(1),
                        EvalValue::Int(2),
                        EvalValue::Int(3),
                    ]),
                    EvalValue::Array(vec![
                        EvalValue::Int(4),
                        EvalValue::Int(5),
                        EvalValue::Int(6),
                    ]),
                ]),
            );

            assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(expected));
        }
    }

    #[test]
    fn get_array_size_ignores_negative_dimension_argument() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_GET_ARRAY_SIZE,
            vec![var(b"items"), int(-1)],
        )]);
        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![EvalValue::Int(1), EvalValue::Int(2)]),
        );

        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(2));
    }

    #[test]
    fn get_array_size_ignores_dimension_outside_array_rank() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_GET_ARRAY_SIZE,
            vec![var(b"items"), int(2)],
        )]);
        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![
                EvalValue::Array(vec![EvalValue::Int(1), EvalValue::Int(2)]),
                EvalValue::Array(vec![EvalValue::Int(3), EvalValue::Int(4)]),
            ]),
        );

        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(2));
    }

    fn function_entry(name: &[u8], function: u8, operands: Vec<Param>) -> OpeData {
        OpeData {
            type_id: 11,
            name: name.to_vec(),
            func: Some(function),
            operands,
        }
    }

    #[test]
    fn set_check_and_get_check_roundtrip_through_evaluator() {
        crate::host_ui::reset();

        let mut ctx = EvalContext::new();
        ctx.register_object(b"menu_a".to_vec());
        ctx.set_menu_kind(b"menu_a", Some(crate::menu_items::MenuKind::Text));
        ctx.set_object_property(
            b"menu_a",
            PR_TEXT,
            EvalValue::String(b"item_a\r\nitem_b".to_vec()),
        );
        ctx.set(b"menu_name".to_vec(), EvalValue::String(b"menu_a".to_vec()));
        ctx.set(b"item_index".to_vec(), EvalValue::Int(0));
        ctx.set(b"checked".to_vec(), EvalValue::Bool(true));

        let set = parser(vec![function_entry(
            b"____result",
            0x19,
            vec![var(b"menu_name"), var(b"item_index"), var(b"checked")],
        )]);
        assert_eq!(evaluate(&set, &mut ctx).unwrap(), EvalValue::Bool(true));

        let get = parser(vec![function_entry(
            b"____result",
            0x18,
            vec![var(b"menu_name"), string(b"item_a")],
        )]);
        assert_eq!(evaluate(&get, &mut ctx).unwrap(), EvalValue::Bool(true));

        // Check state is independent from the Selected state queried by 0x92.
        let selected = parser(vec![function_entry(
            b"____result",
            0x92,
            vec![var(b"menu_name"), string(b"item_a")],
        )]);
        assert_eq!(evaluate(&selected, &mut ctx).unwrap(), EvalValue::Int(0));

        let unset = parser(vec![function_entry(
            b"____result",
            0x18,
            vec![var(b"menu_name"), string(b"missing")],
        )]);
        assert_eq!(evaluate(&unset, &mut ctx).unwrap(), EvalValue::Bool(false));

        crate::host_ui::reset();
    }

    #[test]
    fn get_check_and_set_check_reject_wrong_arity() {
        crate::host_ui::reset();
        let mut ctx = EvalContext::new();
        ctx.register_object(b"menu_a".to_vec());
        ctx.set_menu_kind(b"menu_a", Some(crate::menu_items::MenuKind::Text));
        ctx.set_object_property(b"menu_a", PR_TEXT, EvalValue::String(b"item_a".to_vec()));

        let get_missing_item = parser(vec![function_entry(
            b"____result",
            0x18,
            vec![string(b"menu_a")],
        )]);
        let set_missing_flag = parser(vec![function_entry(
            b"____result",
            0x19,
            vec![string(b"menu_a"), string(b"item_a")],
        )]);
        assert!(evaluate(&get_missing_item, &mut ctx).is_err());
        assert!(evaluate(&set_missing_flag, &mut ctx).is_err());

        crate::host_ui::reset();
    }

    #[test]
    fn get_selected_reads_menu_item_state_through_evaluator() {
        crate::host_ui::reset();

        let mut ctx = EvalContext::new();
        ctx.set(b"menu_name".to_vec(), EvalValue::String(b"menu_a".to_vec()));
        ctx.set(b"item_name".to_vec(), EvalValue::String(b"item_a".to_vec()));
        ctx.set(
            b"other_item".to_vec(),
            EvalValue::String(b"item_b".to_vec()),
        );

        crate::host_ui::set_selected(b"menu_a", b"item_a", true);
        crate::host_ui::set_selected(b"menu_a", b"item_b", false);

        let selected = parser(vec![function_entry(
            b"____result",
            0x92,
            vec![var(b"menu_name"), var(b"item_name")],
        )]);

        let not_selected = parser(vec![function_entry(
            b"____result",
            0x92,
            vec![var(b"menu_name"), var(b"other_item")],
        )]);

        assert_eq!(evaluate(&selected, &mut ctx).unwrap(), EvalValue::Int(1));
        assert_eq!(
            evaluate(&not_selected, &mut ctx).unwrap(),
            EvalValue::Int(0)
        );

        crate::host_ui::reset();
    }

    #[test]
    fn get_selected_rejects_unknown_menu_or_item_variable() {
        crate::host_ui::reset();

        let mut ctx = EvalContext::new();
        ctx.set(b"menu_name".to_vec(), EvalValue::String(b"menu_a".to_vec()));

        let p = parser(vec![function_entry(
            b"____result",
            0x92,
            vec![var(b"menu_name"), var(b"missing_item")],
        )]);

        assert!(evaluate(&p, &mut ctx).is_err());

        crate::host_ui::reset();
    }

    #[test]
    fn get_selected_rejects_wrong_arity() {
        crate::host_ui::reset();

        let mut ctx = EvalContext::new();
        let p = parser(vec![function_entry(b"____result", 0x92, vec![])]);

        assert!(evaluate(&p, &mut ctx).is_err());

        crate::host_ui::reset();
    }

    #[test]
    fn set_prop_function_stores_flag_without_coercion() {
        let mut ctx = EvalContext::new();
        ctx.register_object(b"target".to_vec());
        ctx.set(b"obj_name".to_vec(), EvalValue::String(b"target".to_vec()));

        let p = parser(vec![function_entry(
            b"____result",
            FUNC_SET_PROP,
            vec![var(b"obj_name"), int(27), flag(1)],
        )]);

        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Null);
        assert_eq!(
            ctx.get_object_property(b"target", 27),
            Some(&EvalValue::Bool(true))
        );
    }

    #[test]
    fn set_prop_function_stores_variable_value_without_coercion() {
        let mut ctx = EvalContext::new();
        ctx.register_object(b"target".to_vec());
        ctx.set(b"obj_name".to_vec(), EvalValue::String(b"target".to_vec()));
        ctx.set(
            b"value".to_vec(),
            EvalValue::String(vec![0x83, 0x65, 0x83, 0x58]),
        );

        let p = parser(vec![function_entry(
            b"____result",
            FUNC_SET_PROP,
            vec![var(b"obj_name"), int(12), var(b"value")],
        )]);

        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Null);
        assert_eq!(
            ctx.get_object_property(b"target", 12),
            Some(&EvalValue::String(vec![0x83, 0x65, 0x83, 0x58]))
        );
    }

    #[test]
    fn set_prop_function_rejects_missing_object() {
        let mut ctx = EvalContext::new();
        ctx.set(b"obj_name".to_vec(), EvalValue::String(b"missing".to_vec()));

        let p = parser(vec![function_entry(
            b"____result",
            FUNC_SET_PROP,
            vec![var(b"obj_name"), int(27), flag(1)],
        )]);

        assert!(matches!(
            evaluate(&p, &mut ctx),
            Err(EvalError::UnknownObject(name)) if name == b"missing"
        ));
    }

    #[test]
    fn set_prop_function_rejects_property_id_outside_u8() {
        let mut ctx = EvalContext::new();
        ctx.register_object(b"target".to_vec());
        ctx.set(b"obj_name".to_vec(), EvalValue::String(b"target".to_vec()));

        let p = parser(vec![function_entry(
            b"____result",
            FUNC_SET_PROP,
            vec![var(b"obj_name"), int(256), flag(1)],
        )]);

        assert!(matches!(
            evaluate(&p, &mut ctx),
            Err(EvalError::InvalidObjectPropertyId(256))
        ));
    }

    #[test]
    fn add_delimiter_appends_to_nonempty_string() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_ADD_DELIMITER,
            vec![string(b"+"), string(b"text")],
        )]);

        let mut ctx = EvalContext::new();
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(b"text+".to_vec())
        );
    }

    #[test]
    fn add_delimiter_does_not_duplicate_existing_delimiter() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_ADD_DELIMITER,
            vec![string(b"+"), string(b"text+")],
        )]);

        let mut ctx = EvalContext::new();
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(b"text+".to_vec())
        );
    }

    #[test]
    fn add_delimiter_appends_when_source_does_not_end_with_delimiter() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_ADD_DELIMITER,
            vec![string(b"+"), string(b"text++tail")],
        )]);

        let mut ctx = EvalContext::new();
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(b"text++tail+".to_vec())
        );
    }

    #[test]
    fn add_delimiter_leaves_empty_string_unchanged() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_ADD_DELIMITER,
            vec![string(b"+"), string(b"")],
        )]);

        let mut ctx = EvalContext::new();
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(Vec::new())
        );
    }

    #[test]
    fn add_delimiter_uses_temporary_delimiter() {
        let p = parser(vec![
            entry(1, b"____0", vec![string(b",")]),
            function_entry(
                b"____1",
                FUNC_ADD_DELIMITER,
                vec![var(b"____0"), var(b"_tmpid")],
            ),
        ]);

        let mut ctx = EvalContext::new();
        ctx.set(b"_tmpid".to_vec(), EvalValue::String(b"item".to_vec()));

        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(b"item,".to_vec())
        );
    }

    #[test]
    fn add_delimiter_preserves_cp932_bytes() {
        let delimiter = vec![0x81, 0x5b];
        let source = vec![0x93, 0xfa, 0x96, 0x7b];

        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_ADD_DELIMITER,
            vec![string(&delimiter), string(&source)],
        )]);

        let mut expected = source.clone();
        expected.extend_from_slice(&delimiter);

        let mut ctx = EvalContext::new();
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::String(expected));
    }

    #[test]
    fn add_delimiter_rejects_wrong_argument_count() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_ADD_DELIMITER,
            vec![string(b"+")],
        )]);

        let mut ctx = EvalContext::new();
        assert!(matches!(
            evaluate(&p, &mut ctx),
            Err(EvalError::InvalidFunctionArguments {
                function: FUNC_ADD_DELIMITER,
                actual: 1,
                ..
            })
        ));
    }

    #[test]
    fn add_delimiter_converts_non_string_arguments_like_as_str() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_ADD_DELIMITER,
            vec![int(1), string(b"text"), string(b"ignored")],
        )]);

        let mut ctx = EvalContext::new();
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(b"text1".to_vec())
        );
    }

    #[test]
    fn pure_functions_match_crysirror_semantics_table_2() {
        // 日期时间（Delphi 纪元 1899-12-30）、浮点、Delete/JDelete。期望值来自 CrySirror expr.rs::call。
        let st = |b: &[u8]| EvalValue::String(b.to_vec());
        let fv = |v: f64| vec![(&b"f"[..], EvalValue::Float(v))];
        let mut bad: Vec<String> = Vec::new();
        let mut check = |label: &str,
                         id: u8,
                         vars: Vec<(&[u8], EvalValue)>,
                         ops: Vec<Param>,
                         expected: EvalValue| {
            let p = parser(vec![function_entry(b"____arg", id, ops)]);
            let mut ctx = EvalContext::new();
            for (name, value) in vars {
                ctx.set(name.to_vec(), value);
            }
            match evaluate(&p, &mut ctx) {
                Ok(got) if got == expected => {}
                Ok(got) => bad.push(format!("{label}: got {got:?}, want {expected:?}")),
                Err(error) => bad.push(format!("{label}: error {error:?}, want {expected:?}")),
            }
        };

        // EncodeDate 0x33 / EncodeTime 0x34
        check(
            "EncodeDate(1899,12,30)",
            0x33,
            vec![],
            vec![int(1899), int(12), int(30)],
            EvalValue::Float(0.0),
        );
        check(
            "EncodeDate(2000,1,1)",
            0x33,
            vec![],
            vec![int(2000), int(1), int(1)],
            EvalValue::Float(36526.0),
        );
        check(
            "EncodeTime(12,0,0)",
            0x34,
            vec![],
            vec![int(12), int(0), int(0)],
            EvalValue::Float(0.5),
        );
        check(
            "EncodeTime(6,0,0)",
            0x34,
            vec![],
            vec![int(6), int(0), int(0)],
            EvalValue::Float(0.25),
        );

        // GetYear..GetSec 0x37..0x3C
        check(
            "GetYear(36526)",
            0x37,
            fv(36526.0),
            vec![var(b"f")],
            EvalValue::Int(2000),
        );
        check(
            "GetMonth(36526)",
            0x38,
            fv(36526.0),
            vec![var(b"f")],
            EvalValue::Int(1),
        );
        check(
            "GetDay(36526)",
            0x39,
            fv(36526.0),
            vec![var(b"f")],
            EvalValue::Int(1),
        );
        check(
            "GetYear(0)",
            0x37,
            fv(0.0),
            vec![var(b"f")],
            EvalValue::Int(1899),
        );
        check(
            "GetMonth(0)",
            0x38,
            fv(0.0),
            vec![var(b"f")],
            EvalValue::Int(12),
        );
        check(
            "GetDay(0)",
            0x39,
            fv(0.0),
            vec![var(b"f")],
            EvalValue::Int(30),
        );
        let t = 36526.0 + 5445.0 / 86400.0; // 01:30:45
        check(
            "GetHour(01:30:45)",
            0x3A,
            fv(t),
            vec![var(b"f")],
            EvalValue::Int(1),
        );
        check(
            "GetMin(01:30:45)",
            0x3B,
            fv(t),
            vec![var(b"f")],
            EvalValue::Int(30),
        );
        check(
            "GetSec(01:30:45)",
            0x3C,
            fv(t),
            vec![var(b"f")],
            EvalValue::Int(45),
        );
        check(
            "GetHour(36526.5)",
            0x3A,
            fv(36526.5),
            vec![var(b"f")],
            EvalValue::Int(12),
        );

        // GetWeek 0x3D（周日=1）/ GetWeekStr 0x3E / GetWeekJStr 0x3F：2000-01-01 是周六
        check(
            "GetWeek(2000-01-01)",
            0x3D,
            fv(36526.0),
            vec![var(b"f")],
            EvalValue::Int(7),
        );
        check(
            "GetWeekStr(2000-01-01)",
            0x3E,
            fv(36526.0),
            vec![var(b"f")],
            st(b"Saturday"),
        );
        check(
            "GetWeekJStr(2000-01-01)",
            0x3F,
            fv(36526.0),
            vec![var(b"f")],
            st(b"\x93\x79"),
        );

        // Float 0x26 / Fabs 0x31 / Fmin 0x80 / Fmax 0x81
        check(
            "Float(3)",
            0x26,
            vec![],
            vec![int(3)],
            EvalValue::Float(3.0),
        );
        check(
            "Fabs(-2.5)",
            0x31,
            fv(-2.5),
            vec![var(b"f")],
            EvalValue::Float(2.5),
        );
        check(
            "Fmin(1.5,2.5)",
            0x80,
            vec![
                (&b"a"[..], EvalValue::Float(1.5)),
                (&b"b"[..], EvalValue::Float(2.5)),
            ],
            vec![var(b"a"), var(b"b")],
            EvalValue::Float(1.5),
        );
        check(
            "Fmax(1.5,2.5)",
            0x81,
            vec![
                (&b"a"[..], EvalValue::Float(1.5)),
                (&b"b"[..], EvalValue::Float(2.5)),
            ],
            vec![var(b"a"), var(b"b")],
            EvalValue::Float(2.5),
        );

        // Delete 0x09 / JDelete 0x0A：返回新字符串，并写回第 1 个参数（变量）；起始 <1、越界、个数 <=0 都不改
        let sv = |b: &[u8]| vec![(&b"s"[..], EvalValue::String(b.to_vec()))];
        check(
            "Delete(abcdef,2,3)",
            0x09,
            sv(b"abcdef"),
            vec![var(b"s"), int(2), int(3)],
            st(b"aef"),
        );
        check(
            "Delete(abcdef,5,99)",
            0x09,
            sv(b"abcdef"),
            vec![var(b"s"), int(5), int(99)],
            st(b"abcd"),
        );
        check(
            "Delete(abcdef,0,2)",
            0x09,
            sv(b"abcdef"),
            vec![var(b"s"), int(0), int(2)],
            st(b"abcdef"),
        );
        check(
            "Delete(abcdef,7,2)",
            0x09,
            sv(b"abcdef"),
            vec![var(b"s"), int(7), int(2)],
            st(b"abcdef"),
        );
        check(
            "Delete(abcdef,2,0)",
            0x09,
            sv(b"abcdef"),
            vec![var(b"s"), int(2), int(0)],
            st(b"abcdef"),
        );
        check(
            "JDelete(あaい,2,1)",
            0x0A,
            sv(b"\x82\xa0a\x82\xa2"),
            vec![var(b"s"), int(2), int(1)],
            st(b"\x82\xa0\x82\xa2"),
        );
        check(
            "JDelete(あaい,1,2)",
            0x0A,
            sv(b"\x82\xa0a\x82\xa2"),
            vec![var(b"s"), int(1), int(2)],
            st(b"\x82\xa2"),
        );

        // 写回：Delete 之后变量 s 本身也要变
        {
            let p = parser(vec![function_entry(
                b"____arg",
                0x09,
                vec![var(b"s"), int(2), int(3)],
            )]);
            let mut ctx = EvalContext::new();
            ctx.set(b"s".to_vec(), EvalValue::String(b"abcdef".to_vec()));
            let _ = evaluate(&p, &mut ctx);
            if ctx.get(b"s") != Some(&st(b"aef")) {
                bad.push(format!(
                    "Delete write-back: s is {:?}, want aef",
                    ctx.get(b"s")
                ));
            }
        }

        assert!(
            bad.is_empty(),
            "CrySirror mismatches ({}):\n{}",
            bad.len(),
            bad.join("\n")
        );
    }

    #[test]
    fn pure_functions_match_crysirror_semantics_table() {
        // 期望值全部来自 CrySirror expr.rs::call 的源码推导（CP932 字节串表示）。
        let st = |b: &[u8]| EvalValue::String(b.to_vec());
        let mut bad: Vec<String> = Vec::new();
        let mut check = |label: &str,
                         id: u8,
                         vars: Vec<(&[u8], EvalValue)>,
                         ops: Vec<Param>,
                         expected: EvalValue| {
            let p = parser(vec![function_entry(b"____arg", id, ops)]);
            let mut ctx = EvalContext::new();
            for (name, value) in vars {
                ctx.set(name.to_vec(), value);
            }
            match evaluate(&p, &mut ctx) {
                Ok(got) if got == expected => {}
                Ok(got) => bad.push(format!("{label}: got {got:?}, want {expected:?}")),
                Err(error) => bad.push(format!("{label}: error {error:?}, want {expected:?}")),
            }
        };

        // Not 0x14：Int 按位取反；其余逻辑取反（truthy：Str 去空白后非空且不是 "0"/"false"）
        check("Not(0)", 0x14, vec![], vec![int(0)], EvalValue::Int(-1));
        check("Not(5)", 0x14, vec![], vec![int(5)], EvalValue::Int(-6));
        check(
            "Not(flag 1)",
            0x14,
            vec![],
            vec![flag(1)],
            EvalValue::Bool(false),
        );
        check(
            "Not(flag 0)",
            0x14,
            vec![],
            vec![flag(0)],
            EvalValue::Bool(true),
        );
        check(
            "Not(\"\")",
            0x14,
            vec![],
            vec![string(b"")],
            EvalValue::Bool(true),
        );
        check(
            "Not(\"0\")",
            0x14,
            vec![],
            vec![string(b"0")],
            EvalValue::Bool(true),
        );
        check(
            "Not(\" false \")",
            0x14,
            vec![],
            vec![string(b" false ")],
            EvalValue::Bool(true),
        );
        check(
            "Not(\"abc\")",
            0x14,
            vec![],
            vec![string(b"abc")],
            EvalValue::Bool(false),
        );
        check(
            "Not(float 0)",
            0x14,
            vec![(&b"f"[..], EvalValue::Float(0.0))],
            vec![var(b"f")],
            EvalValue::Bool(true),
        );
        check(
            "Not([])",
            0x14,
            vec![(&b"a"[..], EvalValue::Array(vec![]))],
            vec![var(b"a")],
            EvalValue::Bool(true),
        );
        check(
            "Not([1])",
            0x14,
            vec![(&b"a"[..], EvalValue::Array(vec![EvalValue::Int(1)]))],
            vec![var(b"a")],
            EvalValue::Bool(false),
        );

        // Int 0x25：as_float 后截断
        check(
            "Int(-2.5)",
            0x25,
            vec![(&b"f"[..], EvalValue::Float(-2.5))],
            vec![var(b"f")],
            EvalValue::Int(-2),
        );
        check(
            "Int(\"3.9\")",
            0x25,
            vec![],
            vec![string(b"3.9")],
            EvalValue::Int(3),
        );
        check(
            "Int(\"abc\")",
            0x25,
            vec![],
            vec![string(b"abc")],
            EvalValue::Int(0),
        );
        check(
            "Int(flag 1)",
            0x25,
            vec![],
            vec![flag(1)],
            EvalValue::Int(1),
        );

        // IntToStr 0x00 / IntToHex 0x01
        check("IntToStr(5)", 0x00, vec![], vec![int(5)], st(b"5"));
        check(
            "IntToStr(5,3)",
            0x00,
            vec![],
            vec![int(5), int(3)],
            st(b"005"),
        );
        check(
            "IntToStr(-5,3)",
            0x00,
            vec![],
            vec![int(-5), int(3)],
            st(b"-05"),
        );
        check(
            "IntToStr(-1,1)",
            0x00,
            vec![],
            vec![int(-1), int(1)],
            st(b"-1"),
        );
        check(
            "IntToStr(0,3)",
            0x00,
            vec![],
            vec![int(0), int(3)],
            st(b"000"),
        );
        check(
            "IntToStr(7,40)",
            0x00,
            vec![],
            vec![int(7), int(40)],
            st(format!("{}7", "0".repeat(31)).as_bytes()),
        );
        check("IntToHex(255)", 0x01, vec![], vec![int(255)], st(b"FF"));
        check(
            "IntToHex(255,4)",
            0x01,
            vec![],
            vec![int(255), int(4)],
            st(b"00FF"),
        );
        check("IntToHex(-1)", 0x01, vec![], vec![int(-1)], st(b"FFFFFFFF"));

        // Length 0x05 / JLength 0x06（"あa" = 82 A0 61）
        check(
            "Length(abc)",
            0x05,
            vec![],
            vec![string(b"abc")],
            EvalValue::Int(3),
        );
        check(
            "Length(あa)",
            0x05,
            vec![],
            vec![string(b"\x82\xa0a")],
            EvalValue::Int(3),
        );
        check(
            "Length(\"\")",
            0x05,
            vec![],
            vec![string(b"")],
            EvalValue::Int(0),
        );
        check(
            "JLength(あa)",
            0x06,
            vec![],
            vec![string(b"\x82\xa0a")],
            EvalValue::Int(2),
        );
        check(
            "JLength(\"\")",
            0x06,
            vec![],
            vec![string(b"")],
            EvalValue::Int(0),
        );

        // Copy 0x07 / JCopy 0x08：起始位置 <1 按 1，个数 <=0 为空
        check(
            "Copy(abcdef,2,3)",
            0x07,
            vec![],
            vec![string(b"abcdef"), int(2), int(3)],
            st(b"bcd"),
        );
        check(
            "Copy(abcdef,0,2)",
            0x07,
            vec![],
            vec![string(b"abcdef"), int(0), int(2)],
            st(b"ab"),
        );
        check(
            "Copy(abcdef,-3,2)",
            0x07,
            vec![],
            vec![string(b"abcdef"), int(-3), int(2)],
            st(b"ab"),
        );
        check(
            "Copy(abcdef,5,99)",
            0x07,
            vec![],
            vec![string(b"abcdef"), int(5), int(99)],
            st(b"ef"),
        );
        check(
            "Copy(abcdef,7,2)",
            0x07,
            vec![],
            vec![string(b"abcdef"), int(7), int(2)],
            st(b""),
        );
        check(
            "Copy(abc,1,0)",
            0x07,
            vec![],
            vec![string(b"abc"), int(1), int(0)],
            st(b""),
        );
        check(
            "Copy(abc,1,-1)",
            0x07,
            vec![],
            vec![string(b"abc"), int(1), int(-1)],
            st(b""),
        );
        check(
            "JCopy(あa,1,1)",
            0x08,
            vec![],
            vec![string(b"\x82\xa0a"), int(1), int(1)],
            st(b"\x82\xa0"),
        );
        check(
            "JCopy(あa,2,1)",
            0x08,
            vec![],
            vec![string(b"\x82\xa0a"), int(2), int(1)],
            st(b"a"),
        );
        check(
            "JCopy(あa,0,1)",
            0x08,
            vec![],
            vec![string(b"\x82\xa0a"), int(0), int(1)],
            st(b"\x82\xa0"),
        );

        // Pos 0x0F / JPos 0x10：Pos(子串, 母串)，1 起算，找不到或子串为空为 0
        check(
            "Pos(b,abc)",
            0x0F,
            vec![],
            vec![string(b"b"), string(b"abc")],
            EvalValue::Int(2),
        );
        check(
            "Pos(x,abc)",
            0x0F,
            vec![],
            vec![string(b"x"), string(b"abc")],
            EvalValue::Int(0),
        );
        check(
            "Pos(\"\",abc)",
            0x0F,
            vec![],
            vec![string(b""), string(b"abc")],
            EvalValue::Int(0),
        );
        check(
            "Pos(abc,b)",
            0x0F,
            vec![],
            vec![string(b"abc"), string(b"b")],
            EvalValue::Int(0),
        );
        check(
            "Pos(bc,abcbc)",
            0x0F,
            vec![],
            vec![string(b"bc"), string(b"abcbc")],
            EvalValue::Int(2),
        );
        check(
            "Pos(a, あa) bytes",
            0x0F,
            vec![],
            vec![string(b"a"), string(b"\x82\xa0a")],
            EvalValue::Int(3),
        );
        check(
            "JPos(a, あa) chars",
            0x10,
            vec![],
            vec![string(b"a"), string(b"\x82\xa0a")],
            EvalValue::Int(2),
        );

        // Trim 0x11 / JTrim 0x12：去掉 <= 空格的字符；JTrim 还去全角空格（81 40）
        check(
            "Trim( a\\t )",
            0x11,
            vec![],
            vec![string(b" a\t ")],
            st(b"a"),
        );
        check("Trim(a b)", 0x11, vec![], vec![string(b"a b")], st(b"a b"));
        check(
            "JTrim(　a　)",
            0x12,
            vec![],
            vec![string(b"\x81\x40a\x81\x40")],
            st(b"a"),
        );
        check(
            "JTrim( 　a)",
            0x12,
            vec![],
            vec![string(b" \x81\x40a")],
            st(b"a"),
        );

        // CompareStr 0x0D / CompareText 0x0E
        check(
            "CompareStr(a,b)",
            0x0D,
            vec![],
            vec![string(b"a"), string(b"b")],
            EvalValue::Int(-1),
        );
        check(
            "CompareStr(b,a)",
            0x0D,
            vec![],
            vec![string(b"b"), string(b"a")],
            EvalValue::Int(1),
        );
        check(
            "CompareStr(a,a)",
            0x0D,
            vec![],
            vec![string(b"a"), string(b"a")],
            EvalValue::Int(0),
        );
        check(
            "CompareStr(a,B)",
            0x0D,
            vec![],
            vec![string(b"a"), string(b"B")],
            EvalValue::Int(1),
        );
        check(
            "CompareText(a,B)",
            0x0E,
            vec![],
            vec![string(b"a"), string(b"B")],
            EvalValue::Int(-1),
        );
        check(
            "CompareText(A,a)",
            0x0E,
            vec![],
            vec![string(b"A"), string(b"a")],
            EvalValue::Int(0),
        );

        // LowerCase 0x49 / UpperCase 0x4A：只改 ASCII，且不能破坏 CP932 尾字节（83 61、83 41）
        check(
            "UpperCase(abc)",
            0x4A,
            vec![],
            vec![string(b"abc")],
            st(b"ABC"),
        );
        check(
            "LowerCase(ABC)",
            0x49,
            vec![],
            vec![string(b"ABC")],
            st(b"abc"),
        );
        check(
            "UpperCase(尾字节61)",
            0x4A,
            vec![],
            vec![string(b"\x83\x61")],
            st(b"\x83\x61"),
        );
        check(
            "LowerCase(尾字节41)",
            0x49,
            vec![],
            vec![string(b"\x83\x41")],
            st(b"\x83\x41"),
        );

        // ExtractFile* 0x4B..0x4D、AddBackSlash 0x4F、ChangeFileExt 0x50：分隔符只认真正的 \ / :（尾字节 5C 不算）
        check(
            "ExtractFilePath(a\\b.txt)",
            0x4B,
            vec![],
            vec![string(b"a\\b.txt")],
            st(b"a\\"),
        );
        check(
            "ExtractFileName(a\\b.txt)",
            0x4C,
            vec![],
            vec![string(b"a\\b.txt")],
            st(b"b.txt"),
        );
        check(
            "ExtractFileExt(a/b.c.txt)",
            0x4D,
            vec![],
            vec![string(b"a/b.c.txt")],
            st(b".txt"),
        );
        check(
            "ExtractFileExt(a.b/c)",
            0x4D,
            vec![],
            vec![string(b"a.b/c")],
            st(b""),
        );
        check(
            "ExtractFilePath(表a 尾字节5C)",
            0x4B,
            vec![],
            vec![string(b"\x95\x5ca")],
            st(b""),
        );
        check(
            "ExtractFileName(表a 尾字节5C)",
            0x4C,
            vec![],
            vec![string(b"\x95\x5ca")],
            st(b"\x95\x5ca"),
        );
        check(
            "ExtractFileExt(表.txt 尾字节5C)",
            0x4D,
            vec![],
            vec![string(b"\x95\x5c.txt")],
            st(b".txt"),
        );
        check(
            "AddBackSlash(a)",
            0x4F,
            vec![],
            vec![string(b"a")],
            st(b"a\\"),
        );
        check(
            "AddBackSlash(a\\)",
            0x4F,
            vec![],
            vec![string(b"a\\")],
            st(b"a\\"),
        );
        check(
            "AddBackSlash(\"\")",
            0x4F,
            vec![],
            vec![string(b"")],
            st(b""),
        );
        check(
            "AddBackSlash(表 尾字节5C)",
            0x4F,
            vec![],
            vec![string(b"\x95\x5c")],
            st(b"\x95\x5c\\"),
        );
        check(
            "ChangeFileExt(a.txt,.png)",
            0x50,
            vec![],
            vec![string(b"a.txt"), string(b".png")],
            st(b"a.png"),
        );
        check(
            "ChangeFileExt(a,.png)",
            0x50,
            vec![],
            vec![string(b"a"), string(b".png")],
            st(b"a.png"),
        );
        check(
            "ChangeFileExt(d.x\\a,.y)",
            0x50,
            vec![],
            vec![string(b"d.x\\a"), string(b".y")],
            st(b"d.x\\a.y"),
        );

        // IsPathDelimiter 0x4E：按字节的 1 起算下标
        check(
            "IsPathDelimiter(a\\b,2)",
            0x4E,
            vec![],
            vec![string(b"a\\b"), int(2)],
            EvalValue::Bool(true),
        );
        check(
            "IsPathDelimiter(a\\b,1)",
            0x4E,
            vec![],
            vec![string(b"a\\b"), int(1)],
            EvalValue::Bool(false),
        );
        check(
            "IsPathDelimiter(a\\b,0)",
            0x4E,
            vec![],
            vec![string(b"a\\b"), int(0)],
            EvalValue::Bool(false),
        );

        // StringOfChar 0x52：取第一个“字符”（CP932 双字节算一个），空串用空格，个数夹到 >=0
        check(
            "StringOfChar(ab,3)",
            0x52,
            vec![],
            vec![string(b"ab"), int(3)],
            st(b"aaa"),
        );
        check(
            "StringOfChar(あa,2)",
            0x52,
            vec![],
            vec![string(b"\x82\xa0a"), int(2)],
            st(b"\x82\xa0\x82\xa0"),
        );
        check(
            "StringOfChar(\"\",3)",
            0x52,
            vec![],
            vec![string(b""), int(3)],
            st(b"   "),
        );
        check(
            "StringOfChar(a,-1)",
            0x52,
            vec![],
            vec![string(b"a"), int(-1)],
            st(b""),
        );

        // StrToIntDef 0x8A / StrToFloatDef 0x8B
        check(
            "StrToIntDef(12,5)",
            0x8A,
            vec![],
            vec![string(b"12"), int(5)],
            EvalValue::Int(12),
        );
        check(
            "StrToIntDef(x,5)",
            0x8A,
            vec![],
            vec![string(b"x"), int(5)],
            EvalValue::Int(5),
        );
        check(
            "StrToIntDef(\"\",5)",
            0x8A,
            vec![],
            vec![string(b""), int(5)],
            EvalValue::Int(5),
        );
        check(
            "StrToFloatDef(1.5,0)",
            0x8B,
            vec![],
            vec![string(b"1.5"), int(0)],
            EvalValue::Float(1.5),
        );
        check(
            "StrToFloatDef(x,2)",
            0x8B,
            vec![],
            vec![string(b"x"), int(2)],
            EvalValue::Float(2.0),
        );

        // Chr 0x98 / Ord 0x99 / FixStr 0x40
        check("Chr(65)", 0x98, vec![], vec![int(65)], st(b"A"));
        check(
            "Chr(0x82A0)",
            0x98,
            vec![],
            vec![int(0x82A0)],
            st(b"\x82\xa0"),
        );
        check(
            "Ord(A)",
            0x99,
            vec![],
            vec![string(b"A")],
            EvalValue::Int(65),
        );
        check(
            "Ord(あ)",
            0x99,
            vec![],
            vec![string(b"\x82\xa0")],
            EvalValue::Int(0x82A0),
        );
        check(
            "Ord(\"\")",
            0x99,
            vec![],
            vec![string(b"")],
            EvalValue::Int(0),
        );
        check(
            "FixStr(a+孤立首字节)",
            0x40,
            vec![],
            vec![string(b"a\x82")],
            st(b"a"),
        );
        check(
            "FixStr(あ)",
            0x40,
            vec![],
            vec![string(b"\x82\xa0")],
            st(b"\x82\xa0"),
        );
        check(
            "FixStr(abc)",
            0x40,
            vec![],
            vec![string(b"abc")],
            st(b"abc"),
        );

        // Random 0x1A：Random(n) 取 0..n-1，n<=0 为 0；无参数为 [0,1) 的 Float
        for n in [0, -5, 1] {
            let p = parser(vec![function_entry(b"____arg", 0x1A, vec![int(n)])]);
            match evaluate(&p, &mut EvalContext::new()) {
                Ok(EvalValue::Int(0)) => {}
                other => bad.push(format!("Random({n}): got {other:?}, want Int(0)")),
            }
        }
        let mut seen_max = 0i64;
        for _ in 0..400 {
            let p = parser(vec![function_entry(b"____arg", 0x1A, vec![int(10)])]);
            match evaluate(&p, &mut EvalContext::new()) {
                Ok(EvalValue::Int(v)) if (0..10).contains(&v) => seen_max = seen_max.max(v),
                other => {
                    bad.push(format!("Random(10): got {other:?}, want Int in 0..=9"));
                    break;
                }
            }
        }
        if seen_max != 9 {
            bad.push(format!(
                "Random(10): max over 400 draws was {seen_max}, expected to reach 9"
            ));
        }
        let p = parser(vec![function_entry(b"____arg", 0x1A, vec![])]);
        match evaluate(&p, &mut EvalContext::new()) {
            Ok(EvalValue::Float(x)) if (0.0..1.0).contains(&x) => {}
            other => bad.push(format!("Random(): got {other:?}, want Float in [0,1)")),
        }

        assert!(
            bad.is_empty(),
            "CrySirror mismatches ({}):\n{}",
            bad.len(),
            bad.join("\n")
        );
    }

    #[test]
    fn array_to_string_defaults_to_crlf_like_crysirror() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_ARRAY_TO_STRING,
            vec![var(b"items")],
        )]);
        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![
                EvalValue::String(b"first".to_vec()),
                EvalValue::String(b"second".to_vec()),
            ]),
        );
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(b"first\r\nsecond".to_vec())
        );
    }

    #[test]
    fn array_to_string_uses_custom_delimiter() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_ARRAY_TO_STRING,
            vec![var(b"items"), string(b"+")],
        )]);

        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![
                EvalValue::String(b"alpha".to_vec()),
                EvalValue::String(b"beta".to_vec()),
                EvalValue::String(b"gamma".to_vec()),
            ]),
        );

        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(b"alpha+beta+gamma".to_vec())
        );
    }

    #[test]
    fn array_to_string_uses_temporary_string_delimiter() {
        // Mirrors the real LSB expression sequence:
        // ____0 = ","
        // ____1 = ArrayToString(items, ____0)
        // ____arg = ____1
        let p = parser(vec![
            entry(1, b"____0", vec![string(b",")]),
            function_entry(
                b"____1",
                FUNC_ARRAY_TO_STRING,
                vec![var(b"items"), var(b"____0")],
            ),
            entry(1, b"____arg", vec![var(b"____1")]),
        ]);

        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![
                EvalValue::String(b"alpha".to_vec()),
                EvalValue::String(b"beta".to_vec()),
                EvalValue::String(b"gamma".to_vec()),
            ]),
        );

        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(b"alpha,beta,gamma".to_vec())
        );
    }

    #[test]
    fn array_to_string_handles_empty_array() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_ARRAY_TO_STRING,
            vec![var(b"items")],
        )]);

        let mut ctx = EvalContext::new();
        ctx.set(b"items".to_vec(), EvalValue::Array(Vec::new()));

        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(Vec::new())
        );
    }

    #[test]
    fn array_to_string_stringifies_non_string_elements() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_ARRAY_TO_STRING,
            vec![var(b"items")],
        )]);
        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![
                EvalValue::String(b"text".to_vec()),
                EvalValue::Int(42),
            ]),
        );
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(b"text\r\n42".to_vec())
        );
        // 标量按单元素数组，空字符串按空数组
        ctx.set(b"items".to_vec(), EvalValue::Int(7));
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(b"7".to_vec())
        );
        ctx.set(b"items".to_vec(), EvalValue::String(Vec::new()));
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(Vec::new())
        );
    }

    #[test]
    fn length_counts_ascii_bytes() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_LENGTH,
            vec![string(b"ABC")],
        )]);
        let mut ctx = EvalContext::new();
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(3));
    }

    #[test]
    fn length_of_a_number_is_the_length_of_its_decimal_text() {
        let run = |v: EvalValue| {
            let p = parser(vec![function_entry(
                b"____arg",
                FUNC_LENGTH,
                vec![var(b"x")],
            )]);
            let mut ctx = EvalContext::new();
            ctx.set(b"x".to_vec(), v);
            evaluate(&p, &mut ctx).unwrap()
        };
        assert_eq!(run(EvalValue::Int(7)), EvalValue::Int(1));
        assert_eq!(run(EvalValue::Int(12)), EvalValue::Int(2));
        assert_eq!(run(EvalValue::Int(-5)), EvalValue::Int(2));
    }

    #[test]
    fn jlength_counts_ascii_characters() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_JLENGTH,
            vec![string(b"ABC")],
        )]);
        let mut ctx = EvalContext::new();
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(3));
    }

    #[test]
    fn length_and_jlength_count_cp932_japanese() {
        // CP932: 日本語 = 93 FA 96 7B 8C EA
        let bytes = [0x93, 0xFA, 0x96, 0x7B, 0x8C, 0xEA];

        let length_parser = parser(vec![function_entry(
            b"____arg",
            FUNC_LENGTH,
            vec![string(&bytes)],
        )]);
        let jlength_parser = parser(vec![function_entry(
            b"____arg",
            FUNC_JLENGTH,
            vec![string(&bytes)],
        )]);

        let mut ctx = EvalContext::new();
        assert_eq!(
            evaluate(&length_parser, &mut ctx).unwrap(),
            EvalValue::Int(6)
        );
        assert_eq!(
            evaluate(&jlength_parser, &mut ctx).unwrap(),
            EvalValue::Int(3)
        );
    }

    #[test]
    fn jlength_counts_mixed_cp932_characters() {
        // CP932: あAｱ = 82 A0 41 B1
        let bytes = [0x82, 0xA0, 0x41, 0xB1];

        let length_parser = parser(vec![function_entry(
            b"____arg",
            FUNC_LENGTH,
            vec![string(&bytes)],
        )]);
        let jlength_parser = parser(vec![function_entry(
            b"____arg",
            FUNC_JLENGTH,
            vec![string(&bytes)],
        )]);

        let mut ctx = EvalContext::new();
        assert_eq!(
            evaluate(&length_parser, &mut ctx).unwrap(),
            EvalValue::Int(4)
        );
        assert_eq!(
            evaluate(&jlength_parser, &mut ctx).unwrap(),
            EvalValue::Int(3)
        );
    }

    #[test]
    fn length_and_jlength_accept_empty_string() {
        let length_parser = parser(vec![function_entry(
            b"____arg",
            FUNC_LENGTH,
            vec![string(b"")],
        )]);
        let jlength_parser = parser(vec![function_entry(
            b"____arg",
            FUNC_JLENGTH,
            vec![string(b"")],
        )]);

        let mut ctx = EvalContext::new();
        assert_eq!(
            evaluate(&length_parser, &mut ctx).unwrap(),
            EvalValue::Int(0)
        );
        assert_eq!(
            evaluate(&jlength_parser, &mut ctx).unwrap(),
            EvalValue::Int(0)
        );
    }

    #[test]
    fn supports_copy_with_one_based_byte_position() {
        // CP932: 日本語 = 93 FA 96 7B 8C EA
        let source = [0x41, 0x93, 0xFA, 0x96, 0x7B, 0x8C, 0xEA, 0x5A];
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_COPY,
            vec![string(&source), int(2), int(6)],
        )]);

        let mut ctx = EvalContext::new();
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(vec![0x93, 0xFA, 0x96, 0x7B, 0x8C, 0xEA])
        );
    }

    #[test]
    fn supports_jcopy_with_one_based_character_position() {
        // CP932: A日本語Z
        let source = [0x41, 0x93, 0xFA, 0x96, 0x7B, 0x8C, 0xEA, 0x5A];
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_JCOPY,
            vec![string(&source), int(2), int(3)],
        )]);

        let mut ctx = EvalContext::new();
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(vec![0x93, 0xFA, 0x96, 0x7B, 0x8C, 0xEA])
        );
    }

    #[test]
    fn jcopy_handles_mixed_cp932_characters() {
        // CP932: あAｱ = 82 A0 41 B1
        let source = [0x82, 0xA0, 0x41, 0xB1];
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_JCOPY,
            vec![string(&source), int(2), int(2)],
        )]);

        let mut ctx = EvalContext::new();
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(vec![0x41, 0xB1])
        );
    }

    #[test]
    fn copy_returns_empty_for_out_of_range_or_nonpositive_range() {
        let source = b"ABC";
        // CrySirror copy()：起始位置 <1 按 1 处理（见 copy_clamps_nonpositive_start_to_one），
        // 所以这里只保留真正为空的情形：起点越过末尾，或个数 <= 0。
        let cases = [(4, 1), (1, 0), (1, -1), (0, 0), (-1, 0)];

        for (start, count) in cases {
            let p = parser(vec![function_entry(
                b"____arg",
                FUNC_COPY,
                vec![string(source), int(start), int(count)],
            )]);
            let mut ctx = EvalContext::new();

            assert_eq!(
                evaluate(&p, &mut ctx).unwrap(),
                EvalValue::String(Vec::new()),
                "start={start}, count={count}"
            );
        }
    }

    #[test]
    fn copy_clamps_nonpositive_start_to_one() {
        // CrySirror copy()：index.max(1)，Delphi 语义。
        for (start, count, want) in [(0, 2, &b"AB"[..]), (-1, 2, &b"AB"[..]), (-5, 1, &b"A"[..])] {
            let p = parser(vec![function_entry(
                b"____arg",
                FUNC_COPY,
                vec![string(b"ABC"), int(start), int(count)],
            )]);
            let mut ctx = EvalContext::new();
            assert_eq!(
                evaluate(&p, &mut ctx).unwrap(),
                EvalValue::String(want.to_vec()),
                "start={start}, count={count}"
            );
        }
    }

    #[test]
    fn jcopy_returns_empty_when_start_is_after_last_character() {
        let source = [0x93, 0xFA, 0x96, 0x7B];
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_JCOPY,
            vec![string(&source), int(3), int(1)],
        )]);

        let mut ctx = EvalContext::new();
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(Vec::new())
        );
    }

    #[test]
    fn copy_truncates_count_at_end_of_source() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_COPY,
            vec![string(b"ABC"), int(2), int(100)],
        )]);

        let mut ctx = EvalContext::new();
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(b"BC".to_vec())
        );
    }

    #[test]
    fn jcopy_truncates_count_at_end_of_source() {
        // CP932: 日本語 = 93 FA 96 7B 8C EA
        let source = [0x93, 0xFA, 0x96, 0x7B, 0x8C, 0xEA];

        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_JCOPY,
            vec![string(&source), int(2), int(100)],
        )]);

        let mut ctx = EvalContext::new();
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(vec![0x96, 0x7B, 0x8C, 0xEA])
        );
    }

    #[test]
    fn jcopy_extracts_last_cp932_character() {
        // CP932: 日本語 = 93 FA 96 7B 8C EA
        let source = [0x93, 0xFA, 0x96, 0x7B, 0x8C, 0xEA];

        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_JCOPY,
            vec![string(&source), int(3), int(1)],
        )]);

        let mut ctx = EvalContext::new();
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(vec![0x8C, 0xEA])
        );
    }

    #[test]
    fn copy_rejects_wrong_argument_count() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_COPY,
            vec![string(b"ABC"), int(1)],
        )]);

        let mut ctx = EvalContext::new();
        assert!(matches!(
            evaluate(&p, &mut ctx),
            Err(EvalError::InvalidFunctionArguments {
                function: FUNC_COPY,
                actual: 2,
                ..
            })
        ));
    }

    #[test]
    fn supports_min_function() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_MIN,
            vec![int(12), int(5)],
        )]);
        let mut ctx = EvalContext::new();
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(5));
    }

    #[test]
    fn supports_max_function() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_MAX,
            vec![int(12), int(5)],
        )]);
        let mut ctx = EvalContext::new();
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(12));
    }

    #[test]
    fn supports_str_to_int_def_function() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_STR_TO_INT_DEF,
            vec![string(b"-128"), int(99)],
        )]);
        let mut ctx = EvalContext::new();
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(-128));
    }

    #[test]
    fn str_to_int_def_uses_fallback_for_invalid_string() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_STR_TO_INT_DEF,
            vec![string(b"-128,HIDEMES"), int(8388608)],
        )]);
        let mut ctx = EvalContext::new();
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(8388608));
    }

    #[test]
    fn str_to_int_def_supports_hex_and_ignores_extra_arguments() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_STR_TO_INT_DEF,
            vec![string(b"$10"), int(99), string(b"ignored")],
        )]);
        let mut ctx = EvalContext::new();
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(16));
    }

    #[test]
    fn str_to_int_def_truncates_float_text() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_STR_TO_INT_DEF,
            vec![string(b"-12.9"), int(99)],
        )]);
        let mut ctx = EvalContext::new();
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(-12));
    }

    #[test]
    fn min_max_convert_arguments_to_int_and_return_int() {
        let p = parser(vec![
            function_entry(
                b"min_result",
                FUNC_MIN,
                vec![
                    param(
                        PARAM_FLOAT,
                        ParamValue::Float80([0, 0, 0, 0, 0, 0, 0, 0x80, 0x01, 0x40]),
                    ),
                    flag(1),
                ],
            ),
            function_entry(b"max_result", FUNC_MAX, vec![string(b"12.9"), int(8)]),
        ]);
        let mut ctx = EvalContext::new();
        evaluate(&p, &mut ctx).unwrap();
        assert_eq!(ctx.get(b"min_result"), Some(&EvalValue::Int(1)));
        assert_eq!(ctx.get(b"max_result"), Some(&EvalValue::Int(12)));
    }

    #[test]
    fn string_of_char_uses_space_for_empty_source() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_STRING_OF_CHAR,
            vec![string(b""), int(3)],
        )]);
        let mut ctx = EvalContext::new();
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(b"   ".to_vec())
        );
    }

    #[test]
    fn string_of_char_repeats_first_cp932_unicode_character() {
        let mut source = encoding_rs::SHIFT_JIS.encode("あx").0.into_owned();
        assert!(source.len() >= 3);
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_STRING_OF_CHAR,
            vec![string(&source), int(2)],
        )]);
        let mut ctx = EvalContext::new();
        let expected = encoding_rs::SHIFT_JIS.encode("ああ").0.into_owned();
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::String(expected));
        source.clear();
    }

    #[test]
    fn var_exists_returns_true_for_existing_variable() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_VAR_EXISTS,
            vec![string("CGモード表示中".as_bytes())],
        )]);

        let mut ctx = EvalContext::new();
        ctx.set("CGモード表示中".as_bytes().to_vec(), EvalValue::Bool(true));

        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Bool(true));
    }

    #[test]
    fn var_exists_returns_false_for_missing_variable() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_VAR_EXISTS,
            vec![string("存在しない変数".as_bytes())],
        )]);

        let mut ctx = EvalContext::new();

        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Bool(false));
    }

    #[test]
    fn var_exists_coerces_non_string_argument_to_a_name() {
        let p = parser(vec![function_entry(
            b"____arg",
            FUNC_VAR_EXISTS,
            vec![int(1)],
        )]);

        let mut ctx = EvalContext::new();

        // CrySirror s(0)：Int 1 → 变量名 "1"，不存在 → false。
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Bool(false));
    }

    #[test]
    fn unsupported_function_is_explicit() {
        let p = parser(vec![OpeData {
            type_id: 11,
            name: b"____arg".to_vec(),
            func: Some(0xFE),
            operands: vec![],
        }]);
        let mut ctx = EvalContext::new();

        assert_eq!(
            evaluate(&p, &mut ctx).unwrap_err(),
            EvalError::HostFunctionRequired(0xFE)
        );
    }

    #[test]
    fn rejects_uninitialized_temporary() {
        let p = parser(vec![entry(1, b"____arg", vec![var(b"____missing")])]);
        let mut ctx = EvalContext::new();
        assert!(matches!(
            evaluate(&p, &mut ctx),
            Err(EvalError::UnknownTemporary(_))
        ));
    }
    #[test]
    fn unique_array_preserves_first_occurrence_and_value_types() {
        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![
                EvalValue::Int(1),
                EvalValue::String(b"x".to_vec()),
                EvalValue::Int(1),
                EvalValue::Float(1.0),
                EvalValue::String(b"x".to_vec()),
            ]),
        );

        let p = parser(vec![func_entry(b"____result", 0xA4, vec![var(b"items")])]);

        let result = evaluate(&p, &mut ctx).unwrap();
        assert_eq!(result, EvalValue::Int(3));
        assert_eq!(
            ctx.get(b"items"),
            Some(&EvalValue::Array(vec![
                EvalValue::Int(1),
                EvalValue::String(b"x".to_vec()),
                EvalValue::Float(1.0),
            ]))
        );
    }

    #[test]
    fn sort_str_uses_string_order_and_reverse_flag() {
        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![
                EvalValue::String(b"b".to_vec()),
                EvalValue::String(b"a".to_vec()),
                EvalValue::String(b"c".to_vec()),
            ]),
        );

        let p = parser(vec![func_entry(
            b"____result",
            0x1F,
            vec![var(b"items"), flag(1)],
        )]);

        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(0));
        assert_eq!(
            ctx.get(b"items"),
            Some(&EvalValue::Array(vec![
                EvalValue::String(b"c".to_vec()),
                EvalValue::String(b"b".to_vec()),
                EvalValue::String(b"a".to_vec()),
            ]))
        );
    }

    #[test]
    fn sort_str_numeric_mode_sorts_numbers_not_text() {
        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![
                EvalValue::String(b"10".to_vec()),
                EvalValue::String(b"2".to_vec()),
                EvalValue::String(b"1".to_vec()),
            ]),
        );

        let p = parser(vec![func_entry(
            b"____result",
            0x1F,
            vec![var(b"items"), flag(0), flag(1)],
        )]);

        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(0));
        assert_eq!(
            ctx.get(b"items"),
            Some(&EvalValue::Array(vec![
                EvalValue::String(b"1".to_vec()),
                EvalValue::String(b"2".to_vec()),
                EvalValue::String(b"10".to_vec()),
            ]))
        );
    }

    #[test]
    fn sort_unique_reject_non_variable_target() {
        let mut ctx = EvalContext::new();
        let p = parser(vec![func_entry(b"____result", 0xA4, vec![int(1)])]);

        assert!(matches!(
            evaluate(&p, &mut ctx),
            Err(EvalError::InvalidParameterType(_))
        ));
    }
}

// ---- 宿主函数探针（无头 trace 用）----
// 开启后，未实现的 FUNC 记录调用现场并返回有类型的默认值，而不是 block。
// 默认关闭，不影响现有测试。结果是"临时的"，只用于探路。
thread_local! {
    static HOST_STUB: std::cell::Cell<bool> = std::cell::Cell::new(false);
    static HOST_CALLS: std::cell::RefCell<Vec<(u8, Vec<EvalValue>)>> =
        std::cell::RefCell::new(Vec::new());
}

pub fn set_host_stub(on: bool) {
    HOST_STUB.with(|c| c.set(on));
}

fn host_stub_enabled() -> bool {
    HOST_STUB.with(|c| c.get())
}

fn log_host_call(function: u8, args: &[EvalValue]) {
    HOST_CALLS.with(|l| l.borrow_mut().push((function, args.to_vec())));
}

pub fn drain_host_calls() -> Vec<(u8, Vec<EvalValue>)> {
    HOST_CALLS.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

fn host_stub_value(function: u8) -> EvalValue {
    match function {
        // 字符串返回
        0x00 | 0x11 | 0x1B | 0x40 | 0x4A | 0x4C | 0x4D | 0x50 | 0x52 | 0x53 | 0x98 => {
            EvalValue::String(Vec::new())
        }
        // 数组返回
        0x1D | 0x46 | 0xA5 => EvalValue::Array(Vec::new()),
        // 布尔返回：InPrimary / InCabinet（FileExists 已有虚拟文件查询实现）
        0x45 | 0x9A => EvalValue::Bool(false),
        _ => EvalValue::Int(0),
    }
}

static HOST_ZERO: EvalValue = EvalValue::Int(0);
static HOST_EMPTY: EvalValue = EvalValue::String(Vec::new());

thread_local! {
    static HOST_MISSING: std::cell::RefCell<Vec<(Vec<u8>, u8, bool)>> =
        std::cell::RefCell::new(Vec::new());
}

fn log_missing_prop(object: &[u8], property: u8, registered: bool) {
    HOST_MISSING.with(|l| l.borrow_mut().push((object.to_vec(), property, registered)));
}

pub fn drain_missing_props() -> Vec<(Vec<u8>, u8, bool)> {
    HOST_MISSING.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

thread_local! {
    static HOST_ARRAY_OOB: std::cell::RefCell<Vec<(&'static str, usize, usize)>> =
        std::cell::RefCell::new(Vec::new());
}

/// host stub 开启时，下标越界/对非数组取下标会悄悄返回 0；这里留痕，路线测试结尾汇总，避免静默掩盖。
fn log_stub_array_oob(kind: &'static str, index: usize, len: usize) {
    HOST_ARRAY_OOB.with(|l| {
        let mut l = l.borrow_mut();
        if l.len() < 100_000 {
            l.push((kind, index, len));
        }
    });
}

/// 取走并清空本线程的“stub 下越界读”记录：(种类, 下标, 长度)。
pub fn drain_stub_array_oob() -> Vec<(&'static str, usize, usize)> {
    HOST_ARRAY_OOB.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

pub fn host_stub_active() -> bool {
    host_stub_enabled()
}

thread_local! {
    static HOST_SET_MISSING: std::cell::RefCell<Vec<(Vec<u8>, u8)>> =
        std::cell::RefCell::new(Vec::new());
}

pub fn log_missing_set_target(object: &[u8], property: u8) {
    HOST_SET_MISSING.with(|l| l.borrow_mut().push((object.to_vec(), property)));
}

pub fn drain_missing_set_targets() -> Vec<(Vec<u8>, u8)> {
    HOST_SET_MISSING.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

/// x87 80 位扩展精度（小端：64 位尾数 + 1 位符号 / 15 位指数）转 f64。
/// 常见常量（0.5、1.5 等）可无损表示；极端值可能损失低位。
pub fn float80_to_f64(raw: &[u8; 10]) -> f64 {
    let mant = u64::from_le_bytes([
        raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
    ]);
    let se = u16::from_le_bytes([raw[8], raw[9]]);
    let sign = if se & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = (se & 0x7fff) as i32;
    if exp == 0 && mant == 0 {
        return 0.0 * sign;
    }
    if exp == 0x7fff {
        return if (mant << 1) == 0 {
            sign * f64::INFINITY
        } else {
            f64::NAN
        };
    }
    sign * (mant as f64) * 2f64.powi(exp - 16383 - 63)
}

#[cfg(test)]
mod float80_tests {
    use super::*;

    #[test]
    fn float80_half() {
        let raw = [0, 0, 0, 0, 0, 0, 0, 0x80, 0xfe, 0x3f];
        assert_eq!(float80_to_f64(&raw), 0.5);
    }

    #[test]
    fn float80_zero_and_negative_one() {
        assert_eq!(float80_to_f64(&[0; 10]), 0.0);
        let raw = [0, 0, 0, 0, 0, 0, 0, 0x80, 0xff, 0xbf];
        assert_eq!(float80_to_f64(&raw), -1.0);
    }
}

/// 推断：除法产生 Float；存进 VarNew 声明为 Int 的变量时截断取整，存进声明为 Str 的变量时转成字符串。
/// 证据：0085 サムネイル準備 pc40 `i = (GetArraySize(list) + num - 1) / num`（i 为 Int，整数向上取整惯用写法）、
/// pc41 `s = 1 + 表示番号/num`（s 为 Str）之后对 i、s 调用 Length。只处理 Float 值，其他类型和其他赋值不动。
pub(crate) fn coerce_float_for_type(type_id: u8, value: EvalValue) -> EvalValue {
    match (type_id, &value) {
        (1, EvalValue::Float(f)) => EvalValue::Int(*f as i64),
        (1, EvalValue::Float80(raw)) => EvalValue::Int(float80_to_f64(raw) as i64),
        (4, EvalValue::Float(_)) | (4, EvalValue::Float80(_)) => match value_to_cp932_bytes(&value)
        {
            Ok(bytes) => EvalValue::String(bytes),
            Err(_) => value,
        },
        _ => value,
    }
}

fn is_numeric_value(v: &EvalValue) -> bool {
    matches!(
        v,
        EvalValue::Int(_) | EvalValue::Float(_) | EvalValue::Float80(_) | EvalValue::Bool(_)
    )
}

fn parse_str_num(bytes: &[u8]) -> Result<f64, EvalError> {
    let t = std::str::from_utf8(bytes)
        .map_err(|_| EvalError::TypeMismatch {
            expected: "numeric",
            actual: "String",
        })?
        .trim();
    if t.is_empty() {
        return Ok(0.0);
    }
    t.parse::<f64>().map_err(|_| EvalError::TypeMismatch {
        expected: "numeric",
        actual: "String",
    })
}

fn format_float_str(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        (v as i64).to_string()
    } else {
        format!("{v}")
    }
}

fn value_to_cp932_bytes(value: &EvalValue) -> Result<Vec<u8>, EvalError> {
    match value {
        EvalValue::String(b) => Ok(b.clone()),
        EvalValue::Int(i) => Ok(i.to_string().into_bytes()),
        EvalValue::Float(f) => Ok(format_float_str(*f).into_bytes()),
        EvalValue::Float80(raw) => Ok(format_float_str(float80_to_f64(raw)).into_bytes()),
        EvalValue::Bool(b) => Ok(if *b { b"1".to_vec() } else { b"0".to_vec() }),
        EvalValue::Null => Ok(Vec::new()),
        other => Err(EvalError::TypeMismatch {
            expected: "string or scalar",
            actual: value_type(other),
        }),
    }
}

// CrySirror Value conversion compatibility.
// Keep these helpers separate from strict local conversions and DB dispatch.
fn crys_value_as_int(value: &EvalValue) -> i64 {
    db_set_rec_no_value_to_int(value)
}

fn crys_value_as_float(value: &EvalValue) -> f64 {
    match value {
        EvalValue::Float(v) => *v,
        EvalValue::Float80(raw) => float80_to_f64(raw),
        EvalValue::String(bytes) => {
            let decoded = encoding_rs::SHIFT_JIS.decode_without_bom_handling(bytes).0;
            decoded
                .trim()
                .parse::<f64>()
                .unwrap_or_else(|_| crys_value_as_int(value) as f64)
        }
        other => crys_value_as_int(other) as f64,
    }
}

fn crys_value_as_str(value: &EvalValue) -> Vec<u8> {
    match value {
        EvalValue::Null => Vec::new(),
        EvalValue::Bool(v) => {
            if *v {
                b"TRUE".to_vec()
            } else {
                b"FALSE".to_vec()
            }
        }
        EvalValue::Int(v) => (*v as i32).to_string().into_bytes(),
        EvalValue::Float(v) => format_float_str(*v).into_bytes(),
        EvalValue::Float80(raw) => format_float_str(float80_to_f64(raw)).into_bytes(),
        EvalValue::String(bytes) => bytes.clone(),
        EvalValue::Array(items) => {
            let mut out = Vec::new();
            for (i, item) in items.iter().enumerate() {
                if i != 0 {
                    out.extend_from_slice(b"\r\n");
                }
                out.extend_from_slice(&crys_value_as_str(item));
            }
            out
        }
    }
}

fn crys_value_as_array(value: &EvalValue) -> Vec<EvalValue> {
    match value {
        EvalValue::Array(items) => items.clone(),
        EvalValue::String(bytes) if bytes.is_empty() => Vec::new(),
        other => vec![other.clone()],
    }
}

/// Apply locally tracked CrySirror variable type coercion recursively.
/// The declaration table also preserves LiveMaker type codes 0 through 4 for GetVarType;
/// value coercion remains limited to the Int (1) and Str (4) compatibility cases.
fn crys_coerce_for_declared_array_type(value: EvalValue, type_id: u8) -> EvalValue {
    match value {
        EvalValue::Array(items) => EvalValue::Array(
            items
                .into_iter()
                .map(|item| crys_coerce_for_declared_array_type(item, type_id))
                .collect(),
        ),
        other => match type_id {
            1 => EvalValue::Int(crys_value_as_int(&other)),
            4 => EvalValue::String(crys_value_as_str(&other)),
            _ => other,
        },
    }
}

/// 等价于 Rust str::lines()：以 \n 分行；仅当该行由 \n 结束时去掉紧邻的 \r；
/// 文本末尾的换行不产生空行；孤立的 \r 保留在行内。CP932 的尾字节不会是 0x0A/0x0D，按字节切分安全。
fn crys_text_lines(raw: &[u8]) -> Vec<EvalValue> {
    let mut out = Vec::new();
    let mut rest = raw;
    while !rest.is_empty() {
        let (line, next) = match rest.iter().position(|&b| b == b'\n') {
            Some(i) => {
                let line = &rest[..i];
                (line.strip_suffix(b"\r").unwrap_or(line), &rest[i + 1..])
            }
            None => (rest, &rest[rest.len()..]),
        };
        out.push(EvalValue::String(line.to_vec()));
        rest = next;
    }
    out
}

fn crys_require_arg(function: u8, args: &[EvalValue], index: usize) -> Result<(), EvalError> {
    if args.get(index).is_none() {
        return Err(EvalError::InvalidFunctionArguments {
            function,
            expected: "more arguments",
            actual: args.len(),
        });
    }
    Ok(())
}

fn value_to_int_trunc(value: &EvalValue) -> Result<i64, EvalError> {
    match value {
        EvalValue::Int(v) => Ok(*v),
        EvalValue::Bool(v) => Ok(if *v { 1 } else { 0 }),
        EvalValue::Float(v) => Ok(*v as i64),
        EvalValue::Float80(raw) => Ok(float80_to_f64(raw) as i64),
        EvalValue::Null => Ok(0),
        other => Err(EvalError::TypeMismatch {
            expected: "numeric",
            actual: value_type(other),
        }),
    }
}

/// DBSetRecNo 专用转换，严格模拟 CrySirror Value::as_int()。
///
/// 不复用全局 value_to_int_trunc：DBSetRecNo 对 String/Array
/// 的处理是“转换失败归零”，而不是返回 TypeMismatch。
fn db_set_rec_no_value_to_int(value: &EvalValue) -> i64 {
    match value {
        // 上游 Value::Int 的存储类型是 i32。
        EvalValue::Int(v) => i64::from(*v as i32),

        EvalValue::Float(v) => i64::from(v.trunc() as i32),
        EvalValue::Float80(raw) => i64::from(float80_to_f64(raw).trunc() as i32),

        EvalValue::Bool(v) => i64::from(i32::from(*v)),

        EvalValue::String(bytes) => {
            let decoded = encoding_rs::SHIFT_JIS.decode_without_bom_handling(bytes).0;
            let trimmed = decoded.trim();

            if trimmed.eq_ignore_ascii_case("true") {
                1
            } else {
                crate::memory_db::parse_int(trimmed.as_bytes())
            }
        }

        // 上游 Array(a) => a.first().map_or(0, Value::as_int)
        EvalValue::Array(items) => items.first().map_or(0, db_set_rec_no_value_to_int),

        // Null 是本地扩展类型，上游没有对应分支；保留本地归零行为。
        EvalValue::Null => 0,
    }
}

fn fill_array_recursive(slot: &mut EvalValue, val: &EvalValue) {
    match slot {
        EvalValue::Array(items) => {
            for item in items.iter_mut() {
                fill_array_recursive(item, val);
            }
        }
        _ => *slot = val.clone(),
    }
}

fn is_cp932_lead(b: u8) -> bool {
    matches!(b, 0x81..=0x9F | 0xE0..=0xFC)
}

fn first_cp932_char(bytes: &[u8]) -> &[u8] {
    if bytes.is_empty() {
        return bytes;
    }
    let len = if is_cp932_lead(bytes[0]) && bytes.len() >= 2 {
        2
    } else {
        1
    };
    &bytes[..len]
}

impl<'a> LiveEvaluator<'a> {
    fn eval_dynamic_calc(&mut self, entry: &OpeData) -> Result<EvalValue, EvalError> {
        let function = FUNC_CALC;
        if entry.operands.len() != 1 {
            return Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "one string expression argument",
                actual: entry.operands.len(),
            });
        }
        let expr_bytes = match self.evaluate_param(&entry.operands[0])? {
            EvalValue::String(b) => b,
            EvalValue::Null => Vec::new(),
            ref other => {
                return Err(EvalError::TypeMismatch {
                    expected: "String",
                    actual: value_type(other),
                })
            }
        };
        // 对齐 CrySirror expr::calc_text：整段按同一套文法解析求值。
        let text = encoding_rs::SHIFT_JIS
            .decode_without_bom_handling(&expr_bytes)
            .0
            .into_owned();
        self.calc_text(&text)
    }
}

/// CrySirror 函数名表（id 顺序），供 Calc 文本里的函数调用解析。
const CALC_FUNC_NAMES: &[(&str, u8)] = &[
    ("IntToStr", 0x00),
    ("IntToHex", 0x01),
    ("GetProp", 0x02),
    ("SetProp", 0x03),
    ("GetArraySize", 0x04),
    ("Length", 0x05),
    ("JLength", 0x06),
    ("Copy", 0x07),
    ("JCopy", 0x08),
    ("Delete", 0x09),
    ("JDelete", 0x0A),
    ("Insert", 0x0B),
    ("JInsert", 0x0C),
    ("CompareStr", 0x0D),
    ("CompareText", 0x0E),
    ("Pos", 0x0F),
    ("JPos", 0x10),
    ("Trim", 0x11),
    ("JTrim", 0x12),
    ("Exists", 0x13),
    ("Not", 0x14),
    ("SetArray", 0x15),
    ("FillMem", 0x16),
    ("CopyMem", 0x17),
    ("GetCheck", 0x18),
    ("SetCheck", 0x19),
    ("Random", 0x1A),
    ("GetSaveCaption", 0x1B),
    ("ArrayToString", 0x1C),
    ("StringToArray", 0x1D),
    ("IndexOfStr", 0x1E),
    ("SortStr", 0x1F),
    ("ListCompo", 0x20),
    ("ToClientX", 0x21),
    ("ToClientY", 0x22),
    ("ToScreenX", 0x23),
    ("ToScreenY", 0x24),
    ("Int", 0x25),
    ("Float", 0x26),
    ("Sin", 0x27),
    ("Cos", 0x28),
    ("Tan", 0x29),
    ("ArcSin", 0x2A),
    ("ArcCos", 0x2B),
    ("ArcTan", 0x2C),
    ("ArcTan2", 0x2D),
    ("Hypot", 0x2E),
    ("IndexOfMenu", 0x2F),
    ("Abs", 0x30),
    ("Fabs", 0x31),
    ("VarExists", 0x32),
    ("EncodeDate", 0x33),
    ("EncodeTime", 0x34),
    ("DecodeDate", 0x35),
    ("DecodeTime", 0x36),
    ("GetYear", 0x37),
    ("GetMonth", 0x38),
    ("GetDay", 0x39),
    ("GetHour", 0x3A),
    ("GetMin", 0x3B),
    ("GetSec", 0x3C),
    ("GetWeek", 0x3D),
    ("GetWeekStr", 0x3E),
    ("GetWeekJStr", 0x3F),
    ("FixStr", 0x40),
    ("GetDisplayMode", 0x41),
    ("AddArray", 0x42),
    ("InsertArray", 0x43),
    ("DeleteArray", 0x44),
    ("InPrimary", 0x45),
    ("CopyArray", 0x46),
    ("FileExists", 0x47),
    ("LoadTextFile", 0x48),
    ("LowerCase", 0x49),
    ("UpperCase", 0x4A),
    ("ExtractFilePath", 0x4B),
    ("ExtractFileName", 0x4C),
    ("ExtractFileExt", 0x4D),
    ("IsPathDelimiter", 0x4E),
    ("AddBackSlash", 0x4F),
    ("ChangeFileExt", 0x50),
    ("IsDelimiter", 0x51),
    ("StringOfChar", 0x52),
    ("StringReplace", 0x53),
    ("AssignTemp", 0x54),
    ("HanToZen", 0x55),
    ("ZenToHan", 0x56),
    ("DBCreateTable", 0x57),
    ("DBSetActive", 0x58),
    ("DBAddField", 0x59),
    ("DBSetRecNo", 0x5A),
    ("DBInsert", 0x5B),
    ("DBDelete", 0x5C),
    ("DBGetInt", 0x5D),
    ("DBSetInt", 0x5E),
    ("DBGetFloat", 0x5F),
    ("DBSetFloat", 0x60),
    ("DBGetBool", 0x61),
    ("DBSetBool", 0x62),
    ("DBGetStr", 0x63),
    ("DBSetStr", 0x64),
    ("DBRecordCount", 0x65),
    ("DBFindFirst", 0x66),
    ("DBFindLast", 0x67),
    ("DBFindNext", 0x68),
    ("DBFindPrior", 0x69),
    ("DBLocate", 0x6A),
    ("DBLoadTsvFile", 0x6B),
    ("DBDirectGetInt", 0x6C),
    ("DBDirectSetInt", 0x6D),
    ("DBDirectGetFloat", 0x6E),
    ("DBDirectSetFloat", 0x6F),
    ("DBDirectGetBool", 0x70),
    ("DBDirectSetBool", 0x71),
    ("DBDirectGetStr", 0x72),
    ("DBDirectSetStr", 0x73),
    ("DBCopyTable", 0x74),
    ("DBDeleteTable", 0x75),
    ("DBInsertTable", 0x76),
    ("DBCopy", 0x77),
    ("DBClearTable", 0x78),
    ("DBSort", 0x79),
    ("DBGetActive", 0x7A),
    ("DBGetRecNo", 0x7B),
    ("DBClearRecord", 0x7C),
    ("SetWallPaper", 0x7D),
    ("Min", 0x7E),
    ("Max", 0x7F),
    ("Fmin", 0x80),
    ("Fmax", 0x81),
    ("GetVarType", 0x82),
    ("GetEnabled", 0x83),
    ("SetEnabled", 0x84),
    ("AddDelimiter", 0x85),
    ("ListSaveCaption", 0x86),
    ("OpenUrl", 0x87),
    ("Calc", 0x88),
    ("SaveScreen", 0x89),
    ("StrToIntDef", 0x8A),
    ("StrToFloatDef", 0x8B),
    ("GetVisible", 0x8C),
    ("SetVisible", 0x8D),
    ("GetHistoryCount", 0x8E),
    ("GetHistoryMaxCount", 0x8F),
    ("SetHistoryMaxCount", 0x90),
    ("GetGroupIndex", 0x91),
    ("GetSelected", 0x92),
    ("SetSelected", 0x93),
    ("SelectOpenFile", 0x94),
    ("SelectSaveFile", 0x95),
    ("SelectDirectory", 0x96),
    ("ExtractFile", 0x97),
    ("Chr", 0x98),
    ("Ord", 0x99),
    ("InCabinet", 0x9A),
    ("PushVar", 0x9B),
    ("PopVar", 0x9C),
    ("DeleteStack", 0x9D),
    ("CopyFile", 0x9E),
    ("DBGetTableCount", 0x9F),
    ("DBGetTable", 0xA0),
    ("CreateObject", 0xA1),
    ("DeleteObject", 0xA2),
    ("GetItem", 0xA3),
    ("UniqueArray", 0xA4),
    ("TrimArray", 0xA5),
    ("GetImeOpened", 0xA6),
    ("SetImeOpened", 0xA7),
    ("Alert", 0xA8),
    ("GetCinemaProp", 0xA9),
    ("SetCinemaProp", 0xAA),
];

struct CalcText {
    s: Vec<char>,
    i: usize,
}

impl CalcText {
    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(|c| c.is_whitespace()) {
            self.i += 1;
        }
    }
    fn eat(&mut self, c: char) -> bool {
        self.ws();
        if self.s.get(self.i) == Some(&c) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn ident(&mut self) -> Option<String> {
        let start = self.i;
        while let Some(&c) = self.s.get(self.i) {
            if c.is_alphanumeric()
                || c == '_'
                || c == '@'
                // D-11：与 CrySirror 的偏离——全角括号等也算标识符字符。真实游戏里有变量叫
                // `名前（主人公）`（0103 `__s = 名前（主人公）`），按 CrySirror 的规则会读成 `名前`。
                || ((c as u32) > 0x7F && !c.is_whitespace())
            {
                self.i += 1;
            } else {
                break;
            }
        }
        (self.i > start && !self.s[start].is_ascii_digit())
            .then(|| self.s[start..self.i].iter().collect())
    }
}

fn calc_err(expected: &'static str) -> EvalError {
    EvalError::InvalidFunctionArguments {
        function: FUNC_CALC,
        expected,
        actual: 0,
    }
}

fn calc_name_bytes(name: &str) -> Vec<u8> {
    encoding_rs::SHIFT_JIS.encode(name).0.into_owned()
}

/// CrySirror value::element：数组按下标取；标量下标 0 取自身；越界为空串。
fn calc_element(value: &EvalValue, index: &[i64]) -> EvalValue {
    let mut cur = value.clone();
    for &i in index {
        cur = match cur {
            EvalValue::Array(items) => usize::try_from(i)
                .ok()
                .and_then(|i| items.get(i).cloned())
                .unwrap_or(EvalValue::String(Vec::new())),
            other if i == 0 => other,
            _ => EvalValue::String(Vec::new()),
        };
    }
    cur
}

impl<'a> LiveEvaluator<'a> {
    /// CrySirror calc_text：`name[idx].. = expr` 赋值，否则求值表达式。
    fn calc_text(&mut self, text: &str) -> Result<EvalValue, EvalError> {
        let mut p = CalcText {
            s: text.chars().collect(),
            i: 0,
        };
        p.ws();
        let save = p.i;
        if let Some(name) = p.ident() {
            p.ws();
            let mut index: Vec<i64> = Vec::new();
            while p.eat('[') {
                let v = self.calc_expr(&mut p)?;
                index.push(crys_value_as_int(&v));
                if !p.eat(']') {
                    return Err(calc_err("Calc: missing ]"));
                }
                p.ws();
            }
            if p.eat('=') && !p.eat('=') {
                let value = self.calc_expr(&mut p)?;
                let key = calc_name_bytes(&name);
                if index.is_empty() {
                    let stored = self.context.coerce_for_declared(&key, value.clone());
                    self.context.set(key, stored);
                } else {
                    let indices: Vec<usize> = index
                        .iter()
                        .map(|&i| usize::try_from(i).map_err(|_| EvalError::InvalidArrayIndex(i)))
                        .collect::<Result<_, _>>()?;
                    let root = self
                        .context
                        .variables
                        .get_mut(&key)
                        .ok_or_else(|| EvalError::UnknownVariable(key.clone()))?;
                    write_array_path(root, &indices, value.clone())?;
                }
                return Ok(value);
            }
        }
        p.i = save;
        self.calc_expr(&mut p)
    }

    fn calc_expr(&mut self, p: &mut CalcText) -> Result<EvalValue, EvalError> {
        self.calc_binary(p, 0)
    }

    fn calc_binary(&mut self, p: &mut CalcText, level: usize) -> Result<EvalValue, EvalError> {
        // (token, OpeDataType id)
        const LEVELS: &[&[(&str, u8)]] = &[
            &[("|", 7)],
            &[("&", 8)],
            &[
                ("==", 12),
                ("!=", 20),
                (">=", 15),
                ("<=", 16),
                (">", 13),
                ("<", 14),
            ],
            &[("++", 19), ("+", 2), ("-", 3)],
            &[("*", 4), ("/", 5), ("%", 6)],
        ];
        if level == LEVELS.len() {
            return self.calc_unary(p);
        }
        let mut left = self.calc_binary(p, level + 1)?;
        'outer: loop {
            p.ws();
            for (tok, op) in LEVELS[level] {
                let t: Vec<char> = tok.chars().collect();
                if p.s.get(p.i..p.i + t.len()) == Some(&t[..]) {
                    p.i += t.len();
                    let right = self.calc_binary(p, level + 1)?;
                    left = self.calc_apply(*op, vec![left, right])?;
                    continue 'outer;
                }
            }
            return Ok(left);
        }
    }

    fn calc_unary(&mut self, p: &mut CalcText) -> Result<EvalValue, EvalError> {
        p.ws();
        if p.eat('-') {
            let v = self.calc_unary(p)?;
            return self.calc_apply(3, vec![EvalValue::Int(0), v]);
        }
        if p.eat('(') {
            let v = self.calc_expr(p)?;
            if !p.eat(')') {
                return Err(calc_err("Calc: missing )"));
            }
            return Ok(v);
        }
        if p.eat('"') {
            let mut out = String::new();
            while let Some(&c) = p.s.get(p.i) {
                p.i += 1;
                if c == '"' {
                    return Ok(EvalValue::String(calc_name_bytes(&out)));
                }
                out.push(c);
            }
            return Err(calc_err("Calc: unterminated string"));
        }
        let start = p.i;
        while p
            .s
            .get(p.i)
            .is_some_and(|c| c.is_ascii_digit() || *c == '.')
        {
            p.i += 1;
        }
        if p.i > start {
            let t: String = p.s[start..p.i].iter().collect();
            return if t.contains('.') {
                t.parse::<f64>()
                    .map(EvalValue::Float)
                    .map_err(|_| calc_err("Calc: bad number"))
            } else {
                t.parse::<i64>()
                    .map(|v| EvalValue::Int(i64::from(v as i32)))
                    .map_err(|_| calc_err("Calc: bad number"))
            };
        }
        let name = p
            .ident()
            .ok_or_else(|| calc_err("Calc: expected a value"))?;
        if let Some(&(_, id)) = CALC_FUNC_NAMES
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(&name))
        {
            p.ws();
            let mut operands: Vec<Param> = Vec::new();
            let mut temp_names: Vec<Vec<u8>> = Vec::new();
            if p.eat('(') && !p.eat(')') {
                loop {
                    let save = p.i;
                    let lvalue = p.ident().filter(|_| {
                        p.ws();
                        matches!(p.s.get(p.i), Some(',') | Some(')'))
                    });
                    p.i = save;
                    let value = self.calc_expr(p)?;
                    match lvalue {
                        Some(n) => operands.push(Param {
                            type_id: PARAM_VAR,
                            value: ParamValue::StringBytes(calc_name_bytes(&n)),
                        }),
                        None => {
                            let tmp = format!("____calcarg{}", temp_names.len()).into_bytes();
                            self.temporaries.insert(tmp.clone(), value);
                            temp_names.push(tmp.clone());
                            operands.push(Param {
                                type_id: PARAM_VAR,
                                value: ParamValue::StringBytes(tmp),
                            });
                        }
                    }
                    if p.eat(')') {
                        break;
                    }
                    if !p.eat(',') {
                        for t in &temp_names {
                            self.temporaries.remove(t);
                        }
                        return Err(calc_err("Calc: expected , or )"));
                    }
                }
            }
            let entry = OpeData {
                type_id: OpeDataType::Func as u8,
                name: b"____calcfn".to_vec(),
                func: Some(id),
                operands,
            };
            let result = self.evaluate_entry(&entry);
            for t in &temp_names {
                self.temporaries.remove(t);
            }
            return result;
        }
        if name.eq_ignore_ascii_case("TRUE") {
            return Ok(EvalValue::Bool(true));
        }
        if name.eq_ignore_ascii_case("FALSE") {
            return Ok(EvalValue::Bool(false));
        }
        let key = calc_name_bytes(&name);
        let mut v = self.evaluate_param(&Param {
            type_id: PARAM_VAR,
            value: ParamValue::StringBytes(key),
        })?;
        let mut index: Vec<i64> = Vec::new();
        while p.eat('[') {
            let iv = self.calc_expr(p)?;
            index.push(crys_value_as_int(&iv));
            if !p.eat(']') {
                return Err(calc_err("Calc: missing ]"));
            }
        }
        if !index.is_empty() {
            v = calc_element(&v, &index);
        }
        Ok(v)
    }

    /// 二元运算：借用现有运算符实现（保证与脚本里的运算一致）。
    fn calc_apply(&mut self, op: u8, args: Vec<EvalValue>) -> Result<EvalValue, EvalError> {
        let names: Vec<Vec<u8>> = (0..args.len())
            .map(|i| format!("____calcop{i}").into_bytes())
            .collect();
        for (n, v) in names.iter().zip(args) {
            self.temporaries.insert(n.clone(), v);
        }
        let entry = OpeData {
            type_id: op,
            name: b"____calcres".to_vec(),
            func: None,
            operands: names
                .iter()
                .map(|n| Param {
                    type_id: PARAM_VAR,
                    value: ParamValue::StringBytes(n.clone()),
                })
                .collect(),
        };
        let result = self.evaluate_entry(&entry);
        for n in &names {
            self.temporaries.remove(n);
        }
        result
    }
}

#[allow(dead_code)]
struct DynCalcParser<'a, 'b> {
    src: &'a [u8],
    pos: usize,
    ctx: &'b mut EvalContext,
}

#[allow(dead_code)]
impl<'a, 'b> DynCalcParser<'a, 'b> {
    fn skip_ws(&mut self) {
        while self.pos < self.src.len()
            && matches!(self.src[self.pos], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.pos += 1;
        }
    }

    fn starts_with(&self, pat: &[u8]) -> bool {
        self.src[self.pos..].starts_with(pat)
    }

    fn eval_statement(&mut self) -> Result<EvalValue, EvalError> {
        self.skip_ws();
        if self.pos >= self.src.len() {
            return Ok(EvalValue::Null);
        }
        // 查找顶层赋值 '='（跳过 ==, !=, <=, >=, 引号内）
        let mut i = self.pos;
        let mut in_str = false;
        let mut depth = 0usize;
        let mut eq_pos = None;
        while i < self.src.len() {
            let b = self.src[i];
            if in_str {
                if b == b'"' {
                    in_str = false;
                } else if is_cp932_lead(b) && i + 1 < self.src.len() {
                    i += 2;
                    continue;
                }
                i += 1;
                continue;
            }
            if b == b'"' {
                in_str = true;
            } else if matches!(b, b'(' | b'[') {
                depth += 1;
            } else if matches!(b, b')' | b']') {
                depth = depth.saturating_sub(1);
            } else if b == b'=' && depth == 0 {
                let prev = i.checked_sub(1).and_then(|k| self.src.get(k)).copied();
                let next = self.src.get(i + 1).copied();
                if !matches!(prev, Some(b'!' | b'<' | b'>' | b'=')) && next != Some(b'=') {
                    eq_pos = Some(i);
                    break;
                }
            } else if is_cp932_lead(b) && i + 1 < self.src.len() {
                i += 2;
                continue;
            }
            i += 1;
        }
        if let Some(eq) = eq_pos {
            let lhs = trim_ascii_bytes(&self.src[self.pos..eq]).to_vec();
            self.pos = eq + 1;
            self.skip_ws();
            let val = if self.pos >= self.src.len() {
                EvalValue::String(Vec::new())
            } else {
                self.eval_concat()?
            };
            self.ctx.set(lhs, val.clone());
            Ok(val)
        } else {
            self.eval_concat()
        }
    }

    fn eval_concat(&mut self) -> Result<EvalValue, EvalError> {
        let mut cur = self.eval_add()?;
        loop {
            self.skip_ws();
            if self.starts_with(b"++") {
                self.pos += 2;
                let rhs = self.eval_add()?;
                let mut out = value_to_cp932_bytes(&cur)?;
                out.extend_from_slice(&value_to_cp932_bytes(&rhs)?);
                cur = EvalValue::String(out);
            } else {
                break;
            }
        }
        Ok(cur)
    }

    fn eval_add(&mut self) -> Result<EvalValue, EvalError> {
        let mut cur = self.eval_mul()?;
        loop {
            self.skip_ws();
            if self.starts_with(b"++") {
                break;
            }
            if self.starts_with(b"+") {
                self.pos += 1;
                let rhs = self.eval_mul()?;
                cur = EvalValue::Int(value_to_int_trunc(&cur)? + value_to_int_trunc(&rhs)?);
            } else if self.starts_with(b"-") {
                self.pos += 1;
                let rhs = self.eval_mul()?;
                cur = EvalValue::Int(value_to_int_trunc(&cur)? - value_to_int_trunc(&rhs)?);
            } else {
                break;
            }
        }
        Ok(cur)
    }

    fn eval_mul(&mut self) -> Result<EvalValue, EvalError> {
        let mut cur = self.eval_primary()?;
        loop {
            self.skip_ws();
            if self.starts_with(b"*") {
                self.pos += 1;
                let rhs = self.eval_primary()?;
                cur = EvalValue::Int(value_to_int_trunc(&cur)? * value_to_int_trunc(&rhs)?);
            } else if self.starts_with(b"/") {
                self.pos += 1;
                let rhs = self.eval_primary()?;
                let d = value_to_int_trunc(&rhs)?;
                if d == 0 {
                    return Err(EvalError::DivisionByZero);
                }
                cur = EvalValue::Int(value_to_int_trunc(&cur)? / d);
            } else {
                break;
            }
        }
        Ok(cur)
    }

    fn eval_primary(&mut self) -> Result<EvalValue, EvalError> {
        self.skip_ws();
        if self.pos >= self.src.len() {
            return Ok(EvalValue::Null);
        }
        let b = self.src[self.pos];
        if b == b'(' {
            self.pos += 1;
            let v = self.eval_concat()?;
            self.skip_ws();
            if self.starts_with(b")") {
                self.pos += 1;
            }
            return Ok(v);
        }
        if b == b'"' {
            self.pos += 1;
            let mut out = Vec::new();
            while self.pos < self.src.len() {
                let c = self.src[self.pos];
                if c == b'"' {
                    self.pos += 1;
                    break;
                }
                if is_cp932_lead(c) && self.pos + 1 < self.src.len() {
                    out.push(c);
                    out.push(self.src[self.pos + 1]);
                    self.pos += 2;
                } else {
                    out.push(c);
                    self.pos += 1;
                }
            }
            return Ok(EvalValue::String(out));
        }
        if b.is_ascii_digit()
            || (b == b'-'
                && self
                    .src
                    .get(self.pos + 1)
                    .is_some_and(|x| x.is_ascii_digit()))
        {
            let start = self.pos;
            if b == b'-' {
                self.pos += 1;
            }
            while self.pos < self.src.len() && self.src[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
            let num: i64 = std::str::from_utf8(&self.src[start..self.pos])
                .ok()
                .and_then(|t| t.parse().ok())
                .unwrap_or(0);
            return Ok(EvalValue::Int(num));
        }
        // 标识符（支持 Shift-JIS / ASCII / @ / _）
        let start = self.pos;
        while self.pos < self.src.len() {
            let c = self.src[self.pos];
            if is_cp932_lead(c) && self.pos + 1 < self.src.len() {
                self.pos += 2;
            } else if c.is_ascii_alphanumeric() || matches!(c, b'_' | b'@') {
                self.pos += 1;
            } else {
                break;
            }
        }
        let ident = self.src[start..self.pos].to_vec();
        self.skip_ws();
        if self.starts_with(b"(") {
            self.pos += 1;
            let mut args = Vec::new();
            loop {
                self.skip_ws();
                if self.starts_with(b")") || self.pos >= self.src.len() {
                    if self.starts_with(b")") {
                        self.pos += 1;
                    }
                    break;
                }
                args.push(self.eval_concat()?);
                self.skip_ws();
                if self.starts_with(b",") {
                    self.pos += 1;
                }
            }
            if ident == b"GetProp" && args.len() == 2 {
                let obj = expect_string(&args[0])?;
                return self.ctx.get_prop_value(obj, args[1].as_int()?);
            }
            if ident == b"Int" && !args.is_empty() {
                return Ok(EvalValue::Int(crys_value_as_int(&args[0])));
            }
            if ident == b"IntToStr" && !args.is_empty() {
                let number = crys_value_as_int(&args[0]);
                let width = args
                    .get(1)
                    .map_or(0, |value| crys_value_as_int(value))
                    .clamp(0, 32) as usize;

                let output = if number < 0 {
                    format!(
                        "-{:0width$}",
                        -(number as i64),
                        width = width.saturating_sub(1)
                    )
                } else {
                    format!("{number:0width$}")
                };

                return Ok(EvalValue::String(output.into_bytes()));
            }
            if ident == b"Exists" && args.len() == 1 {
                return Ok(EvalValue::Bool(
                    self.ctx.name_exists(expect_string(&args[0])?),
                ));
            }
            if ident == b"VarExists" && args.len() == 1 {
                return Ok(EvalValue::Bool(self.ctx.contains(expect_string(&args[0])?)));
            }
            return Ok(EvalValue::Int(0));
        }

        let mut val = self
            .ctx
            .get(&ident)
            .cloned()
            .ok_or_else(|| EvalError::UnknownVariable(ident.clone()))?;
        loop {
            self.skip_ws();
            if !self.starts_with(b"[") {
                break;
            }
            self.pos += 1;
            let idx = self.eval_concat()?.as_int()?;
            self.skip_ws();
            if self.starts_with(b"]") {
                self.pos += 1;
            }
            let u = usize::try_from(idx).map_err(|_| EvalError::InvalidArrayIndex(idx))?;
            val = match val {
                EvalValue::Array(items) => items
                    .get(u)
                    .cloned()
                    .ok_or(EvalError::InvalidArrayIndex(idx))?,
                _ => return Err(EvalError::InvalidArrayAccess),
            };
        }
        Ok(val)
    }
}

fn trim_ascii_bytes(mut b: &[u8]) -> &[u8] {
    while let Some(&first) = b.first() {
        if matches!(first, b' ' | b'\t' | b'\r' | b'\n') {
            b = &b[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = b.last() {
        if matches!(last, b' ' | b'\t' | b'\r' | b'\n') {
            b = &b[..b.len() - 1];
        } else {
            break;
        }
    }
    b
}

/// 菜单文本拆分：与 StringToArray 的默认规则一致（含 \r\n 按 \r\n，否则按 \n；丢弃末尾空项）。
/// 空文本没有项目（该规则尚无直接证据，见 menu_items 模块说明）。
fn split_menu_text(source: &[u8]) -> Vec<Vec<u8>> {
    if source.is_empty() {
        return Vec::new();
    }
    let delim: &[u8] = if source.windows(2).any(|w| w == b"\r\n") {
        b"\r\n"
    } else {
        b"\n"
    };
    let mut parts = split_cp932(source, delim);
    if parts.last().is_some_and(|p| p.is_empty()) {
        parts.pop();
    }
    parts
}

fn split_cp932(source: &[u8], delim: &[u8]) -> Vec<Vec<u8>> {
    if delim.is_empty() {
        return vec![source.to_vec()];
    }
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < source.len() {
        if source[i..].starts_with(delim) {
            out.push(source[start..i].to_vec());
            i += delim.len();
            start = i;
            continue;
        }
        i += if is_cp932_lead(source[i]) && i + 1 < source.len() {
            2
        } else {
            1
        };
    }
    out.push(source[start..].to_vec());
    out
}

#[cfg(test)]
mod extra_eval_tests {
    use super::*;

    fn op(type_id: u8, name: &[u8], func: Option<u8>, operands: Vec<Param>) -> OpeData {
        OpeData {
            type_id,
            name: name.to_vec(),
            func,
            operands,
        }
    }

    fn pvar(name: &[u8]) -> Param {
        Param {
            type_id: PARAM_VAR,
            value: ParamValue::StringBytes(name.to_vec()),
        }
    }

    fn pstr(s: &[u8]) -> Param {
        Param {
            type_id: PARAM_STR,
            value: ParamValue::StringBytes(s.to_vec()),
        }
    }

    fn pint(v: i32) -> Param {
        Param {
            type_id: PARAM_INT,
            value: ParamValue::Int(v),
        }
    }

    #[test]
    fn combo_str_coerces_int_and_float() {
        let mut ctx = EvalContext::new();
        ctx.set(b"no".to_vec(), EvalValue::Int(0));
        let p = LiveParser {
            entries: vec![op(
                OpeDataType::ComboStr as u8,
                b"out",
                None,
                vec![pstr(b"item"), pvar(b"no")],
            )],
        };
        assert_eq!(
            evaluate(&p, &mut ctx).unwrap(),
            EvalValue::String(b"item0".to_vec())
        );
    }

    #[test]
    fn plus_matches_crysirror_string_and_numeric_rules() {
        let run = |args: Vec<Param>| {
            let parser = LiveParser {
                entries: vec![op(OpeDataType::Plus as u8, b"out", None, args)],
            };
            let mut ctx = EvalContext::new();
            evaluate(&parser, &mut ctx).unwrap()
        };

        // Two strings concatenate even when both look numeric.
        assert_eq!(
            run(vec![pstr(b"12"), pstr(b"34")]),
            EvalValue::String(b"1234".to_vec())
        );

        // Empty/non-numeric string plus numeric falls back to concatenation.
        assert_eq!(
            run(vec![pstr(b""), pint(42)]),
            EvalValue::String(b"42".to_vec())
        );
        assert_eq!(
            run(vec![pstr(b"y"), pint(42)]),
            EvalValue::String(b"y42".to_vec())
        );

        // Numeric string plus numeric performs arithmetic.
        assert_eq!(run(vec![pstr(b"12"), pint(3)]), EvalValue::Int(15));
        assert_eq!(run(vec![pstr(b"1.5"), pint(2)]), EvalValue::Float(3.5));

        // Numeric-only arithmetic remains supported.
        assert_eq!(run(vec![pint(12), pint(3)]), EvalValue::Int(15));
    }

    #[test]
    fn plus_preserves_cp932_bytes_when_falling_back_to_string() {
        let mut expected = b"\\x82\\xa0".to_vec();
        expected.extend_from_slice(b"7");

        let parser = LiveParser {
            entries: vec![op(
                OpeDataType::Plus as u8,
                b"out",
                None,
                vec![pstr(b"\\x82\\xa0"), pint(7)],
            )],
        };
        let mut ctx = EvalContext::new();
        assert_eq!(
            evaluate(&parser, &mut ctx).unwrap(),
            EvalValue::String(expected)
        );
    }

    #[test]
    fn string_to_array_two_and_three_args_and_fill_mem() {
        let mut ctx = EvalContext::new();
        let p2 = LiveParser {
            entries: vec![op(
                OpeDataType::Func as u8,
                b"____0",
                Some(FUNC_STRING_TO_ARRAY),
                vec![pstr(b"a\r\nb\r\nc"), pvar(b"arr")],
            )],
        };
        evaluate(&p2, &mut ctx).unwrap();
        assert_eq!(
            ctx.get(b"arr"),
            Some(&EvalValue::Array(vec![
                EvalValue::String(b"a".to_vec()),
                EvalValue::String(b"b".to_vec()),
                EvalValue::String(b"c".to_vec()),
            ]))
        );

        let p_fill = LiveParser {
            entries: vec![op(
                OpeDataType::Func as u8,
                b"____0",
                Some(FUNC_FILL_MEM),
                vec![pvar(b"arr"), pint(42)],
            )],
        };
        evaluate(&p_fill, &mut ctx).unwrap();
        assert_eq!(
            ctx.get(b"arr"),
            Some(&EvalValue::Array(vec![
                EvalValue::Int(42),
                EvalValue::Int(42),
                EvalValue::Int(42)
            ]))
        );
    }

    #[test]
    fn int_to_str_int_and_string_of_char() {
        let mut ctx = EvalContext::new();
        let p = LiveParser {
            entries: vec![
                op(
                    OpeDataType::Func as u8,
                    b"s1",
                    Some(FUNC_INT_TO_STR),
                    vec![pint(123)],
                ),
                op(
                    OpeDataType::Func as u8,
                    b"n1",
                    Some(FUNC_INT),
                    vec![Param {
                        type_id: PARAM_FLOAT,
                        value: ParamValue::Float80([0, 0, 0, 0, 0, 0, 0, 0xc4, 0x04, 0x40]),
                    }],
                ),
                op(
                    OpeDataType::Func as u8,
                    b"rep",
                    Some(FUNC_STRING_OF_CHAR),
                    vec![pstr(b"x"), pint(3)],
                ),
            ],
        };
        evaluate(&p, &mut ctx).unwrap();
        assert_eq!(ctx.get(b"s1"), Some(&EvalValue::String(b"123".to_vec())));
        assert_eq!(ctx.get(b"n1"), Some(&EvalValue::Int(49)));
        assert_eq!(ctx.get(b"rep"), Some(&EvalValue::String(b"xxx".to_vec())));
    }

    #[test]
    fn dynamic_calc_assigns_variable_from_get_prop() {
        let mut ctx = EvalContext::new();
        ctx.register_object(b"edit0");
        ctx.set_object_property(b"edit0", 50, EvalValue::String(b"Mirai".to_vec()));
        let p = LiveParser {
            entries: vec![op(
                OpeDataType::Func as u8,
                b"____0",
                Some(FUNC_CALC),
                vec![pstr(b"hero = GetProp(\"edit0\", 50)")],
            )],
        };
        evaluate(&p, &mut ctx).unwrap();
        assert_eq!(
            ctx.get(b"hero"),
            Some(&EvalValue::String(b"Mirai".to_vec()))
        );
    }
}

// ---- Random(0x1A)：xorshift64*，种子可由宿主注入（原生测试固定、WebView 用 Math.random）----
const FUNC_RANDOM: u8 = 0x1A;
const RNG_DEFAULT_SEED: u64 = 0x9E37_79B9_7F4A_7C15;

thread_local! {
    static RNG_STATE: std::cell::Cell<u64> = std::cell::Cell::new(RNG_DEFAULT_SEED);
}

pub fn set_random_seed(seed: u64) {
    RNG_STATE.with(|c| c.set(if seed == 0 { RNG_DEFAULT_SEED } else { seed }));
}

/// Capture the exact current Random() generator state for GameSave.
pub fn snapshot_random_state() -> u64 {
    RNG_STATE.with(|c| c.get())
}

/// Restore a previously captured Random() generator state.
pub fn restore_random_state(state: u64) {
    RNG_STATE.with(|c| c.set(state));
}

/// Generate one deterministic sample in [0, 1), advancing RNG exactly once.
/// The upper 53 bits form an exactly representable f64 fraction.
fn next_random_unit() -> f64 {
    let out = RNG_STATE.with(|c| {
        let mut x = c.get();
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        c.set(x);
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    });
    (out >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
}

/// 返回 0..n-1；n <= 0 返回 0。
fn next_random_below(n: i64) -> i64 {
    if n <= 0 {
        return 0;
    }
    let out = RNG_STATE.with(|c| {
        let mut x = c.get();
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        c.set(x);
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    });
    (((out as u128) * (n as u128)) >> 64) as i64
}

// ---- CrySirror floating-point math functions ----
// 0x27..0x2E: Sin/Cos/Tan/ArcSin/ArcCos/ArcTan/ArcTan2/Hypot
// 0x31: Fabs; 0x80..0x81: Fmin/Fmax.
fn float_math_function(function: u8, args: &[EvalValue]) -> Result<EvalValue, EvalError> {
    // CrySirror f(i)：任意类型经 Value::as_float() 转换；缺参报错，多余参数忽略。
    let unary = matches!(function, 0x27..=0x2C | 0x31);
    crys_require_arg(function, args, if unary { 0 } else { 1 })?;

    let a = crys_value_as_float(&args[0]);
    let result = match function {
        0x27 => a.sin(),
        0x28 => a.cos(),
        0x29 => a.tan(),
        0x2A => a.asin(),
        0x2B => a.acos(),
        0x2C => a.atan(),
        0x2D => a.atan2(crys_value_as_float(&args[1])),
        0x2E => a.hypot(crys_value_as_float(&args[1])),
        0x31 => a.abs(),
        0x80 => a.min(crys_value_as_float(&args[1])),
        0x81 => a.max(crys_value_as_float(&args[1])),
        _ => return Err(EvalError::MissingFunctionId),
    };

    Ok(EvalValue::Float(result))
}

// ---- Abs(0x30) / TrimArray(0xA5) ----
const FUNC_ABS: u8 = 0x30;
const FUNC_TRIM_ARRAY: u8 = 0xA5;

// Abs：使用 CrySirror Value::as_int() 转为 i32，再执行 wrapping_abs()，返回 Int。
fn abs_function(function: u8, args: &[EvalValue]) -> Result<EvalValue, EvalError> {
    crys_require_arg(function, args, 0)?;
    let value = crys_value_as_int(&args[0]) as i32;
    Ok(EvalValue::Int(i64::from(value.wrapping_abs())))
}

// TrimArray：去掉最外层数组尾部的 Null / 空字符串（保守语义，待语料确认）。
fn trim_array_function(function: u8, args: &[EvalValue]) -> Result<EvalValue, EvalError> {
    require_function_count(function, args, 1, "one")?;

    // 上游 Value::as_array：
    // Array 原样复制；空字符串变成空数组；其他标量包装为单元素数组。
    let mut items = match &args[0] {
        EvalValue::Array(items) => items.clone(),
        EvalValue::String(bytes) if bytes.is_empty() => Vec::new(),
        other => vec![other.clone()],
    };

    // 上游 Value::as_str：
    // Null 在本地模型中按空字符串处理；
    // 数组元素按 CRLF 连接，因此空数组和单个空元素表示为空，
    // 两个及以上元素之间的 CRLF 则使字符串非空。
    items.retain(|value| !eval_value_as_str_is_empty(value));

    Ok(EvalValue::Array(items))
}

fn eval_value_as_str_is_empty(value: &EvalValue) -> bool {
    match value {
        EvalValue::Null => true,
        EvalValue::String(bytes) => bytes.is_empty(),
        EvalValue::Array(items) => match items.as_slice() {
            [] => true,
            [only] => eval_value_as_str_is_empty(only),
            _ => false,
        },
        // Int、Float、Bool、Float80 的字符串表示均非空。
        _ => false,
    }
}

#[cfg(test)]
mod func_math_tests {
    use super::*;

    #[test]
    fn equal_matches_int_with_param_flag_bool() {
        let mut ctx = EvalContext::default();
        ctx.set(
            b"@KeyPush".to_vec(),
            EvalValue::Array(vec![
                EvalValue::Int(0),
                EvalValue::Int(1),
                EvalValue::Int(2),
            ]),
        );
        let mk_eq = |idx: i32, flag: u8| LiveParser {
            entries: vec![
                OpeData {
                    type_id: 10,
                    name: b"____d_0".to_vec(),
                    func: None,
                    operands: vec![
                        Param {
                            type_id: PARAM_VAR,
                            value: ParamValue::StringBytes(b"@KeyPush".to_vec()),
                        },
                        Param {
                            type_id: PARAM_INT,
                            value: ParamValue::Int(idx),
                        },
                    ],
                },
                OpeData {
                    type_id: 12,
                    name: b"____1".to_vec(),
                    func: None,
                    operands: vec![
                        Param {
                            type_id: PARAM_VAR,
                            value: ParamValue::StringBytes(b"____d_0".to_vec()),
                        },
                        Param {
                            type_id: PARAM_FLAG,
                            value: ParamValue::Flag(flag),
                        },
                    ],
                },
                OpeData {
                    type_id: 1,
                    name: b"____arg".to_vec(),
                    func: None,
                    operands: vec![Param {
                        type_id: PARAM_VAR,
                        value: ParamValue::StringBytes(b"____1".to_vec()),
                    }],
                },
            ],
        };
        assert!(evaluate_bool(&mk_eq(1, 1), &mut ctx).unwrap());
        assert!(evaluate_bool(&mk_eq(0, 0), &mut ctx).unwrap());
        assert!(!evaluate_bool(&mk_eq(2, 1), &mut ctx).unwrap());
    }

    #[test]
    fn abs_matches_crysirror_i32_wrapping_conversion() {
        assert_eq!(
            abs_function(FUNC_ABS, &[EvalValue::Int(-5)]).unwrap(),
            EvalValue::Int(5)
        );
        assert_eq!(
            abs_function(FUNC_ABS, &[EvalValue::Int(7)]).unwrap(),
            EvalValue::Int(7)
        );
        assert_eq!(
            abs_function(FUNC_ABS, &[EvalValue::Int(i64::MIN)]).unwrap(),
            EvalValue::Int(0)
        );
        assert_eq!(
            abs_function(FUNC_ABS, &[EvalValue::Float(-2.5)]).unwrap(),
            EvalValue::Int(2)
        );
        assert_eq!(
            abs_function(FUNC_ABS, &[EvalValue::String(b"-12".to_vec())]).unwrap(),
            EvalValue::Int(12)
        );
        assert_eq!(
            abs_function(
                FUNC_ABS,
                &[
                    EvalValue::Float80([0, 0, 0, 0, 0, 0, 0, 0xc4, 0x04, 0x40]),
                    EvalValue::Int(999),
                ]
            )
            .unwrap(),
            EvalValue::Int(49)
        );
        assert!(abs_function(FUNC_ABS, &[]).is_err());
    }

    #[test]
    fn crysirror_float_math_unary_functions() {
        let cases = [
            (0x27, 0.5_f64.sin()),
            (0x28, 0.5_f64.cos()),
            (0x29, 0.5_f64.tan()),
            (0x2A, 0.5_f64.asin()),
            (0x2B, 0.5_f64.acos()),
            (0x2C, 0.5_f64.atan()),
            (0x31, 2.5_f64),
        ];

        for (function, expected) in cases {
            let actual = float_math_function(
                function,
                &[EvalValue::Float(if function == 0x31 { -2.5 } else { 0.5 })],
            )
            .unwrap();

            match actual {
                EvalValue::Float(value) => {
                    assert!((value - expected).abs() < 1e-12, "function {function:#04x}");
                }
                other => panic!("function {function:#04x} returned {other:?}, expected Float"),
            }
        }
    }

    #[test]
    fn crysirror_float_math_binary_functions() {
        assert_eq!(
            float_math_function(0x2D, &[EvalValue::Float(1.0), EvalValue::Float(2.0)],).unwrap(),
            EvalValue::Float(1.0_f64.atan2(2.0)),
        );

        assert_eq!(
            float_math_function(0x2E, &[EvalValue::Float(3.0), EvalValue::Float(4.0)],).unwrap(),
            EvalValue::Float(5.0),
        );

        assert_eq!(
            float_math_function(0x80, &[EvalValue::Float(3.5), EvalValue::Int(2)],).unwrap(),
            EvalValue::Float(2.0),
        );

        assert_eq!(
            float_math_function(0x81, &[EvalValue::Int(3), EvalValue::Float(4.5)],).unwrap(),
            EvalValue::Float(4.5),
        );
    }

    #[test]
    fn crysirror_float_math_rejects_missing_arguments() {
        for function in [0x27, 0x28, 0x29, 0x2A, 0x2B, 0x2C, 0x31] {
            assert!(float_math_function(function, &[]).is_err());
        }
        for function in [0x2D, 0x2E, 0x80, 0x81] {
            assert!(float_math_function(function, &[EvalValue::Int(1)]).is_err());
        }
    }

    #[test]
    fn trim_array_removes_every_empty_string_element() {
        let input = EvalValue::Array(vec![
            EvalValue::String(b"a".to_vec()),
            EvalValue::String(Vec::new()),
            EvalValue::String(b"b".to_vec()),
            EvalValue::String(Vec::new()),
            EvalValue::Null,
            EvalValue::Int(7),
            EvalValue::Bool(false),
            EvalValue::Array(Vec::new()),
            EvalValue::Array(vec![EvalValue::String(Vec::new())]),
            EvalValue::Array(vec![
                EvalValue::String(Vec::new()),
                EvalValue::String(Vec::new()),
            ]),
        ]);

        let out = trim_array_function(FUNC_TRIM_ARRAY, &[input]).unwrap();
        assert_eq!(
            out,
            EvalValue::Array(vec![
                EvalValue::String(b"a".to_vec()),
                EvalValue::String(b"b".to_vec()),
                EvalValue::Int(7),
                EvalValue::Bool(false),
                EvalValue::Array(vec![
                    EvalValue::String(Vec::new()),
                    EvalValue::String(Vec::new()),
                ]),
            ])
        );
    }

    #[test]
    fn trim_array_converts_empty_string_and_scalar_like_upstream() {
        assert_eq!(
            trim_array_function(FUNC_TRIM_ARRAY, &[EvalValue::String(Vec::new())]).unwrap(),
            EvalValue::Array(Vec::new())
        );

        assert_eq!(
            trim_array_function(FUNC_TRIM_ARRAY, &[EvalValue::Int(7)]).unwrap(),
            EvalValue::Array(vec![EvalValue::Int(7)])
        );

        assert_eq!(
            trim_array_function(FUNC_TRIM_ARRAY, &[EvalValue::Array(Vec::new())]).unwrap(),
            EvalValue::Array(Vec::new())
        );
    }

    #[test]
    fn trim_array_special_dispatch_writes_back_original_variable() {
        let p = LiveParser {
            entries: vec![OpeData {
                type_id: 11,
                name: b"____trim_result".to_vec(),
                func: Some(FUNC_TRIM_ARRAY),
                operands: vec![Param {
                    type_id: PARAM_VAR,
                    value: ParamValue::StringBytes(b"items".to_vec()),
                }],
            }],
        };

        let mut ctx = EvalContext::new();
        ctx.set(
            b"items".to_vec(),
            EvalValue::Array(vec![
                EvalValue::String(b"left".to_vec()),
                EvalValue::String(Vec::new()),
                EvalValue::String(b"right".to_vec()),
            ]),
        );

        let result = evaluate(&p, &mut ctx).unwrap();

        assert_eq!(result, EvalValue::Bool(true));
        assert_eq!(
            ctx.get(b"items"),
            Some(&EvalValue::Array(vec![
                EvalValue::String(b"left".to_vec()),
                EvalValue::String(b"right".to_vec()),
            ]))
        );
    }

    #[test]
    fn random_is_in_range_and_seed_deterministic() {
        set_random_seed(12345);
        let a: Vec<i64> = (0..200).map(|_| next_random_below(10)).collect();
        set_random_seed(12345);
        let b: Vec<i64> = (0..200).map(|_| next_random_below(10)).collect();
        assert_eq!(a, b);
        assert!(a.iter().all(|v| (0..10).contains(v)));
        for bucket in 0..10 {
            assert!(a.contains(&bucket), "bucket {} never hit", bucket);
        }
        assert_eq!(next_random_below(0), 0);
        assert_eq!(next_random_below(-3), 0);
        assert_eq!(next_random_below(1), 0);

        set_random_seed(98765);
        let _ = next_random_below(1000);
        let saved = snapshot_random_state();
        let expected_next = next_random_below(1000);
        restore_random_state(saved);
        assert_eq!(next_random_below(1000), expected_next);
    }
}

// DBDeleteTable follows CrySirror Value::as_str(), not expect_string().
// Keep this conversion local: plus_to_string_bytes() uses a different
// array separator, and value_to_cp932_bytes() formats Bool as 1/0.
fn db_delete_table_name_bytes(value: &EvalValue) -> Vec<u8> {
    fn float_as_string(v: f64) -> String {
        if v.fract() == 0.0 && v.abs() < 1e15 {
            format!("{}", v as i64)
        } else {
            format!("{v}")
        }
    }

    match value {
        EvalValue::String(bytes) => bytes.clone(),
        EvalValue::Int(v) => v.to_string().into_bytes(),
        EvalValue::Float(v) => float_as_string(*v).into_bytes(),
        EvalValue::Float80(raw) => float_as_string(float80_to_f64(raw)).into_bytes(),
        EvalValue::Bool(true) => b"TRUE".to_vec(),
        EvalValue::Bool(false) => b"FALSE".to_vec(),
        // EvalValue::Null is a local runtime extension; CrySirror has no
        // corresponding Value variant. Preserve the local empty-string rule.
        EvalValue::Null => Vec::new(),
        EvalValue::Array(values) => {
            let mut out = Vec::new();
            for (index, item) in values.iter().enumerate() {
                if index != 0 {
                    out.extend_from_slice(b"\r\n");
                }
                out.extend_from_slice(&db_delete_table_name_bytes(item));
            }
            out
        }
    }
}

fn db_insert_value(value: &EvalValue) -> crate::memory_db::DbValue {
    use crate::memory_db::DbValue;

    match value {
        EvalValue::Null => DbValue::Null,
        EvalValue::Bool(v) => DbValue::Bool(*v),
        EvalValue::Int(v) => DbValue::Int(*v),
        EvalValue::Float(v) => DbValue::Float(*v),
        EvalValue::Float80(raw) => DbValue::Float(float80_to_f64(raw)),
        EvalValue::String(v) => DbValue::String(v.clone()),
        EvalValue::Array(v) => DbValue::Array(v.iter().map(db_insert_value).collect()),
    }
}

// ---- DB* 内存数据库：语料实际用到的 6 个（逻辑在 memory_db.rs）----
fn db_function(function: u8, args: &[EvalValue]) -> Result<EvalValue, EvalError> {
    match function {
        0x57 => {
            if !(1..=2).contains(&args.len()) {
                return Err(EvalError::InvalidFunctionArguments {
                    function,
                    expected: "one or two",
                    actual: args.len(),
                });
            }

            let name = expect_string(&args[0])?;
            let status = match args.get(1) {
                Some(value) => value.truthy(),
                None => false,
            };

            crate::memory_db::create_table_with_status(name, status);
            Ok(EvalValue::Bool(true))
        }
        0x58 => {
            require_function_count(function, args, 1, "one")?;
            Ok(EvalValue::Bool(crate::memory_db::set_active(
                expect_string(&args[0])?,
            )))
        }
        0x59 => {
            // 上游 DBAddField: s(0), n(1), optional size(2)。
            let name = args
                .first()
                .map(db_delete_table_name_bytes)
                .unwrap_or_default();
            let type_code = args.get(1).map(db_set_rec_no_value_to_int).unwrap_or(0);
            let size = args.get(2).map(db_set_rec_no_value_to_int).unwrap_or(80);

            let added = crate::memory_db::db_add_field(&name, type_code, size)
                .map_err(EvalError::DatabaseError)?;
            Ok(EvalValue::Bool(added))
        }
        0x61 => {
            let field = args
                .first()
                .map(db_delete_table_name_bytes)
                .unwrap_or_default();
            let value = crate::memory_db::db_get_str(&field).map_err(EvalError::DatabaseError)?;
            let decoded = encoding_rs::SHIFT_JIS.decode_without_bom_handling(&value).0;
            let trimmed = decoded.trim();
            Ok(EvalValue::Bool(
                !trimmed.is_empty() && trimmed != "0" && !trimmed.eq_ignore_ascii_case("false"),
            ))
        }
        0x62 | 0x64 | 0x5E | 0x60 => {
            // CrySirror 将四种 DBSet* 全部按 Value::as_str() 处理。
            let field = args
                .first()
                .map(db_delete_table_name_bytes)
                .unwrap_or_default();
            let value = args
                .get(1)
                .map(db_delete_table_name_bytes)
                .unwrap_or_default();

            crate::memory_db::db_set_field(&field, &value).map_err(EvalError::DatabaseError)?;
            Ok(EvalValue::Bool(true))
        }
        0x63 => {
            let field = args
                .first()
                .map(db_delete_table_name_bytes)
                .unwrap_or_default();
            crate::memory_db::db_get_str(&field)
                .map(EvalValue::String)
                .map_err(EvalError::DatabaseError)
        }
        0x5B => {
            let values = args.iter().map(db_insert_value).collect::<Vec<_>>();
            crate::memory_db::db_insert(&values)
                .map(EvalValue::Bool)
                .map_err(EvalError::DatabaseError)
        }
        0x5C => crate::memory_db::db_delete()
            .map(EvalValue::Bool)
            .map_err(EvalError::DatabaseError),
        0x5A => {
            require_function_count(function, args, 1, "one")?;
            Ok(EvalValue::Bool(crate::memory_db::set_rec_no(
                db_set_rec_no_value_to_int(&args[0]),
            )))
        }
        0x5D => {
            require_function_count(function, args, 1, "one")?;
            let field = db_delete_table_name_bytes(&args[0]);
            Ok(EvalValue::Int(crate::memory_db::get_int(&field)))
        }
        0x5F => {
            require_function_count(function, args, 1, "one")?;
            let field = db_delete_table_name_bytes(&args[0]);
            Ok(EvalValue::Float(crate::memory_db::get_float(&field)))
        }
        0x6A => {
            let values = args.iter().map(db_insert_value).collect::<Vec<_>>();
            crate::memory_db::db_locate(&values)
                .map(EvalValue::Bool)
                .map_err(EvalError::DatabaseError)
        }
        0x6C | 0x6E | 0x70 | 0x72 => {
            let values = args.iter().map(db_insert_value).collect::<Vec<_>>();
            let value = crate::memory_db::db_direct_get(function, &values)
                .map_err(EvalError::DatabaseError)?;

            match value {
                crate::memory_db::DbValue::Int(v) => Ok(EvalValue::Int(v)),
                crate::memory_db::DbValue::Float(v) => Ok(EvalValue::Float(v)),
                crate::memory_db::DbValue::Bool(v) => Ok(EvalValue::Bool(v)),
                crate::memory_db::DbValue::String(v) => Ok(EvalValue::String(v)),
                _ => Err(EvalError::DatabaseError("invalid DBDirectGet result")),
            }
        }
        0x6D | 0x6F | 0x71 | 0x73 => {
            let values = args.iter().map(db_insert_value).collect::<Vec<_>>();
            crate::memory_db::db_direct_set(function, &values)
                .map(EvalValue::Bool)
                .map_err(EvalError::DatabaseError)
        }
        0x74 | 0x76 | 0x77 => {
            let name = args
                .first()
                .map(db_delete_table_name_bytes)
                .unwrap_or_default();
            let criteria = args.iter().skip(1).map(db_insert_value).collect::<Vec<_>>();
            crate::memory_db::db_copy_table(function, &name, &criteria)
                .map(EvalValue::Bool)
                .map_err(EvalError::DatabaseError)
        }
        0x79 => {
            let values = args.iter().map(db_insert_value).collect::<Vec<_>>();
            crate::memory_db::db_sort(&values)
                .map(EvalValue::Bool)
                .map_err(EvalError::DatabaseError)
        }
        0x6B => {
            require_function_count(function, args, 1, "one")?;
            Ok(EvalValue::Bool(crate::memory_db::load_tsv(expect_string(
                &args[0],
            )?)))
        }
        0x75 => {
            if args.len() > 1 {
                return Err(EvalError::InvalidFunctionArguments {
                    function,
                    expected: "zero or one",
                    actual: args.len(),
                });
            }

            let deleted = if args.is_empty() {
                crate::memory_db::delete_active_table()
            } else {
                let name = db_delete_table_name_bytes(&args[0]);
                crate::memory_db::delete_table(&name)
            };
            Ok(EvalValue::Bool(deleted))
        }
        0x65 => {
            let name = args.first().map(db_delete_table_name_bytes);
            Ok(EvalValue::Int(crate::memory_db::db_record_count(
                name.as_deref(),
            )))
        }
        0x66..=0x69 => crate::memory_db::db_find_record(function)
            .map(EvalValue::Bool)
            .map_err(EvalError::DatabaseError),
        0x78 => {
            crate::memory_db::db_clear_table();
            Ok(EvalValue::Bool(true))
        }
        0x7A => Ok(EvalValue::String(
            crate::memory_db::active_table_name().unwrap_or_default(),
        )),
        0x7B => {
            let name = args.first().map(db_delete_table_name_bytes);
            Ok(EvalValue::Int(crate::memory_db::db_get_rec_no(
                name.as_deref(),
            )))
        }
        0x7C => {
            let name = args.first().map(db_delete_table_name_bytes);
            Ok(EvalValue::Bool(crate::memory_db::db_clear_record(
                name.as_deref(),
            )))
        }
        0x9F => {
            require_function_count(function, args, 0, "zero")?;
            let count = i64::try_from(crate::memory_db::table_count())
                .map_err(|_| EvalError::InvalidArrayAccess)?;
            Ok(EvalValue::Int(count))
        }
        _ => Ok(EvalValue::Int(0)),
    }
}

// ---- UI 宿主函数：SetCheck / GetCheck / SetEnabled / History / SetSelected ----
// 参数形态来自无头 trace：SetCheck/SetEnabled/SetVisible/SetSelected 为 (菜单名, 项名, 开关)，
// GetCheck(menu,item)；GetHistoryCount(style)；SetHistoryMaxCount(style,n)。
// 对齐 CrySirror：字符串参数一律 as_str()，数值参数 as_int()，缺参报错、多余参数忽略。
// 返回值类型（Int 0/1）沿用本项目既有约定，见 docs/function-matrix-C.md 的 D-6。
fn host_ui_function(function: u8, args: &[EvalValue]) -> Result<EvalValue, EvalError> {
    match function {
        0x18 => {
            crys_require_arg(function, args, 1)?;
            let menu = &crys_value_as_str(&args[0]);
            let item = &crys_value_as_str(&args[1]);
            Ok(EvalValue::Bool(
                crate::host_ui::is_checked(menu, item).unwrap_or(false),
            ))
        }
        0x19 => {
            crys_require_arg(function, args, 2)?;
            let menu = &crys_value_as_str(&args[0]);
            let item = &crys_value_as_str(&args[1]);
            let on = args[2].truthy();
            crate::host_ui::set_check(menu, item, on);
            Ok(EvalValue::Bool(true))
        }
        0x83 | 0x8C => {
            crys_require_arg(function, args, 1)?;
            let menu = &crys_value_as_str(&args[0]);
            let item = &crys_value_as_str(&args[1]);
            let value = if function == 0x83 {
                crate::host_ui::is_enabled(menu, item).unwrap_or(true)
            } else {
                crate::host_ui::is_visible(menu, item).unwrap_or(true)
            };
            Ok(EvalValue::Int(if value { 1 } else { 0 }))
        }
        0x84 | 0x8D | 0x93 => {
            crys_require_arg(function, args, 2)?;
            let menu = &crys_value_as_str(&args[0]);
            let item = &crys_value_as_str(&args[1]);
            let on = crys_value_as_int(&args[2]) != 0;
            match function {
                0x84 => crate::host_ui::set_enabled(menu, item, on),
                0x8D => crate::host_ui::set_visible(menu, item, on),
                0x93 => crate::host_ui::set_selected(menu, item, on),
                _ => unreachable!(),
            }
            Ok(EvalValue::Int(0))
        }
        0x8E => {
            crys_require_arg(function, args, 0)?;
            Ok(EvalValue::Int(crate::host_ui::history_count(
                &crys_value_as_str(&args[0]),
            )))
        }
        // CrySirror: histories.get(style).map_or(0, |history| history.max_pages).
        // A style with no configured history limit therefore reports zero.
        0x8F => {
            crys_require_arg(function, args, 0)?;
            Ok(EvalValue::Int(
                crate::host_ui::history_max(&crys_value_as_str(&args[0])).unwrap_or(0),
            ))
        }
        0x90 => {
            crys_require_arg(function, args, 1)?;
            let style = &crys_value_as_str(&args[0]);
            crate::host_ui::set_history_max(style, crys_value_as_int(&args[1]));
            Ok(EvalValue::Int(0))
        }
        _ => Ok(EvalValue::Int(0)),
    }
}

#[cfg(test)]
mod host_ui_tests {
    use super::*;

    fn s(b: &[u8]) -> EvalValue {
        EvalValue::String(b.to_vec())
    }

    #[test]
    fn set_enabled_and_selected_record_state() {
        let r = host_ui_function(0x84, &[s(b"menu_a"), s(b"item_a"), EvalValue::Bool(false)]);
        assert_eq!(r.unwrap(), EvalValue::Int(0));
        assert_eq!(
            crate::host_ui::is_enabled(b"menu_a", b"item_a"),
            Some(false)
        );
        assert_eq!(
            host_ui_function(0x83, &[s(b"menu_a"), s(b"item_a")]).unwrap(),
            EvalValue::Int(0)
        );
        assert_eq!(
            host_ui_function(0x83, &[s(b"menu_a"), s(b"unset")]).unwrap(),
            EvalValue::Int(1)
        );

        host_ui_function(0x8D, &[s(b"menu_a"), s(b"item_c"), EvalValue::Int(0)]).unwrap();
        assert_eq!(
            crate::host_ui::is_visible(b"menu_a", b"item_c"),
            Some(false)
        );
        assert_eq!(
            host_ui_function(0x8C, &[s(b"menu_a"), s(b"item_c")]).unwrap(),
            EvalValue::Int(0)
        );
        assert_eq!(
            host_ui_function(0x8C, &[s(b"menu_a"), s(b"unset")]).unwrap(),
            EvalValue::Int(1)
        );

        host_ui_function(0x93, &[s(b"menu_a"), s(b"item_b"), EvalValue::Bool(true)]).unwrap();
        assert_eq!(
            crate::host_ui::is_selected(b"menu_a", b"item_b"),
            Some(true)
        );

        assert_eq!(
            host_ui_function(0x19, &[s(b"menu_a"), s(b"item_c"), EvalValue::Bool(true)]).unwrap(),
            EvalValue::Bool(true)
        );
        assert_eq!(
            host_ui_function(0x18, &[s(b"menu_a"), s(b"item_c")]).unwrap(),
            EvalValue::Bool(true)
        );
        assert_eq!(
            host_ui_function(0x18, &[s(b"menu_a"), s(b"unset")]).unwrap(),
            EvalValue::Bool(false)
        );
        assert_eq!(crate::host_ui::is_selected(b"menu_a", b"item_c"), None);
    }

    #[test]
    fn history_max_accepts_float_and_count_starts_zero() {
        let style = [40u8, 149, 87, 143, 128, 41]; // (標準) CP932
        host_ui_function(0x90, &[s(&style), EvalValue::Float(46.15384615384615)]).unwrap();
        assert_eq!(crate::host_ui::history_max(&style), Some(46));
        assert_eq!(
            host_ui_function(0x8E, &[s(&style)]).unwrap(),
            EvalValue::Int(0)
        );
    }

    #[test]
    fn get_history_max_count_matches_crysirror_default_and_setter() {
        crate::host_ui::reset();
        let style = [40u8, 149, 87, 143, 128, 41]; // (標準) CP932

        assert_eq!(
            host_ui_function(0x8F, &[s(&style)]).unwrap(),
            EvalValue::Int(0)
        );
        host_ui_function(0x90, &[s(&style), EvalValue::Float(46.15384615384615)]).unwrap();
        assert_eq!(
            host_ui_function(0x8F, &[s(&style)]).unwrap(),
            EvalValue::Int(46)
        );
        host_ui_function(0x90, &[s(&style), EvalValue::Int(12)]).unwrap();
        assert_eq!(
            host_ui_function(0x8F, &[s(&style)]).unwrap(),
            EvalValue::Int(12)
        );
    }

    #[test]
    fn ui_functions_reject_missing_arguments_and_ignore_extras() {
        assert!(host_ui_function(0x18, &[s(b"m")]).is_err());
        assert!(host_ui_function(0x19, &[s(b"m"), s(b"i")]).is_err());
        assert!(host_ui_function(0x18, &[s(b"m")]).is_err());
        assert!(host_ui_function(0x19, &[s(b"m"), s(b"i")]).is_err());
        assert!(host_ui_function(0x84, &[s(b"m")]).is_err());
        assert!(host_ui_function(0x8E, &[]).is_err());
        assert!(host_ui_function(0x8F, &[]).is_err());
        // CrySirror 忽略多余参数。
        assert!(host_ui_function(0x8F, &[s(b"style"), EvalValue::Int(2)]).is_ok());
    }
}

// ---- 纯字符串/数值函数 (CompareText/Pos/JPos/Trim/IndexOfStr/Float/UpperCase/
// ExtractFileName/ExtractFileExt/ChangeFileExt/StringReplace/Chr/Ord) ----
// 语义取自 Delphi 同名函数 + 语料用法；StringReplace 的 flag、Trim 是否含全角空格尚未用真实引擎核实。
// CP932 里 0x5C/0x41-0x7A 等可作为双字节尾字节，所以所有查找都按字符边界走，不能直接按字节扫。
mod str_func {
    use super::*;

    fn s_arg<'a>(function: u8, args: &'a [EvalValue], i: usize) -> Result<&'a [u8], EvalError> {
        match args.get(i) {
            Some(EvalValue::String(b)) => Ok(b),
            Some(other) => Err(EvalError::TypeMismatch {
                expected: "string",
                actual: value_type(other),
            }),
            None => Err(EvalError::InvalidFunctionArguments {
                function,
                expected: "more arguments",
                actual: args.len(),
            }),
        }
    }

    /// 在字符边界上找 needle，返回字节偏移（0 基）。
    fn find_at_boundary(hay: &[u8], needle: &[u8], from_char: usize) -> Option<usize> {
        if needle.is_empty() {
            return None;
        }
        let offs = cp932_character_offsets(hay);
        for &o in offs.iter().skip(from_char) {
            if o < hay.len() && hay[o..].starts_with(needle) {
                return Some(o);
            }
        }
        None
    }

    fn upper(bytes: &[u8]) -> Vec<u8> {
        let offs = cp932_character_offsets(bytes);
        let mut out = bytes.to_vec();
        for w in offs.windows(2) {
            if w[1] - w[0] == 1 {
                out[w[0]] = out[w[0]].to_ascii_uppercase();
            }
        }
        out
    }

    // 与 CrySirror str.to_ascii_lowercase() 对齐：
    // 只转换 CP932 解码后属于 ASCII 的单字节字符，不碰双字节字符的尾字节。
    fn lower_ascii(bytes: &[u8]) -> Vec<u8> {
        let offs = cp932_character_offsets(bytes);
        let mut out = bytes.to_vec();
        for w in offs.windows(2) {
            if w[1] - w[0] == 1 {
                out[w[0]] = out[w[0]].to_ascii_lowercase();
            }
        }
        out
    }

    /// 最后一个路径分隔符（\ / :）之后的字节偏移；没有则 0。
    fn name_start(path: &[u8]) -> usize {
        let offs = cp932_character_offsets(path);
        let mut start = 0;
        for w in offs.windows(2) {
            if w[1] - w[0] == 1 && matches!(path[w[0]], b'\\' | b'/' | b':') {
                start = w[1];
            }
        }
        start
    }

    /// 扩展名起点（最后一个 '.' 且在文件名部分内，含点）；没有则 None。
    fn ext_start(path: &[u8]) -> Option<usize> {
        let ns = name_start(path);
        let offs = cp932_character_offsets(path);
        let mut found = None;
        for w in offs.windows(2) {
            if w[0] >= ns && w[1] - w[0] == 1 && path[w[0]] == b'.' {
                found = Some(w[0]);
            }
        }
        found
    }

    /// CrySirror replace_text(): replacement happens on decoded Shift-JIS text.
    /// Case-insensitive matching follows Unicode uppercase expansion while only
    /// accepting boundaries that map back to original character boundaries.
    fn crys_replace_text(
        source: &[u8],
        old: &[u8],
        new: &[u8],
        all: bool,
        insensitive: bool,
    ) -> Vec<u8> {
        if old.is_empty() {
            return source.to_vec();
        }

        let text = encoding_rs::SHIFT_JIS
            .decode_without_bom_handling(source)
            .0
            .into_owned();
        let old_text = encoding_rs::SHIFT_JIS
            .decode_without_bom_handling(old)
            .0
            .into_owned();
        let new_text = encoding_rs::SHIFT_JIS
            .decode_without_bom_handling(new)
            .0
            .into_owned();

        let max = if all { usize::MAX } else { 1 };

        let replaced = if !insensitive {
            text.replacen(&old_text, &new_text, max)
        } else {
            let mut folded = String::new();
            let mut boundaries = Vec::with_capacity(text.len().min(4096));

            for (offset, ch) in text.char_indices() {
                boundaries.push((folded.len(), offset));
                folded.extend(ch.to_uppercase());
            }
            boundaries.push((folded.len(), text.len()));

            let needle = old_text.to_uppercase();
            let original = |index: usize| {
                boundaries
                    .binary_search_by_key(&index, |entry| entry.0)
                    .ok()
                    .map(|i| boundaries[i].1)
            };

            let mut output = String::new();
            let mut last = 0;

            for (start, end) in folded
                .match_indices(&needle)
                .filter_map(|(i, matched)| Some((original(i)?, original(i + matched.len())?)))
                .take(max)
            {
                output.push_str(&text[last..start]);
                output.push_str(&new_text);
                last = end;
            }

            output.push_str(&text[last..]);
            output
        };

        encoding_rs::SHIFT_JIS.encode(&replaced).0.into_owned()
    }

    /// CrySirror 的字符串函数统一用 `s(i)`：任意 Value 都经 `as_str()` 转成字符串，
    /// 缺参报错，多余参数忽略。这里先把这些位置的实参规整成 String，再进入各函数。
    pub fn call(function: u8, args: &[EvalValue]) -> Result<EvalValue, EvalError> {
        let string_positions: &[usize] = match function {
            0x0D | 0x0E | 0x0F | 0x10 | 0x50 => &[0, 1],
            0x11 | 0x12 | 0x49 | 0x4A | 0x4B | 0x4E | 0x4F | 0x55 | 0x56 => &[0],
            0x53 => &[0, 1, 2],
            0x1E => &[1],
            _ => &[],
        };
        let mut coerced: Vec<EvalValue> = args.to_vec();
        for &i in string_positions {
            if let Some(value) = coerced.get_mut(i) {
                if !matches!(value, EvalValue::String(_)) {
                    *value = EvalValue::String(crys_value_as_str(value));
                }
            }
        }
        if function == 0x1E {
            // IndexOfStr：数组实参经 as_array()，元素经 as_str() 比较。
            if let Some(first) = coerced.first_mut() {
                let items: Vec<EvalValue> = crys_value_as_array(first)
                    .iter()
                    .map(|item| EvalValue::String(crys_value_as_str(item)))
                    .collect();
                *first = EvalValue::Array(items);
            }
        }
        call_coerced(function, &coerced)
    }

    fn call_coerced(function: u8, args: &[EvalValue]) -> Result<EvalValue, EvalError> {
        match function {
            // CompareStr：区分大小写，按解码后的字符串进行字典序比较。
            0x0D => {
                crys_require_arg(function, args, 1)?;
                let a = encoding_rs::SHIFT_JIS
                    .decode_without_bom_handling(s_arg(function, args, 0)?)
                    .0;
                let b = encoding_rs::SHIFT_JIS
                    .decode_without_bom_handling(s_arg(function, args, 1)?)
                    .0;
                Ok(EvalValue::Int(match a.cmp(&b) {
                    std::cmp::Ordering::Less => -1,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => 1,
                }))
            }
            0x0E => {
                // CrySirror 使用 s(0)、s(1)，缺参报错，多余参数忽略。
                crys_require_arg(function, args, 1)?;
                let a = lower_ascii(s_arg(function, args, 0)?);
                let b = lower_ascii(s_arg(function, args, 1)?);
                Ok(EvalValue::Int(match a.cmp(&b) {
                    std::cmp::Ordering::Less => -1,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => 1,
                }))
            }
            // Pos：在 Shift-JIS 原始字节序列中搜索，返回 1 基字节位置。
            0x0F => {
                crys_require_arg(function, args, 1)?;
                let needle = s_arg(function, args, 0)?;
                let haystack = s_arg(function, args, 1)?;
                let position = if needle.is_empty() {
                    None
                } else {
                    haystack.windows(needle.len()).position(|w| w == needle)
                };
                Ok(EvalValue::Int(position.map(|i| i as i64 + 1).unwrap_or(0)))
            }
            // JPos：在 Unicode 字符序列中搜索，返回 1 基字符位置。
            0x10 => {
                crys_require_arg(function, args, 1)?;
                let needle = encoding_rs::SHIFT_JIS
                    .decode_without_bom_handling(s_arg(function, args, 0)?)
                    .0;
                let haystack = encoding_rs::SHIFT_JIS
                    .decode_without_bom_handling(s_arg(function, args, 1)?)
                    .0;
                let needle_chars: Vec<char> = needle.chars().collect();
                let haystack_chars: Vec<char> = haystack.chars().collect();

                let position =
                    if needle_chars.is_empty() || needle_chars.len() > haystack_chars.len() {
                        None
                    } else {
                        haystack_chars
                            .windows(needle_chars.len())
                            .position(|w| w == needle_chars.as_slice())
                    };

                Ok(EvalValue::Int(position.map(|i| i as i64 + 1).unwrap_or(0)))
            }
            0x11 => {
                // CrySirror 只读取 s(0)，多余参数忽略。
                crys_require_arg(function, args, 0)?;
                let b = s_arg(function, args, 0)?;
                let st = b.iter().position(|&c| c > 0x20).unwrap_or(b.len());
                let en = b
                    .iter()
                    .rposition(|&c| c > 0x20)
                    .map(|i| i + 1)
                    .unwrap_or(st);
                Ok(EvalValue::String(b[st..en.max(st)].to_vec()))
            }
            // JTrim：裁剪 U+0000..=U+0020 以及全角空格 U+3000。
            0x12 => {
                crys_require_arg(function, args, 0)?;
                let decoded = encoding_rs::SHIFT_JIS
                    .decode_without_bom_handling(s_arg(function, args, 0)?)
                    .0;
                let trimmed = decoded.trim_matches(|c: char| (c as u32) <= 0x20 || c == '\u{3000}');
                Ok(EvalValue::String(
                    encoding_rs::SHIFT_JIS.encode(trimmed).0.into_owned(),
                ))
            }
            // IndexOfStr(数组, 串, 起始下标) -> 下标，找不到 -1（语料：>= 0 / < 0 判存在）
            // IndexOfStr(Array, String, CaseSensitive=true, PartialMatch=false).
            0x1E => {
                // CrySirror 只要求 2 个参数；第 3、4 个（大小写/部分匹配）是语料里
                // 出现的扩展，缺省为 true/false。
                if args.len() < 2 {
                    return Err(EvalError::InvalidFunctionArguments {
                        function,
                        expected: "at least two",
                        actual: args.len(),
                    });
                }

                let EvalValue::Array(items) = &args[0] else {
                    return Err(EvalError::TypeMismatch {
                        expected: "Array",
                        actual: value_type(&args[0]),
                    });
                };

                let needle = s_arg(function, args, 1)?;
                let case_sensitive = match args.get(2) {
                    Some(value) => value.as_bool()?,
                    None => true,
                };
                let partial_match = match args.get(3) {
                    Some(value) => value.as_bool()?,
                    None => false,
                };

                let search_needle = if case_sensitive {
                    needle.to_vec()
                } else {
                    upper(needle)
                };

                let index = items.iter().enumerate().find_map(|(i, item)| {
                    let EvalValue::String(bytes) = item else {
                        return None;
                    };

                    let candidate = if case_sensitive {
                        bytes.clone()
                    } else {
                        upper(bytes)
                    };

                    let matched = if partial_match {
                        find_at_boundary(&candidate, &search_needle, 0).is_some()
                    } else {
                        candidate == search_needle
                    };

                    matched.then_some(i as i64)
                });

                Ok(EvalValue::Int(index.unwrap_or(-1)))
            }
            0x26 => {
                crys_require_arg(function, args, 0)?;
                Ok(EvalValue::Float(crys_value_as_float(&args[0])))
            }
            0x49 => {
                // CrySirror: s(0)?.to_ascii_lowercase(); 保留 CP932 双字节字符。
                crys_require_arg(function, args, 0)?;
                Ok(EvalValue::String(lower_ascii(s_arg(function, args, 0)?)))
            }
            0x4A => {
                crys_require_arg(function, args, 0)?;
                Ok(EvalValue::String(upper(s_arg(function, args, 0)?)))
            }
            0x55 | 0x56 => {
                // CrySirror width::convert：0x55 = HanToZen，0x56 = ZenToHan。
                crys_require_arg(function, args, 0)?;
                let decoded = encoding_rs::SHIFT_JIS
                    .decode_without_bom_handling(s_arg(function, args, 0)?)
                    .0;
                let converted = crate::width::convert(&decoded, function == 0x55);
                Ok(EvalValue::String(
                    encoding_rs::SHIFT_JIS.encode(&converted).0.into_owned(),
                ))
            }
            0x4B => {
                if args.is_empty() {
                    return Err(EvalError::InvalidFunctionArguments {
                        function,
                        expected: "at least one",
                        actual: args.len(),
                    });
                }
                let p = s_arg(function, args, 0)?;
                let end = name_start(p);
                Ok(EvalValue::String(p[..end].to_vec()))
            }
            0x4E => {
                if args.len() < 2 {
                    return Err(EvalError::InvalidFunctionArguments {
                        function,
                        expected: "at least two",
                        actual: args.len(),
                    });
                }
                let p = s_arg(function, args, 0)?;
                // CrySirror 使用 1-based 字节位置，而不是 Unicode 字符位置。
                // 因此 CP932 双字节字符的尾字节 0x5C 也会被识别为反斜杠。
                let index = crys_value_as_int(&args[1])
                    .checked_sub(1)
                    .and_then(|i| usize::try_from(i).ok());
                Ok(EvalValue::Bool(
                    index.and_then(|i| p.get(i)) == Some(&b'\\'),
                ))
            }
            0x4F => {
                if args.is_empty() {
                    return Err(EvalError::InvalidFunctionArguments {
                        function,
                        expected: "at least one",
                        actual: args.len(),
                    });
                }
                let p = s_arg(function, args, 0)?;
                let mut out = p.to_vec();
                // CrySirror：t.is_empty() || t.ends_with('\\')，后者在解码后的字符上判断，
                // 所以双字节字符（如 95 5C）的尾字节 5C 不算已有反斜杠。
                let mut last_start = 0;
                let mut i = 0;
                while i < out.len() {
                    last_start = i;
                    i += if matches!(out[i], 0x81..=0x9F | 0xE0..=0xFC) && i + 1 < out.len() {
                        2
                    } else {
                        1
                    };
                }
                if out.is_empty() || &out[last_start..] == &[b'\\'][..] {
                    return Ok(EvalValue::String(out));
                }
                out.push(b'\\');
                Ok(EvalValue::String(out))
            }
            0x4C => {
                // CrySirror s(0)：支持所有 Value::as_str() 类型转换。
                crys_require_arg(function, args, 0)?;
                let p = crys_value_as_str(&args[0]);
                Ok(EvalValue::String(p[name_start(&p)..].to_vec()))
            }
            0x4D => {
                // CrySirror s(0)：先转换为字符串，再只在文件名部分查找最后一个点。
                crys_require_arg(function, args, 0)?;
                let p = crys_value_as_str(&args[0]);
                Ok(EvalValue::String(
                    ext_start(&p).map(|i| p[i..].to_vec()).unwrap_or_default(),
                ))
            }
            0x50 => {
                crys_require_arg(function, args, 0)?;
                crys_require_arg(function, args, 1)?;
                let p = s_arg(function, args, 0)?;
                let e = s_arg(function, args, 1)?;
                let mut out = p[..ext_start(p).unwrap_or(p.len())].to_vec();
                out.extend_from_slice(e);
                Ok(EvalValue::String(out))
            }
            0x8B => {
                // CrySirror StrToFloatDef(s(0), f(1)).
                // unwrap_or(f(1)?) 会 eager-evaluate fallback，因此第二参数始终必需。
                crys_require_arg(function, args, 0)?;
                crys_require_arg(function, args, 1)?;
                let fallback = crys_value_as_float(&args[1]);
                let text = crys_value_as_str(&args[0]);
                let decoded = encoding_rs::SHIFT_JIS.decode_without_bom_handling(&text).0;
                let parsed = decoded.trim().parse::<f64>().ok();
                Ok(EvalValue::Float(parsed.unwrap_or(fallback)))
            }
            // CrySirror StringReplace(text, old, new, all=false, insensitive=false).
            0x53 => {
                crys_require_arg(function, args, 0)?;
                crys_require_arg(function, args, 1)?;
                crys_require_arg(function, args, 2)?;

                let src = s_arg(function, args, 0)?;
                let old = s_arg(function, args, 1)?;
                let new = s_arg(function, args, 2)?;
                let all = args.get(3).is_some_and(|value| value.truthy());
                let insensitive = args.get(4).is_some_and(|value| value.truthy());

                Ok(EvalValue::String(crys_replace_text(
                    src,
                    old,
                    new,
                    all,
                    insensitive,
                )))
            }
            0x98 => {
                // CrySirror Chr：0..=255 解码单字节；其他值先截断为 u16，
                // 再按大端双字节 Shift-JIS 解码。不能 clamp 到 0..=65535。
                crys_require_arg(function, args, 0)?;
                let n = crys_value_as_int(&args[0]) as i32;
                let raw = if (0..=0xFF).contains(&n) {
                    vec![n as u8]
                } else {
                    (n as u16).to_be_bytes().to_vec()
                };
                let decoded = encoding_rs::SHIFT_JIS.decode_without_bom_handling(&raw).0;
                Ok(EvalValue::String(
                    encoding_rs::SHIFT_JIS.encode(&decoded).0.into_owned(),
                ))
            }
            0x99 => {
                // CrySirror Ord：Value::as_str() 后编码为 Shift-JIS；
                // 只有首字节是合法 lead byte 且存在第二字节时才取双字节值。
                crys_require_arg(function, args, 0)?;
                let b = crys_value_as_str(&args[0]);
                let first = b.first().copied();
                let value = match (first, b.get(1).copied()) {
                    (None, _) => 0,
                    (Some(a), Some(b2))
                        if (0x81..=0x9F).contains(&a) || (0xE0..=0xFC).contains(&a) =>
                    {
                        u16::from_be_bytes([a, b2]) as i32
                    }
                    (Some(a), _) => a as i32,
                };
                Ok(EvalValue::Int(i64::from(value)))
            }
            _ => Err(EvalError::HostFunctionRequired(function)),
        }
    }
}

#[cfg(test)]
mod str_func_tests {
    use super::*;
    fn s(x: &str) -> EvalValue {
        EvalValue::String(encoding_rs::SHIFT_JIS.encode(x).0.into_owned())
    }
    fn run(f: u8, a: Vec<EvalValue>) -> EvalValue {
        str_func::call(f, &a).unwrap()
    }

    #[test]
    fn extract_file_path_matches_crysirror() {
        assert_eq!(
            run(0x4B, vec![s(r"C:\game\data\image.gal")]),
            s(r"C:\game\data\")
        );
        assert_eq!(run(0x4B, vec![s("archive/name.txt")]), s("archive/"));
        assert_eq!(run(0x4B, vec![s("C:filename.txt")]), s("C:"));
        assert_eq!(run(0x4B, vec![s("filename.txt")]), s(""));
        // 多余参数应忽略。
        assert_eq!(
            run(0x4B, vec![s(r"C:\data\x"), s("ignored")]),
            s(r"C:\data\")
        );
        assert!(str_func::call(0x4B, &[]).is_err());
    }

    #[test]
    fn is_path_delimiter_uses_one_based_byte_index() {
        let path = s(r"C:\game\file.txt");
        assert_eq!(
            run(0x4E, vec![path.clone(), EvalValue::Int(3)]),
            EvalValue::Bool(true)
        );
        assert_eq!(
            run(0x4E, vec![path.clone(), EvalValue::Int(2)]),
            EvalValue::Bool(false)
        );
        assert_eq!(
            run(0x4E, vec![path.clone(), EvalValue::Int(0)]),
            EvalValue::Bool(false)
        );
        assert_eq!(
            run(0x4E, vec![path.clone(), EvalValue::Int(-1)]),
            EvalValue::Bool(false)
        );
        assert_eq!(
            run(0x4E, vec![path, EvalValue::Int(4)]),
            EvalValue::Bool(false)
        );

        // CP932「表」の尾字节是 0x5C；上游按原始字节检查，因此也返回 true。
        assert_eq!(
            run(0x4E, vec![s("表"), EvalValue::Int(2)]),
            EvalValue::Bool(true)
        );
        assert_eq!(
            run(0x4E, vec![s("表"), EvalValue::Int(1)]),
            EvalValue::Bool(false)
        );

        assert!(str_func::call(0x4E, &[s("abc")]).is_err());
    }

    #[test]
    fn add_back_slash_matches_crysirror() {
        assert_eq!(run(0x4F, vec![s("abc")]), s("abc\\"));
        assert_eq!(run(0x4F, vec![s(r"C:\game\")]), s(r"C:\game\"));
        // 固定的 CrySirror 提交 5ac4e058：空串原样返回。
        assert_eq!(run(0x4F, vec![s("")]), s(""));
        // 双字节字符的尾字节 5C 不算反斜杠，需要追加。
        assert_eq!(
            run(0x4F, vec![EvalValue::String(vec![0x95, 0x5C])]),
            EvalValue::String(vec![0x95, 0x5C, 0x5C])
        );
        // 只有反斜杠被视为已添加；正斜杠后仍追加反斜杠。
        assert_eq!(run(0x4F, vec![s("abc/")]), s("abc/\\"));
        assert_eq!(run(0x4F, vec![s("abc"), s("ignored")]), s("abc\\"));
        assert!(str_func::call(0x4F, &[]).is_err());
    }

    #[test]
    fn compare_text_matches_crysirror_ascii_lowercase_semantics() {
        // ASCII 大小写不敏感。
        assert_eq!(run(0x0E, vec![s("AbC"), s("aBc")]), EvalValue::Int(0));
        assert_eq!(run(0x0E, vec![s("ABC"), s("abd")]), EvalValue::Int(-1));

        // 区分 ASCII 小写转换与大写转换：'[' < 'a'。
        assert_eq!(run(0x0E, vec![s("["), s("a")]), EvalValue::Int(-1));

        // 非 ASCII 字符不进行大小写折叠。
        assert_eq!(run(0x0E, vec![s("日本語"), s("日本語")]), EvalValue::Int(0));

        // 上游只读取前两个参数，多余参数忽略。
        assert_eq!(
            run(0x0E, vec![s("ABC"), s("abc"), EvalValue::Int(999)]),
            EvalValue::Int(0)
        );

        assert!(str_func::call(0x0E, &[s("only-one")]).is_err());
    }

    #[test]
    fn trim_matches_crysirror_ascii_space_semantics() {
        assert_eq!(run(0x11, vec![s("  a b \r\n")]), s("a b"));

        // Trim 不裁剪全角空格；这与 JTrim 有意区分。
        assert_eq!(run(0x11, vec![s("　a　")]), s("　a　"));

        // 多余参数忽略。
        assert_eq!(
            run(0x11, vec![s("  text  "), EvalValue::Int(999)]),
            s("text")
        );

        assert!(str_func::call(0x11, &[]).is_err());
    }

    #[test]
    fn crysirror_lowercase_and_width_conversion() {
        // LowerCase：ASCII 转换，日文 CP932 字节保持不变。
        assert_eq!(run(0x49, vec![s("AbC-日本語")]), s("abc-日本語"));
        assert_eq!(run(0x49, vec![s("ABC"), EvalValue::Int(999)]), s("abc"));
        assert!(str_func::call(0x49, &[]).is_err());

        // UpperCase 保留已有实现和行为。
        assert_eq!(run(0x4A, vec![s(".gal")]), s(".GAL"));
        assert!(str_func::call(0x4A, &[]).is_err());

        // ASCII、空格、半角片假名及浊音/半浊音组合。
        assert_eq!(
            run(0x55, vec![s("ABC 123! ｶﾞｯﾂﾎﾟｰｽﾞ｡")]),
            s("ＡＢＣ　１２３！　ガッツポーズ。")
        );
        assert_eq!(
            run(0x56, vec![s("ＡＢＣ　１２３！　ガッツポーズ。")]),
            s("ABC 123! ｶﾞｯﾂﾎﾟｰｽﾞ｡")
        );

        // 不改变普通汉字及兼容字符。
        assert_eq!(run(0x55, vec![s("漢字①")]), s("漢字①"));
        assert_eq!(run(0x56, vec![s("漢字①")]), s("漢字①"));

        // 只读取第一个参数。
        assert_eq!(run(0x55, vec![s("ｶﾞ"), EvalValue::Int(123)]), s("ガ"));
        assert_eq!(run(0x56, vec![s("ガ"), EvalValue::Int(123)]), s("ｶﾞ"));

        assert!(str_func::call(0x55, &[]).is_err());
        assert!(str_func::call(0x56, &[]).is_err());
    }

    #[test]
    fn pos_trim_upper_index() {
        assert_eq!(
            run(0x0F, vec![s("スライダー音量"), s("スライダー音量1")]),
            EvalValue::Int(1)
        );
        assert_eq!(run(0x0F, vec![s("x"), s("abc")]), EvalValue::Int(0));
        // CrySirror Pos 按原始 Shift-JIS 字节搜索：表 = 95 5C，尾字节位置为 2。
        assert_eq!(
            run(0x0F, vec![EvalValue::String(vec![0x5C]), s("表")]),
            EvalValue::Int(2)
        );
        // JPos 按 Unicode 字符搜索，不能把多字节字符的尾字节当作独立字符。
        assert_eq!(
            run(0x10, vec![EvalValue::String(vec![0x5C]), s("表")]),
            EvalValue::Int(0)
        );
        assert_eq!(run(0x11, vec![s("  a b \r\n")]), s("a b"));
        assert_eq!(run(0x4A, vec![s(".gal")]), s(".GAL"));
        let arr = EvalValue::Array(vec![s("a"), s("b"), s("a")]);
        assert_eq!(
            run(0x1E, vec![arr.clone(), s("a"), EvalValue::Int(0)]),
            EvalValue::Int(0)
        );
        // 第三个参数是 CaseSensitive，不再是旧实现中的起始下标。
        assert_eq!(
            run(0x1E, vec![arr.clone(), s("a"), EvalValue::Int(1)]),
            EvalValue::Int(0)
        );
        assert_eq!(
            run(0x1E, vec![arr, s("z"), EvalValue::Int(0)]),
            EvalValue::Int(-1)
        );
    }

    #[test]
    fn crysirror_compare_str_jtrim_and_int_to_hex() {
        assert_eq!(run(0x0D, vec![s("abc"), s("ABC")]), EvalValue::Int(1));
        assert_eq!(run(0x0D, vec![s("abc"), s("abc")]), EvalValue::Int(0));
        assert_eq!(run(0x0D, vec![s("ABC"), s("abc")]), EvalValue::Int(-1));

        assert_eq!(run(0x12, vec![s("　  hello 　")]), s("hello"));
        assert_eq!(run(0x12, vec![s("　\t\r\n　")]), s(""));

        assert_eq!(
            int_to_hex_function(0x01, &[EvalValue::Int(255)]).unwrap(),
            s("FF")
        );
        assert_eq!(
            int_to_hex_function(0x01, &[EvalValue::Int(255), EvalValue::Int(4)]).unwrap(),
            s("00FF")
        );
        assert_eq!(
            int_to_hex_function(0x01, &[EvalValue::Int(15), EvalValue::Int(0)]).unwrap(),
            s("F")
        );
        assert_eq!(
            int_to_hex_function(0x01, &[EvalValue::Int(15), EvalValue::Int(99)]).unwrap(),
            s("000000000000000F")
        );
        assert!(int_to_hex_function(0x01, &[]).is_err());
        assert!(int_to_hex_function(
            0x01,
            &[EvalValue::Int(1), EvalValue::Int(2), EvalValue::Int(3)]
        )
        .is_err());
    }

    #[test]
    fn file_name_ext_and_compare() {
        assert_eq!(run(0x4D, vec![s("-128,HIDEMES")]), s(""));
        // s(0) 使用 CrySirror Value::as_str()，整数转十进制文本。
        assert_eq!(run(0x4D, vec![EvalValue::Int(0)]), s(""));
        assert_eq!(run(0x4D, vec![EvalValue::Int(-200)]), s(""));
        assert_eq!(run(0x4C, vec![EvalValue::Int(123)]), s("123"));
        assert_eq!(run(0x4C, vec![EvalValue::Bool(true)]), s("TRUE"));
        assert_eq!(run(0x4D, vec![EvalValue::Bool(false)]), s(""));
        assert_eq!(
            run(0x4C, vec![s("C:\\dir\\file.ext"), EvalValue::Int(9)]),
            s("file.ext")
        );
        assert!(str_func::call(0x4C, &[]).is_err());
        assert!(str_func::call(0x4D, &[]).is_err());
        assert_eq!(
            run(0x0E, vec![run(0x4D, vec![s("a\\b.lcm")]), s(".LCM")]),
            EvalValue::Int(0)
        );
        assert_eq!(
            run(0x4C, vec![s("グラフィック\\表\\CG01.png")]),
            s("CG01.png")
        );
        assert_eq!(
            run(0x50, vec![run(0x4C, vec![s("x\\CG01.png")]), s(".gal")]),
            s("CG01.gal")
        );
    }

    #[test]
    fn replace_chr_ord_float() {
        assert_eq!(
            run(
                0x53,
                vec![s("a\r\nb\r\nc"), s("\r\n"), s("　"), EvalValue::Int(1)]
            ),
            s("a　b　c")
        );
        assert_eq!(
            run(0x53, vec![s("aaa"), s("a"), s("b"), EvalValue::Int(0)]),
            s("baa")
        );
        // CrySirror defaults: replace only the first; empty old is a no-op.
        assert_eq!(run(0x53, vec![s("aaa"), s("a"), s("b")]), s("baa"));
        assert_eq!(run(0x53, vec![s("aaa"), s(""), s("b")]), s("aaa"));

        // Fourth argument controls replace-all; fifth controls case-insensitivity.
        assert_eq!(
            run(0x53, vec![s("aAaA"), s("a"), s("x"), EvalValue::Bool(true)]),
            s("xAxA")
        );
        assert_eq!(
            run(
                0x53,
                vec![
                    s("aAaA"),
                    s("a"),
                    s("x"),
                    EvalValue::Bool(true),
                    EvalValue::Bool(true)
                ]
            ),
            s("xxxx")
        );
        assert_eq!(
            run(
                0x53,
                vec![
                    s("aAaA"),
                    s("a"),
                    s("x"),
                    EvalValue::Bool(false),
                    EvalValue::Bool(true)
                ]
            ),
            s("xAaA")
        );

        // Extra arguments are ignored.
        assert_eq!(
            run(
                0x53,
                vec![
                    s("aaa"),
                    s("a"),
                    s("b"),
                    EvalValue::Bool(false),
                    EvalValue::Bool(false),
                    EvalValue::Int(99)
                ]
            ),
            s("baa")
        );
        assert_eq!(run(0x98, vec![EvalValue::Int(65)]), s("A"));
        assert_eq!(run(0x98, vec![EvalValue::Int(0x82A0)]), s("あ"));
        assert_eq!(
            run(0x98, vec![EvalValue::Int(0x100)]),
            EvalValue::String(vec![0x01, 0x00])
        );
        // 超出 u16 的输入按上游的 u16 截断规则处理，不进行 clamp。
        assert_eq!(run(0x98, vec![EvalValue::Int(0x1_82A0)]), s("あ"));
        assert_eq!(run(0x99, vec![s("A")]), EvalValue::Int(65));
        assert_eq!(run(0x99, vec![s("あ")]), EvalValue::Int(0x82A0));
        assert_eq!(run(0x99, vec![s("表")]), EvalValue::Int(0x955C));
        assert_eq!(run(0x99, vec![s("")]), EvalValue::Int(0));
        // Ord 同样使用 as_str()，非字符串标量先转成文本。
        assert_eq!(run(0x99, vec![EvalValue::Int(65)]), EvalValue::Int(54));
        assert_eq!(run(0x99, vec![EvalValue::Bool(true)]), EvalValue::Int(84));

        // StrToFloatDef：成功解析、fallback、Value 转换及缺参行为。
        assert_eq!(
            run(0x8B, vec![s("  12.75  "), EvalValue::Float(9.5)]),
            EvalValue::Float(12.75)
        );
        assert_eq!(
            run(0x8B, vec![s("invalid"), EvalValue::Float(9.5)]),
            EvalValue::Float(9.5)
        );
        assert_eq!(
            run(
                0x8B,
                vec![s("invalid"), EvalValue::String(b"  2.5 ".to_vec())]
            ),
            EvalValue::Float(2.5)
        );
        assert_eq!(
            run(0x8B, vec![EvalValue::Int(7), EvalValue::Bool(true)]),
            EvalValue::Float(7.0)
        );
        assert!(str_func::call(0x8B, &[s("12.5")]).is_err());
        assert!(str_func::call(0x8B, &[]).is_err());
        assert_eq!(
            run(0x26, vec![EvalValue::Int(800)]),
            EvalValue::Float(800.0)
        );
        assert_eq!(
            run(0x26, vec![s("  2.75  "), EvalValue::Int(999)]),
            EvalValue::Float(2.75)
        );
        assert_eq!(run(0x26, vec![s("bad")]), EvalValue::Float(0.0));
        assert_eq!(
            run(0x26, vec![EvalValue::Bool(true)]),
            EvalValue::Float(1.0)
        );
        assert_eq!(
            run(
                0x26,
                vec![EvalValue::Array(vec![EvalValue::String(b"3.5".to_vec())])]
            ),
            EvalValue::Float(3.0)
        );
        assert_eq!(
            run(
                0x26,
                vec![EvalValue::Float80([0, 0, 0, 0, 0, 0, 0, 0xc4, 0x04, 0x40])]
            ),
            EvalValue::Float(49.0)
        );
        assert!(str_func::call(0x26, &[]).is_err());
    }
}

#[cfg(test)]
mod delete_screen_x_tests {
    use super::*;

    #[test]
    fn delete_removes_in_place() {
        let mut ctx = EvalContext::new();
        ctx.set(b"s".to_vec(), EvalValue::String(b"ab!cd".to_vec()));
        let del = LiveParser {
            entries: vec![OpeData {
                type_id: OpeDataType::Func as u8,
                name: b"____0".to_vec(),
                func: Some(0x09),
                operands: vec![
                    Param {
                        type_id: PARAM_VAR,
                        value: ParamValue::StringBytes(b"s".to_vec()),
                    },
                    Param {
                        type_id: PARAM_INT,
                        value: ParamValue::Int(3),
                    },
                    Param {
                        type_id: PARAM_INT,
                        value: ParamValue::Int(1),
                    },
                ],
            }],
        };
        evaluate(&del, &mut ctx).unwrap();
        assert_eq!(ctx.get(b"s"), Some(&EvalValue::String(b"abcd".to_vec())));
    }

    #[test]
    fn to_screen_x_adds_parent_left() {
        let mut ctx = EvalContext::new();
        ctx.register_object(b"c".to_vec());
        ctx.register_object(b"p".to_vec());
        ctx.set_object_property(b"c", PR_LEFT, EvalValue::Int(30));
        ctx.set_object_property(b"c", PR_PARENT, EvalValue::String(b"p".to_vec()));
        ctx.set_object_property(b"p", PR_LEFT, EvalValue::Int(200));
        let p = LiveParser {
            entries: vec![OpeData {
                type_id: OpeDataType::Func as u8,
                name: b"____r".to_vec(),
                func: Some(0x23),
                operands: vec![
                    Param {
                        type_id: PARAM_STR,
                        value: ParamValue::StringBytes(b"c".to_vec()),
                    },
                    Param {
                        type_id: PARAM_INT,
                        value: ParamValue::Int(5),
                    },
                ],
            }],
        };
        assert_eq!(evaluate(&p, &mut ctx).unwrap(), EvalValue::Int(235));
    }
}

fn int_to_hex_function(function: u8, args: &[EvalValue]) -> Result<EvalValue, EvalError> {
    if !(1..=2).contains(&args.len()) {
        return Err(EvalError::InvalidFunctionArguments {
            function,
            expected: "one or two",
            actual: args.len(),
        });
    }

    // CrySirror：n(0) 是 i32，负数按 32 位补码输出（IntToHex(-1) = FFFFFFFF）。
    let number = crys_value_as_int(&args[0]) as i32;
    let width = match args.get(1) {
        Some(value) => crys_value_as_int(value).clamp(0, 16) as usize,
        None => 0,
    };

    Ok(EvalValue::String(
        format!("{:0width$X}", number, width = width).into_bytes(),
    ))
}

fn int_to_str_function(function: u8, args: &[EvalValue]) -> Result<EvalValue, EvalError> {
    if args.is_empty() {
        return Err(EvalError::InvalidFunctionArguments {
            function,
            expected: "one",
            actual: 0,
        });
    }

    let number = crys_value_as_int(&args[0]);
    let width = args
        .get(1)
        .map_or(0, |value| crys_value_as_int(value))
        .clamp(0, 32) as usize;

    // CrySirror counts the minus sign as part of the requested width.
    let output = if number < 0 {
        format!(
            "-{:0width$}",
            -(number as i64),
            width = width.saturating_sub(1)
        )
    } else {
        format!("{number:0width$}")
    };

    Ok(EvalValue::String(output.into_bytes()))
}

#[cfg(test)]
mod crys_value_conversion_tests {
    use super::*;

    #[test]
    fn as_int_matches_crysirror_conversion() {
        assert_eq!(crys_value_as_int(&EvalValue::Int(i64::MAX)), -1);
        assert_eq!(crys_value_as_int(&EvalValue::Float(12.9)), 12);
        assert_eq!(crys_value_as_int(&EvalValue::Bool(true)), 1);
        assert_eq!(crys_value_as_int(&EvalValue::String(b"TRUE".to_vec())), 1);
        assert_eq!(crys_value_as_int(&EvalValue::String(b"$10".to_vec())), 16);
        assert_eq!(crys_value_as_int(&EvalValue::String(b"bad".to_vec())), 0);
        assert_eq!(
            crys_value_as_int(&EvalValue::Array(vec![EvalValue::String(b"23".to_vec())])),
            23
        );
        assert_eq!(crys_value_as_int(&EvalValue::Array(vec![])), 0);
    }

    #[test]
    fn as_float_matches_crysirror_conversion() {
        assert_eq!(
            crys_value_as_float(&EvalValue::String(b"2.5".to_vec())),
            2.5
        );
        assert_eq!(
            crys_value_as_float(&EvalValue::String(b"bad".to_vec())),
            0.0
        );
        assert_eq!(crys_value_as_float(&EvalValue::Bool(true)), 1.0);
        assert_eq!(crys_value_as_float(&EvalValue::Int(7)), 7.0);
    }

    #[test]
    fn int_conversion_matches_crysirror_float_truncation() {
        let values = vec![
            EvalValue::Int(-7),
            EvalValue::Float(12.9),
            EvalValue::Float(-12.9),
            EvalValue::Bool(true),
            EvalValue::Bool(false),
            EvalValue::String(b"2.9".to_vec()),
            EvalValue::String(b"  -2.9  ".to_vec()),
            EvalValue::String(b"TRUE".to_vec()),
            EvalValue::String(b"bad".to_vec()),
            EvalValue::String(b"$10".to_vec()),
            EvalValue::Array(vec![EvalValue::Float(3.9), EvalValue::Int(99)]),
            EvalValue::Array(vec![]),
            EvalValue::Null,
            EvalValue::Float80([0, 0, 0, 0, 0, 0, 0, 0xc4, 0x04, 0x40]),
        ];

        for value in values {
            let expected = crys_value_as_float(&value).trunc() as i32;
            let actual = crys_value_as_int(&value) as i32;
            assert_eq!(actual, expected, "Int/as_float mismatch: {value:?}");
        }
    }

    #[test]
    fn as_str_matches_crysirror_scalar_and_array_conversion() {
        assert_eq!(crys_value_as_str(&EvalValue::Bool(true)), b"TRUE");
        assert_eq!(crys_value_as_str(&EvalValue::Bool(false)), b"FALSE");
        assert_eq!(crys_value_as_str(&EvalValue::Int(42)), b"42");
        assert_eq!(
            crys_value_as_str(&EvalValue::Array(vec![
                EvalValue::Int(1),
                EvalValue::String(b"x".to_vec()),
                EvalValue::Bool(false),
            ])),
            b"1\r\nx\r\nFALSE"
        );
    }
}

#[cfg(test)]
mod real_function_compat_tests {
    use super::*;

    fn s(bytes: &[u8]) -> EvalValue {
        EvalValue::String(bytes.to_vec())
    }

    #[test]
    fn int_to_str_optional_minimum_width() {
        assert_eq!(
            int_to_str_function(FUNC_INT_TO_STR, &[EvalValue::Int(87)]).unwrap(),
            s(b"87"),
        );
        assert_eq!(
            int_to_str_function(FUNC_INT_TO_STR, &[EvalValue::Int(87), EvalValue::Int(2)],)
                .unwrap(),
            s(b"87"),
        );
        assert_eq!(
            int_to_str_function(FUNC_INT_TO_STR, &[EvalValue::Int(87), EvalValue::Int(3)],)
                .unwrap(),
            s(b"087"),
        );
        assert_eq!(
            int_to_str_function(FUNC_INT_TO_STR, &[EvalValue::Int(1234), EvalValue::Int(2)],)
                .unwrap(),
            s(b"1234"),
        );
    }

    #[test]
    fn int_to_str_negative_number_padding() {
        assert_eq!(
            int_to_str_function(FUNC_INT_TO_STR, &[EvalValue::Int(-7), EvalValue::Int(3)],)
                .unwrap(),
            s(b"-07"),
        );
    }

    #[test]
    fn int_to_str_requires_first_argument_and_ignores_extra_arguments() {
        assert!(int_to_str_function(FUNC_INT_TO_STR, &[]).is_err());

        assert_eq!(
            int_to_str_function(
                FUNC_INT_TO_STR,
                &[EvalValue::Int(1), EvalValue::Int(0), EvalValue::Int(999)],
            )
            .unwrap(),
            s(b"1"),
        );
    }

    #[test]
    fn int_to_str_clamps_width_to_32_and_handles_negative_width() {
        assert_eq!(
            int_to_str_function(FUNC_INT_TO_STR, &[EvalValue::Int(7), EvalValue::Int(40)]).unwrap(),
            s(b"00000000000000000000000000000007"),
        );

        assert_eq!(
            int_to_str_function(FUNC_INT_TO_STR, &[EvalValue::Int(-7), EvalValue::Int(1)]).unwrap(),
            s(b"-7"),
        );

        assert_eq!(
            int_to_str_function(FUNC_INT_TO_STR, &[EvalValue::Int(-7), EvalValue::Int(-5)])
                .unwrap(),
            s(b"-7"),
        );
    }

    #[test]
    fn index_of_str_default_is_case_sensitive_exact_match() {
        let items = EvalValue::Array(vec![s(b"Alpha"), s(b"beta"), s(b"prefix-beta-suffix")]);

        assert_eq!(
            str_func::call(0x1E, &[items.clone(), s(b"beta")]).unwrap(),
            EvalValue::Int(1),
        );
        assert_eq!(
            str_func::call(0x1E, &[items, s(b"BETA")]).unwrap(),
            EvalValue::Int(-1),
        );
    }

    #[test]
    fn index_of_str_case_insensitive_exact_match() {
        let items = EvalValue::Array(vec![s(b"Alpha"), s(b"beta")]);

        assert_eq!(
            str_func::call(0x1E, &[items, s(b"BETA"), EvalValue::Bool(false)],).unwrap(),
            EvalValue::Int(1),
        );
    }

    #[test]
    fn index_of_str_partial_match() {
        let items = EvalValue::Array(vec![s(b"Alpha"), s(b"prefix-beta-suffix")]);

        assert_eq!(
            str_func::call(
                0x1E,
                &[
                    items.clone(),
                    s(b"beta"),
                    EvalValue::Bool(true),
                    EvalValue::Bool(true),
                ],
            )
            .unwrap(),
            EvalValue::Int(1),
        );

        assert_eq!(
            str_func::call(
                0x1E,
                &[
                    items,
                    s(b"BETA"),
                    EvalValue::Bool(false),
                    EvalValue::Bool(true),
                ],
            )
            .unwrap(),
            EvalValue::Int(1),
        );
    }

    #[test]
    fn index_of_str_requires_two_arguments_and_ignores_extras() {
        assert!(str_func::call(0x1E, &[]).is_err());

        let items = EvalValue::Array(vec![s(b"a")]);
        assert!(str_func::call(
            0x1E,
            &[
                items,
                s(b"a"),
                EvalValue::Bool(true),
                EvalValue::Bool(false),
                EvalValue::Bool(true),
            ],
        )
        .is_ok());
    }
}

#[cfg(test)]
mod db_function_compat_tests {
    use super::*;

    fn s(bytes: &[u8]) -> EvalValue {
        EvalValue::String(bytes.to_vec())
    }

    #[test]
    fn db_delete_table_uses_crysirror_value_as_str_semantics() {
        use crate::memory_db;

        let cases: Vec<(EvalValue, Vec<u8>)> = vec![
            (EvalValue::Int(123), b"123".to_vec()),
            (EvalValue::Bool(true), b"TRUE".to_vec()),
            (EvalValue::Bool(false), b"FALSE".to_vec()),
            (
                EvalValue::Array(vec![
                    EvalValue::String(b"first".to_vec()),
                    EvalValue::Int(2),
                    EvalValue::Bool(true),
                ]),
                b"first\r\n2\r\nTRUE".to_vec(),
            ),
            (
                EvalValue::Array(vec![
                    EvalValue::String(b"outer".to_vec()),
                    EvalValue::Array(vec![
                        EvalValue::String(b"inner-a".to_vec()),
                        EvalValue::String(b"inner-b".to_vec()),
                    ]),
                ]),
                b"outer\r\ninner-a\r\ninner-b".to_vec(),
            ),
        ];

        for (index, (value, expected_name)) in cases.into_iter().enumerate() {
            memory_db::reset_tables();

            memory_db::create_table(&expected_name);

            assert_eq!(
                db_function(0x75, &[value]).unwrap(),
                EvalValue::Bool(true),
                "DBDeleteTable conversion case {index}",
            );

            assert_eq!(
                memory_db::table_count(),
                0,
                "table should have been deleted for case {index}",
            );
        }

        // Null is a local extension, not a CrySirror Value variant.
        memory_db::reset_tables();

        memory_db::create_table(b"");

        assert_eq!(
            db_function(0x75, &[EvalValue::Null]).unwrap(),
            EvalValue::Bool(true),
        );

        assert_eq!(memory_db::table_count(), 0);

        memory_db::reset_tables();
    }

    #[test]
    fn db_get_int_and_float_use_crysirror_field_name_conversion() {
        use crate::memory_db;

        memory_db::reset_tables();
        memory_db::add_file(
            b"db_get_numeric.tsv",
            b"value int\tdecimal float\tTRUE int\r\n42\t 2.5 \t7\r\n",
        );
        memory_db::create_table(b"numeric_table");
        assert!(memory_db::set_active(b"numeric_table"));
        assert!(memory_db::load_tsv(b"db_get_numeric.tsv"));
        assert!(memory_db::set_rec_no(0));

        assert_eq!(
            db_function(0x5D, &[s(b"value")]).unwrap(),
            EvalValue::Int(42),
        );
        // CrySirror Value::as_str() renders Flag as the uppercase field name.
        assert_eq!(
            db_function(0x5D, &[EvalValue::Bool(true)]).unwrap(),
            EvalValue::Int(7),
        );
        assert_eq!(
            db_function(0x5F, &[s(b"decimal")]).unwrap(),
            EvalValue::Float(2.5),
        );
        assert_eq!(
            db_function(0x5F, &[s(b"missing")]).unwrap(),
            EvalValue::Float(0.0),
        );
        assert!(db_function(0x5F, &[]).is_err());

        memory_db::reset_tables();
    }

    #[test]
    fn db_functions_return_documented_types_and_values() {
        crate::memory_db::reset_tables();
        crate::memory_db::add_file(b"db_function_compat.tsv", b"value int\r\n42\r\n");

        assert_eq!(
            db_function(0x57, &[s(b"compat_table"), EvalValue::Bool(true)]).unwrap(),
            EvalValue::Bool(true),
        );

        assert_eq!(
            crate::memory_db::table_at(0),
            Some((b"compat_table".to_vec(), true)),
        );

        assert_eq!(db_function(0x9F, &[]).unwrap(), EvalValue::Int(1),);

        assert_eq!(
            db_function(0x58, &[s(b"compat_table")]).unwrap(),
            EvalValue::Bool(true),
        );

        assert_eq!(
            db_function(0x6B, &[s(b"db_function_compat.tsv")]).unwrap(),
            EvalValue::Bool(true),
        );

        assert_eq!(
            db_function(0x5A, &[EvalValue::Int(0)]).unwrap(),
            EvalValue::Bool(true),
        );

        assert_eq!(
            db_function(0x5D, &[s(b"value")]).unwrap(),
            EvalValue::Int(42),
        );

        assert_eq!(
            db_function(0x75, &[s(b"compat_table")]).unwrap(),
            EvalValue::Bool(true),
        );

        assert_eq!(
            db_function(0x75, &[s(b"compat_table")]).unwrap(),
            EvalValue::Bool(false),
        );

        assert_eq!(
            db_function(0x58, &[s(b"missing_table")]).unwrap(),
            EvalValue::Bool(false),
        );

        assert_eq!(
            db_function(0x5A, &[EvalValue::Int(0)]).unwrap(),
            EvalValue::Bool(false),
        );
    }

    #[test]
    fn db_create_table_status_uses_crysirror_truthy_semantics() {
        let cases = vec![
            ("bool_false", EvalValue::Bool(false), false),
            ("bool_true", EvalValue::Bool(true), true),
            ("int_zero", EvalValue::Int(0), false),
            ("int_nonzero", EvalValue::Int(-7), true),
            ("float_zero", EvalValue::Float(0.0), false),
            ("float_nonzero", EvalValue::Float(0.5), true),
            ("string_empty", s(b""), false),
            ("string_spaces", s(b"   "), false),
            ("string_zero", s(b"0"), false),
            ("string_false", s(b" false "), false),
            ("string_FALSE", s(b"FALSE"), false),
            ("string_one", s(b"1"), true),
            ("string_text", s(b"yes"), true),
            ("array_empty", EvalValue::Array(vec![]), false),
            (
                "array_nonempty",
                EvalValue::Array(vec![EvalValue::Int(0)]),
                true,
            ),
        ];

        for (name, value, expected) in cases {
            crate::memory_db::reset_tables();

            assert_eq!(
                db_function(0x57, &[s(name.as_bytes()), value]).unwrap(),
                EvalValue::Bool(true),
                "DBCreateTable should accept Status for {name}",
            );

            assert_eq!(
                crate::memory_db::table_at(0),
                Some((name.as_bytes().to_vec(), expected)),
                "wrong DBCreateTable Status for {name}",
            );
        }

        // 缺省 Status 仍然为 false。
        crate::memory_db::reset_tables();
        db_function(0x57, &[s(b"status_default")]).unwrap();
        assert_eq!(
            crate::memory_db::table_at(0),
            Some((b"status_default".to_vec(), false)),
        );

        crate::memory_db::reset_tables();
    }

    #[test]
    fn db_delete_table_without_argument_deletes_active_table() {
        crate::memory_db::reset_tables();
        crate::memory_db::create_table_with_status(b"first", false);
        crate::memory_db::create_table_with_status(b"second", true);
        assert!(crate::memory_db::set_active(b"first"));

        assert_eq!(db_function(0x75, &[]).unwrap(), EvalValue::Bool(true),);
        assert_eq!(crate::memory_db::table_count(), 1);
        assert_eq!(
            crate::memory_db::table_at(0),
            Some((b"second".to_vec(), true)),
        );

        assert_eq!(db_function(0x75, &[]).unwrap(), EvalValue::Bool(false),);
        crate::memory_db::reset_tables();
    }

    #[test]
    fn db_get_table_writes_name_and_status_outputs() {
        crate::memory_db::reset_tables();
        crate::memory_db::create_table_with_status(b"ordinary", false);
        crate::memory_db::create_table_with_status(b"persistent", true);

        let var = |name: &[u8]| crate::lsb::Param {
            type_id: PARAM_VAR,
            value: crate::lsb::ParamValue::StringBytes(name.to_vec()),
        };

        let entry = OpeData {
            type_id: OpeDataType::Func as u8,
            name: b"found".to_vec(),
            func: Some(0xA0),
            operands: vec![var(b"idx"), var(b"name_out"), var(b"status_out")],
        };

        let parser = LiveParser {
            entries: vec![entry],
        };

        let mut context = EvalContext::new();
        context.set(b"idx".to_vec(), EvalValue::Int(1));
        context.set(b"name_out".to_vec(), s(b"old_name"));
        context.set(b"status_out".to_vec(), EvalValue::Bool(false));

        let mut evaluator = LiveEvaluator::new(&mut context);
        assert_eq!(evaluator.evaluate(&parser).unwrap(), EvalValue::Bool(true),);
        drop(evaluator);

        assert_eq!(context.get(b"name_out"), Some(&s(b"persistent")),);
        assert_eq!(context.get(b"status_out"), Some(&EvalValue::Bool(true)),);
        assert_eq!(context.get(b"found"), Some(&EvalValue::Bool(true)),);
    }

    #[test]
    fn db_get_table_invalid_index_returns_false_without_changing_outputs() {
        crate::memory_db::reset_tables();
        crate::memory_db::create_table_with_status(b"only_table", true);

        let var = |name: &[u8]| crate::lsb::Param {
            type_id: PARAM_VAR,
            value: crate::lsb::ParamValue::StringBytes(name.to_vec()),
        };

        let parser = LiveParser {
            entries: vec![OpeData {
                type_id: OpeDataType::Func as u8,
                name: b"found".to_vec(),
                func: Some(0xA0),
                operands: vec![var(b"idx"), var(b"name_out"), var(b"status_out")],
            }],
        };

        let mut context = EvalContext::new();
        context.set(b"idx".to_vec(), EvalValue::Int(-1));
        context.set(b"name_out".to_vec(), s(b"untouched"));
        context.set(b"status_out".to_vec(), EvalValue::Bool(false));

        let mut evaluator = LiveEvaluator::new(&mut context);
        assert_eq!(evaluator.evaluate(&parser).unwrap(), EvalValue::Bool(false),);
        drop(evaluator);

        assert_eq!(context.get(b"name_out"), Some(&s(b"untouched")),);
        assert_eq!(context.get(b"status_out"), Some(&EvalValue::Bool(false)),);
    }
}

#[cfg(test)]
mod db_set_rec_no_conversion_tests {
    use super::*;

    fn s(value: &str) -> EvalValue {
        EvalValue::String(value.as_bytes().to_vec())
    }

    #[test]
    fn db_set_rec_no_matches_crysirror_scalar_conversion() {
        let cases = [
            (EvalValue::Int(42), 42),
            (EvalValue::Int(i64::from(i32::MAX) + 1), i64::from(i32::MIN)),
            (EvalValue::Float(12.9), 12),
            (EvalValue::Float(-12.9), -12),
            (EvalValue::Bool(true), 1),
            (EvalValue::Bool(false), 0),
            (s("TRUE"), 1),
            (s("  tRuE  "), 1),
            (s("42"), 42),
            (s("  -17  "), -17),
            (s("$10"), 16),
            (s("12.9"), 12),
            (s("-12.9"), -12),
            (s("not-a-number"), 0),
            (s(""), 0),
            (s("   "), 0),
            (EvalValue::Null, 0),
        ];

        for (input, expected) in cases {
            assert_eq!(
                db_set_rec_no_value_to_int(&input),
                expected,
                "conversion mismatch for {input:?}",
            );
        }
    }

    #[test]
    fn db_set_rec_no_array_uses_only_first_element_recursively() {
        assert_eq!(
            db_set_rec_no_value_to_int(&EvalValue::Array(vec![s("  $2A "), EvalValue::Int(999),])),
            42,
        );

        assert_eq!(
            db_set_rec_no_value_to_int(&EvalValue::Array(vec![
                EvalValue::Array(vec![s("TRUE")]),
                EvalValue::Int(999),
            ])),
            1,
        );

        assert_eq!(db_set_rec_no_value_to_int(&EvalValue::Array(vec![])), 0,);

        assert_eq!(
            db_set_rec_no_value_to_int(&EvalValue::Array(vec![EvalValue::Array(vec![]),])),
            0,
        );
    }

    #[test]
    fn db_set_rec_no_string_conversion_uses_cp932_decoder() {
        // CP932/Shift-JIS 解码后是 ASCII 数字文本。
        let input = EvalValue::String(vec![b' ', b'2', b'5', b' ']);
        assert_eq!(db_set_rec_no_value_to_int(&input), 25);
    }
}

#[cfg(test)]
mod logical_truthy_compat_tests {
    use super::*;

    fn string(s: &str) -> EvalValue {
        EvalValue::String(s.as_bytes().to_vec())
    }

    #[test]
    fn string_truthy_matches_crysirror_rules() {
        assert!(!string("").truthy());
        assert!(!string("   ").truthy());
        assert!(!string("0").truthy());
        assert!(!string(" false ").truthy());
        assert!(!string("FALSE").truthy());

        assert!(string("1").truthy());
        assert!(string("true").truthy());
        assert!(string("hello").truthy());
    }

    #[test]
    fn bool_and_string_uses_truthy_for_both_operands() {
        let empty_and_true = eval_logical_bitwise(
            0,
            &[string(""), EvalValue::Bool(true)],
            LogicalBitwiseOp::And,
        )
        .unwrap();
        assert_eq!(empty_and_true, EvalValue::Bool(false));

        let text_and_true = eval_logical_bitwise(
            0,
            &[string("hello"), EvalValue::Bool(true)],
            LogicalBitwiseOp::And,
        )
        .unwrap();
        assert_eq!(text_and_true, EvalValue::Bool(true));

        let false_text_and_true = eval_logical_bitwise(
            0,
            &[string("false"), EvalValue::Bool(true)],
            LogicalBitwiseOp::And,
        )
        .unwrap();
        assert_eq!(false_text_and_true, EvalValue::Bool(false));
    }

    #[test]
    fn or_and_xor_share_bool_dispatch() {
        assert_eq!(
            eval_logical_bitwise(
                0,
                &[string("false"), EvalValue::Bool(false)],
                LogicalBitwiseOp::Or,
            )
            .unwrap(),
            EvalValue::Bool(false),
        );

        assert_eq!(
            eval_logical_bitwise(
                0,
                &[string("0"), EvalValue::Bool(true)],
                LogicalBitwiseOp::Xor,
            )
            .unwrap(),
            EvalValue::Bool(true),
        );
    }

    #[test]
    fn integer_bitwise_results_remain_integers() {
        let values = [EvalValue::Int(6), EvalValue::Int(3)];

        assert_eq!(
            eval_logical_bitwise(0, &values, LogicalBitwiseOp::And).unwrap(),
            EvalValue::Int(2),
        );
        assert_eq!(
            eval_logical_bitwise(0, &values, LogicalBitwiseOp::Or).unwrap(),
            EvalValue::Int(7),
        );
        assert_eq!(
            eval_logical_bitwise(0, &values, LogicalBitwiseOp::Xor).unwrap(),
            EvalValue::Int(5),
        );
    }
}

#[cfg(test)]
mod db_batch1_function_tests {
    use super::*;

    fn s(bytes: &[u8]) -> EvalValue {
        EvalValue::String(bytes.to_vec())
    }

    #[test]
    fn db_get_active_and_record_queries_use_value_as_str() {
        crate::memory_db::reset_tables();
        assert_eq!(db_function(0x7A, &[]).unwrap(), s(b""));

        crate::memory_db::create_table(b"123");
        assert_eq!(db_function(0x7A, &[]).unwrap(), s(b"123"));
        assert_eq!(db_function(0x65, &[]).unwrap(), EvalValue::Int(0));
        assert_eq!(db_function(0x7B, &[]).unwrap(), EvalValue::Int(-1));

        // Int parameter becomes the upstream Value::as_str() table name "123".
        assert_eq!(
            db_function(0x65, &[EvalValue::Int(123)]).unwrap(),
            EvalValue::Int(0)
        );
        assert_eq!(
            db_function(0x7B, &[EvalValue::Int(123)]).unwrap(),
            EvalValue::Int(-1)
        );
        crate::memory_db::reset_tables();
    }

    #[test]
    fn db_find_and_clear_functions_return_upstream_types() {
        crate::memory_db::reset_tables();
        crate::memory_db::create_table(b"find");
        crate::memory_db::add_file(b"vm-find.tsv", b"id int\r\n1\r\n2\r\n");
        assert!(crate::memory_db::load_tsv(b"vm-find.tsv"));

        assert_eq!(db_function(0x66, &[]).unwrap(), EvalValue::Bool(true));
        assert_eq!(db_function(0x68, &[]).unwrap(), EvalValue::Bool(true));
        assert_eq!(db_function(0x68, &[]).unwrap(), EvalValue::Bool(false));
        assert_eq!(db_function(0x67, &[]).unwrap(), EvalValue::Bool(true));

        assert_eq!(db_function(0x7C, &[]).unwrap(), EvalValue::Bool(true));
        assert_eq!(db_function(0x65, &[]).unwrap(), EvalValue::Int(0));
        assert_eq!(db_function(0x7B, &[]).unwrap(), EvalValue::Int(-1));

        assert_eq!(
            db_function(0x78, &[s(b"ignored")]).unwrap(),
            EvalValue::Bool(true)
        );
        assert_eq!(db_function(0x7A, &[]).unwrap(), s(b""));
        assert_eq!(crate::memory_db::table_count(), 0);
        crate::memory_db::reset_tables();
    }

    #[test]
    fn db_find_without_active_table_is_an_error() {
        crate::memory_db::reset_tables();
        assert!(matches!(
            db_function(0x66, &[]),
            Err(EvalError::DatabaseError(_))
        ));
        crate::memory_db::reset_tables();
    }

    #[test]
    fn db_clear_record_uses_only_first_argument() {
        crate::memory_db::reset_tables();
        crate::memory_db::create_table(b"target");
        crate::memory_db::add_file(b"vm-clear.tsv", b"id int\r\n7\r\n");
        assert!(crate::memory_db::load_tsv(b"vm-clear.tsv"));

        assert_eq!(
            db_function(0x7C, &[s(b"target"), s(b"ignored")]).unwrap(),
            EvalValue::Bool(true)
        );
        assert_eq!(crate::memory_db::db_record_count(Some(b"target")), 0);
        crate::memory_db::reset_tables();
    }
}

#[cfg(test)]
mod crysirror_date_function_tests {
    use super::*;

    fn p(type_id: u8, value: ParamValue) -> Param {
        Param { type_id, value }
    }

    fn int(v: i32) -> Param {
        p(PARAM_INT, ParamValue::Int(v))
    }

    fn var(name: &[u8]) -> Param {
        p(PARAM_VAR, ParamValue::StringBytes(name.to_vec()))
    }

    fn string(v: &[u8]) -> Param {
        p(PARAM_STR, ParamValue::StringBytes(v.to_vec()))
    }

    fn call(id: u8, args: Vec<Param>) -> Result<EvalValue, EvalError> {
        let parser = LiveParser {
            entries: vec![OpeData {
                type_id: OpeDataType::Func as u8,
                name: b"result".to_vec(),
                func: Some(id),
                operands: args,
            }],
        };
        let mut context = EvalContext::new();
        evaluate(&parser, &mut context)
    }

    #[test]
    fn encode_date_uses_livemaker_epoch_and_returns_float() {
        assert_eq!(
            call(0x33, vec![int(1899), int(12), int(30)]).unwrap(),
            EvalValue::Float(0.0)
        );
        assert_eq!(
            call(0x33, vec![int(1899), int(12), int(31)]).unwrap(),
            EvalValue::Float(1.0)
        );
        assert_eq!(
            call(0x33, vec![int(1900), int(1), int(1)]).unwrap(),
            EvalValue::Float(2.0)
        );
    }

    #[test]
    fn encode_time_returns_fraction_of_day() {
        assert_eq!(
            call(0x34, vec![int(0), int(0), int(0)]).unwrap(),
            EvalValue::Float(0.0)
        );
        assert_eq!(
            call(0x34, vec![int(12), int(0), int(0)]).unwrap(),
            EvalValue::Float(0.5)
        );
        assert_eq!(
            call(0x34, vec![int(1), int(30), int(0)]).unwrap(),
            EvalValue::Float(5400.0 / 86400.0)
        );
    }

    #[test]
    fn date_getters_decode_date_and_time_components() {
        assert_eq!(call(0x37, vec![int(2)]).unwrap(), EvalValue::Int(1900));
        assert_eq!(call(0x38, vec![int(2)]).unwrap(), EvalValue::Int(1));
        assert_eq!(call(0x39, vec![int(2)]).unwrap(), EvalValue::Int(1));
        assert_eq!(
            call(
                0x3A,
                vec![p(
                    PARAM_FLOAT,
                    ParamValue::Float80([0, 0, 0, 0, 0, 0, 0, 0x80, 0xfe, 0x3f])
                )]
            )
            .unwrap(),
            EvalValue::Int(12)
        );
        assert_eq!(
            call(
                0x3B,
                vec![p(
                    PARAM_FLOAT,
                    ParamValue::Float80([0, 0, 0, 0, 0, 0, 0, 0x80, 0xfe, 0x3f])
                )]
            )
            .unwrap(),
            EvalValue::Int(0)
        );
        assert_eq!(call(0x3C, vec![int(2)]).unwrap(), EvalValue::Int(0));
    }

    #[test]
    fn negative_serial_uses_absolute_fraction_for_time() {
        let (_, hms, _) = crysirror_decode_date(-1.25).unwrap();
        assert_eq!(hms, [6, 0, 0]);

        let (date, _, _) = crysirror_decode_date(-1.25).unwrap();
        assert_eq!(date, chrono::NaiveDate::from_ymd_opt(1899, 12, 29).unwrap());
    }

    #[test]
    fn weekday_number_and_strings_match_crysirror() {
        // 1899-12-30 is Saturday; serial 1 is Sunday.
        assert_eq!(call(0x3D, vec![int(1)]).unwrap(), EvalValue::Int(1));
        assert_eq!(
            call(0x3E, vec![int(1)]).unwrap(),
            EvalValue::String(b"Sunday".to_vec())
        );

        let expected = encoding_rs::SHIFT_JIS.encode("日").0.into_owned();
        assert_eq!(
            call(0x3F, vec![int(1)]).unwrap(),
            EvalValue::String(expected)
        );
    }

    #[test]
    fn decode_date_writes_three_by_ref_outputs() {
        let parser = LiveParser {
            entries: vec![OpeData {
                type_id: OpeDataType::Func as u8,
                name: b"decode_result".to_vec(),
                func: Some(0x35),
                operands: vec![
                    p(
                        PARAM_FLOAT,
                        ParamValue::Float80([0, 0, 0, 0, 0, 0, 0, 0x80, 0x00, 0x40]),
                    ),
                    var(b"year"),
                    var(b"month"),
                    var(b"day"),
                ],
            }],
        };

        let mut context = EvalContext::new();
        assert_eq!(evaluate(&parser, &mut context).unwrap(), EvalValue::Int(0));
        assert_eq!(context.get(b"year"), Some(&EvalValue::Int(1900)));
        assert_eq!(context.get(b"month"), Some(&EvalValue::Int(1)));
        assert_eq!(context.get(b"day"), Some(&EvalValue::Int(1)));
    }

    #[test]
    fn decode_time_writes_three_by_ref_outputs() {
        let parser = LiveParser {
            entries: vec![OpeData {
                type_id: OpeDataType::Func as u8,
                name: b"decode_time_result".to_vec(),
                func: Some(0x36),
                operands: vec![
                    p(
                        PARAM_FLOAT,
                        ParamValue::Float80([0, 0, 0, 0, 0, 0, 0, 0x80, 0xfe, 0x3f]),
                    ),
                    var(b"hour"),
                    var(b"minute"),
                    var(b"second"),
                ],
            }],
        };

        let mut context = EvalContext::new();
        assert_eq!(evaluate(&parser, &mut context).unwrap(), EvalValue::Int(0));
        assert_eq!(context.get(b"hour"), Some(&EvalValue::Int(12)));
        assert_eq!(context.get(b"minute"), Some(&EvalValue::Int(0)));
        assert_eq!(context.get(b"second"), Some(&EvalValue::Int(0)));
    }

    #[test]
    fn date_string_float_conversion_matches_crysirror() {
        assert_eq!(
            crysirror_value_as_f64(&EvalValue::String(b" 12.5 ".to_vec())).unwrap(),
            12.5
        );
        assert_eq!(
            crysirror_value_as_f64(&EvalValue::String(b"bad".to_vec())).unwrap(),
            0.0
        );
        assert_eq!(crysirror_value_as_f64(&EvalValue::Bool(true)).unwrap(), 1.0);
    }

    #[test]
    fn invalid_dates_and_serials_are_rejected() {
        assert!(call(0x33, vec![int(1900), int(2), int(30)]).is_err());
        assert!(call(0x34, vec![int(24), int(0), int(0)]).is_err());
        assert!(crysirror_decode_date(f64::NAN).is_err());
        assert!(crysirror_decode_date(4_000_000.0).is_err());
    }

    #[test]
    fn decode_functions_require_three_output_variables() {
        let result = call(0x35, vec![int(1), int(0), int(0), int(0)]);
        assert!(result.is_err());
    }

    #[test]
    fn encode_functions_require_exact_arity() {
        assert!(call(0x33, vec![int(1900), int(1)]).is_err());
        assert!(call(0x34, vec![int(1), int(2)]).is_err());
    }
}

#[cfg(test)]
mod render_list_tests {
    use super::*;

    fn ctx(objects: &[(&str, u8)]) -> EvalContext {
        let mut c = EvalContext::default();
        for (name, kind) in objects {
            c.register_object_with_kind(name.as_bytes().to_vec(), *kind);
        }
        c
    }
    fn set(c: &mut EvalContext, name: &str, prop: u8, value: i64) {
        c.set_object_property(name.as_bytes(), prop, EvalValue::Int(value));
    }
    fn parent(c: &mut EvalContext, child: &str, parent: &[u8]) {
        c.set_object_property(child.as_bytes(), 1, EvalValue::String(parent.to_vec()));
    }
    fn names(c: &EvalContext) -> Vec<String> {
        c.render_list().iter().map(|i| String::from_utf8_lossy(&i.name).into_owned()).collect()
    }

    fn pos(c: &EvalContext, name: &str) -> (i64, i64) {
        let i = c.render_list().into_iter().find(|i| i.name == name.as_bytes()).unwrap();
        (i.x, i.y)
    }

    #[test]
    fn child_position_is_relative_to_parent_box() {
        let mut c = ctx(&[("box", 8), ("child", 9)]);
        parent(&mut c, "child", b"box");
        set(&mut c, "box", 3, 100);
        set(&mut c, "box", 4, 450);
        set(&mut c, "child", 3, 20);
        assert_eq!(pos(&c, "child"), (120, 450));
    }

    #[test]
    fn offset_plus_and_flip_move_the_picture() {
        crate::memory_db::set_image_sizes(&[(b"p.gal".to_vec(), 40, 20)]);
        let mut c = ctx(&[("img", 9)]);
        c.set_object_property(b"img", 2, EvalValue::String(b"p.gal".to_vec()));
        for (prop, v) in [(3, 100), (4, 100), (13, 10), (14, 5), (159, 3)] {
            set(&mut c, "img", prop, v);
        }
        assert_eq!(pos(&c, "img"), (93, 95));
        set(&mut c, "img", 111, 1);
        assert_eq!(pos(&c, "img"), (74, 95)); // 镜像后 OFFSETX = 40-1-10
        crate::memory_db::set_image_sizes(&[]);
    }

    #[test]
    fn gauge_tiles_left_cell_by_value() {
        crate::memory_db::set_image_sizes(&[(b"g.gal".to_vec(), 200, 10)]);
        let mut c = ctx(&[("g", 0x35)]);
        c.set_object_property(b"g", 2, EvalValue::String(b"g.gal".to_vec()));
        set(&mut c, "g", 124, 100);
        set(&mut c, "g", 125, 40);
        assert_eq!(c.render_list()[0].parts, Some(vec![[0, 0, 40, 10, 0, 0, 40, 10]]));
        set(&mut c, "g", 157, 150);
        set(&mut c, "g", 125, 100);
        assert_eq!(
            c.render_list()[0].parts,
            Some(vec![[0, 0, 100, 10, 0, 0, 100, 10], [100, 0, 50, 10, 0, 0, 50, 10]])
        );
        crate::memory_db::set_image_sizes(&[]);
    }

    #[test]
    fn cinema_flags_come_from_properties() {
        let mut c = ctx(&[("fx", 9)]);
        assert!(!c.render_list()[0].repeat && !c.render_list()[0].autoscrap);
        set(&mut c, "fx", 29, 1);
        set(&mut c, "fx", 71, 1);
        assert!(c.render_list()[0].repeat && c.render_list()[0].autoscrap);
    }

    #[test]
    fn damage_holds_then_drains_the_lost_strip() {
        crate::memory_db::set_image_sizes(&[(b"g.gal".to_vec(), 200, 10)]);
        let mut c = ctx(&[("g", 0x35)]);
        c.set_object_property(b"g", 2, EvalValue::String(b"g.gal".to_vec()));
        for (p, v) in [(124, 100), (125, 80), (26, 200)] {
            set(&mut c, "g", p, v);
        }
        c.tick_gauges(1000);
        assert!(!c.gauges_active());
        set(&mut c, "g", 125, 40);
        assert!(c.gauges_active());
        assert_eq!(
            c.render_list()[0].parts,
            Some(vec![[0, 0, 40, 10, 0, 0, 40, 10], [40, 0, 40, 10, 140, 0, 40, 10]])
        );
        c.tick_gauges(40);
        assert_eq!(c.render_list()[0].parts.as_ref().unwrap()[1][2], 20);
        c.tick_gauges(40);
        assert!(!c.gauges_active());
        crate::memory_db::set_image_sizes(&[]);
    }

    #[test]
    fn box_reports_size_and_colours() {
        let mut c = ctx(&[("b", 8)]);
        for (p, v) in [(5, 800), (6, 600), (8, 0x0000FF)] {
            set(&mut c, "b", p, v);
        }
        assert_eq!(c.render_list()[0].fill, Some([800, 600, 255, 0, 0]));
    }

    #[test]
    fn zoom_pivots_on_the_offset_point() {
        crate::memory_db::set_image_sizes(&[(b"z.gal".to_vec(), 40, 20)]);
        let mut c = ctx(&[("img", 9)]);
        c.set_object_property(b"img", 2, EvalValue::String(b"z.gal".to_vec()));
        for (p, v) in [(3, 100), (4, 100), (13, 20), (14, 10)] {
            set(&mut c, "img", p, v);
        }
        assert_eq!(c.render_list()[0].transform, None);
        set(&mut c, "img", 7, 512);
        set(&mut c, "img", 132, 512);
        let item = &c.render_list()[0];
        assert_eq!((item.x, item.y), (60, 80));
        assert_eq!(item.transform, Some([100.0, 100.0, 20.0, 10.0, 2.0, 2.0, 0.0]));
        crate::memory_db::set_image_sizes(&[]);
    }

    #[test]
    fn brightness_defaults_to_full_and_clamps() {
        let mut c = ctx(&[("img", 9)]);
        assert_eq!(c.render_list()[0].brightness, 255);
        set(&mut c, "img", 42, -255);
        assert_eq!(c.render_list()[0].brightness, 0);
    }

    #[test]
    fn hidden_parent_hides_subtree() {
        let mut c = ctx(&[("box", 8), ("child", 9)]);
        parent(&mut c, "child", b"box");
        assert_eq!(names(&c), ["box", "child"]);
        c.set_object_property(b"box", 47, EvalValue::String(Vec::new()));
        assert!(names(&c).is_empty());
    }

    #[test]
    fn alpha_multiplies_down_the_chain() {
        let mut c = ctx(&[("box", 8), ("child", 9)]);
        parent(&mut c, "child", b"box");
        set(&mut c, "box", 11, 128);
        set(&mut c, "child", 11, 128);
        assert_eq!(c.render_list()[1].alpha, 64);
    }

    #[test]
    fn children_follow_parent_and_siblings_sort_by_priority_then_serial() {
        let mut c = ctx(&[("a", 9), ("b", 9), ("c", 9), ("kid", 9)]);
        parent(&mut c, "kid", b"b");
        set(&mut c, "a", 12, 5);
        set(&mut c, "kid", 12, 999);
        assert_eq!(names(&c), ["b", "kid", "c", "a"]);
    }

    #[test]
    fn back_screen_cabinet_and_non_visual_are_not_drawn() {
        let mut c = ctx(&[("back", 9), ("cab", 0x3B), ("stored", 9), ("timer", 0x0B)]);
        parent(&mut c, "back", &[1]);
        parent(&mut c, "stored", b"cab");
        assert_eq!(names(&c), ["cab"]);
        c.set_primary_screen(1);
        assert_eq!(names(&c), ["back"]);
    }
}
