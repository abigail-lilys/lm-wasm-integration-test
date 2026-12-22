//! `TLiveParser` evaluation and the `OpeFuncType` function inventory.
//!
//! A parser is a list of three-address entries. `____N` names are parser
//! temporaries; `____d_N` temporaries are produced by `DimTo` and stay bound
//! to the array element they read, so `To ____d_N` writes through to it
//! (chart evidence: `s[i] = s[i] ++ "_2"` compiles to
//! `DimTo ____d_1(s,i); DimTo ____d_2(s,i); ComboStr ____3; To ____d_2`).
//! Function arguments that name a variable or element are passed by
//! reference, which `Delete`, `StringToArray`, `AddArray` and similar use.
//!
//! String functions follow the Delphi RTL contracts their names denote
//! (`Length`/`Copy`/`Pos` count CP932 bytes, `J*` count characters,
//! 1-based indices). Coercion follows the LiveNovel help note ("`x = 1 +
//! "2"` gives 3 when `x` is an Int"); the rest is inferred.
use crate::lsb::{Expr, Op, OpeData, Param};
pub use crate::value::{LValue, Value, VarType};
use anyhow::{Context, Result, bail, ensure};
use std::collections::BTreeMap;

/// Everything an expression can reach outside its own temporaries.
pub trait Env {
    fn read(&mut self, name: &str) -> Result<Value>;
    fn write(&mut self, target: &LValue, value: Value) -> Result<()>;
    /// Functions that need VM, object, history, file or host state.
    fn call(&mut self, func: Func, args: &[Value], refs: &[Option<LValue>]) -> Result<Value>;
    fn random(&mut self) -> f64;
}

#[derive(Clone)]
struct Slot {
    value: Value,
    target: Option<LValue>,
}

/// A script command may yield while a desktop dialog or image capture is
/// pending. Keep completed parser entries (including temporary references)
/// so resuming never repeats assignments or function side effects.
#[derive(Default)]
pub(crate) struct EvalJournal {
    completed:Vec<Value>,
    parser:usize,
    current:Vec<(Value,Option<Slot>)>,
}
impl EvalJournal {
    pub fn rewind(&mut self){self.parser=0;}
    pub fn run(&mut self,e:&Expr,env:&mut dyn Env)->Result<Value>{
        if let Some(v)=self.completed.get(self.parser){self.parser+=1;return Ok(v.clone());}
        let mut temps=BTreeMap::new();
        let mut last=Value::Int(0);
        for (i,entry) in e.entries.iter().enumerate(){
            if let Some((v,slot))=self.current.get(i){
                if let Some(slot)=slot{temps.insert(entry.name.as_str(),slot.clone());}
                last=v.clone();
            }else{
                last=eval_entry(entry,&mut temps,env).with_context(||format!("expression entry {:?} {}",entry.op,entry.name))?;
                self.current.push((last.clone(),temps.get(entry.name.as_str()).cloned()));
            }
        }
        self.current.clear();self.completed.push(last.clone());self.parser+=1;
        Ok(last)
    }
}

/// Evaluate a parser; returns the value of its final entry.
pub fn eval(expr: &Expr, env: &mut dyn Env) -> Result<Value> {
    let mut temps: BTreeMap<&str, Slot> = BTreeMap::new();
    let mut last = Value::Int(0);
    for entry in &expr.entries {
        let value = eval_entry(entry, &mut temps, env).with_context(|| format!("expression entry {:?} {}", entry.op, entry.name))?;
        last = value;
    }
    Ok(last)
}

/// Value-or-default for optional command operands (empty parser).
pub fn eval_or(expr: &Expr, env: &mut dyn Env, default: Value) -> Result<Value> {
    if expr.is_empty() { Ok(default) } else { eval(expr, env) }
}

fn operand(p: &Param, temps: &BTreeMap<&str, Slot>, env: &mut dyn Env) -> Result<Slot> {
    Ok(match p {
        Param::Int(v) => Slot { value: Value::Int(*v), target: None },
        Param::Float(v) => Slot { value: Value::Float(*v), target: None },
        Param::Flag(v) => Slot { value: Value::Flag(*v != 0), target: None },
        Param::Str(s) => Slot { value: Value::Str(s.clone()), target: None },
        Param::Var(name) => match temps.get(name.as_str()) {
            Some(slot) => slot.clone(),
            None => Slot { value: env.read(name)?, target: Some(LValue::var(name)) },
        },
    })
}

fn eval_entry<'a>(e: &'a OpeData, temps: &mut BTreeMap<&'a str, Slot>, env: &mut dyn Env) -> Result<Value> {
    let store = |temps: &mut BTreeMap<&'a str, Slot>, env: &mut dyn Env, slot: Slot| -> Result<Value> {
        let value = slot.value.clone();
        if e.name.starts_with("____") {
            temps.insert(e.name.as_str(), slot);
        } else if !e.name.is_empty() {
            env.write(&LValue::var(&e.name), value.clone())?;
        }
        Ok(value)
    };
    if e.op == Op::Func {
        let func = Func::from_u8(e.func.context("function entry without id")?)?;
        let mut args = Vec::with_capacity(e.operands.len());
        let mut refs = Vec::with_capacity(e.operands.len());
        for p in &e.operands {
            // A by-reference argument may name a variable that the call
            // creates or fills (`StringToArray(s, arr)`); unreadable names
            // pass as empty strings with their reference.
            let slot = match operand(p, temps, env) {
                Ok(slot) => slot,
                Err(err) => match p {
                    Param::Var(n) if !func.reads_all_args() => Slot { value: Value::Str(String::new()), target: Some(LValue::var(n)) },
                    _ => return Err(err),
                },
            };
            args.push(slot.value);
            refs.push(slot.target);
        }
        let value = call(func, &args, &refs, env)?;
        return store(temps, env, Slot { value, target: None });
    }
    if e.op == Op::DimTo {
        ensure!(!e.operands.is_empty(), "DimTo without array");
        let base = operand(&e.operands[0], temps, env)?;
        let mut index = Vec::new();
        for p in &e.operands[1..] {
            index.push(operand(p, temps, env)?.value.as_int());
        }
        let value = match &base.value {
            // Delphi `s[i]` on a string: the i-th CP932 byte (1-based).
            Value::Str(s) if !matches!(base.target.as_ref(), Some(t) if t.name.starts_with('@')) && index.len() == 1 && !s.is_empty() => {
                let bytes = sjis(s);
                usize::try_from(index[0] - 1).ok().and_then(|i| bytes.get(i)).map_or(Value::Str(String::new()), |b| Value::Str(from_sjis(&[*b])))
            }
            other => crate::value::element(other, &index),
        };
        let target = base.target.map(|mut t| {
            t.index.extend(index);
            t
        });
        return store(temps, env, Slot { value, target });
    }
    if e.op == Op::To {
        let slot = operand(e.operands.last().context("To without operand")?, temps, env)?;
        if e.name.starts_with("____d_") {
            if let Some(target) = temps.get(e.name.as_str()).and_then(|s| s.target.clone()) {
                env.write(&target, slot.value.clone())?;
                temps.insert(e.name.as_str(), Slot { value: slot.value.clone(), target: Some(target) });
                return Ok(slot.value);
            }
        }
        return store(temps, env, slot);
    }
    let mut args = Vec::with_capacity(e.operands.len());
    for p in &e.operands {
        args.push(operand(p, temps, env)?.value);
    }
    let value = binary(e.op, &args)?;
    store(temps, env, Slot { value, target: None })
}

/// Binary/unary operators other than To/DimTo/Func.
pub fn binary(op: Op, args: &[Value]) -> Result<Value> {
    let two = || -> Result<(&Value, &Value)> {
        ensure!(args.len() == 2, "operator {op:?} takes 2 operands, got {}", args.len());
        Ok((&args[0], &args[1]))
    };
    Ok(match op {
        Op::None => args.last().cloned().unwrap_or(Value::Int(0)),
        Op::Plus => {
            let (a, b) = two()?;
            match (a, b) {
                (Value::Str(x), Value::Str(y)) => Value::Str(format!("{x}{y}")),
                (Value::Str(s), n) | (n, Value::Str(s)) if n.is_numeric() => match s.trim().parse::<f64>() {
                    Ok(_) => arith(a, b, |x, y| x.wrapping_add(y), |x, y| x + y),
                    Err(_) => Value::Str(format!("{}{}", a.as_str(), b.as_str())),
                },
                _ => arith(a, b, |x, y| x.wrapping_add(y), |x, y| x + y),
            }
        }
        Op::Minus => {
            let (a, b) = two()?;
            arith(a, b, |x, y| x.wrapping_sub(y), |x, y| x - y)
        }
        Op::Mul => {
            let (a, b) = two()?;
            arith(a, b, |x, y| x.wrapping_mul(y), |x, y| x * y)
        }
        Op::Div => {
            let (a, b) = two()?;
            if matches!(a, Value::Float(_)) || matches!(b, Value::Float(_)) {
                Value::Float(a.as_float() / b.as_float())
            } else {
                let d = b.as_int();
                ensure!(d != 0, "integer division by zero");
                Value::Int(a.as_int().wrapping_div(d))
            }
        }
        Op::Mod => {
            let (a, b) = two()?;
            let d = b.as_int();
            ensure!(d != 0, "modulo by zero");
            Value::Int(a.as_int().wrapping_rem(d))
        }
        Op::Or | Op::And | Op::Xor => {
            let (a, b) = two()?;
            if matches!(a, Value::Flag(_)) || matches!(b, Value::Flag(_)) {
                let (x, y) = (a.truthy(), b.truthy());
                Value::Flag(match op {
                    Op::Or => x || y,
                    Op::And => x && y,
                    _ => x ^ y,
                })
            } else {
                let (x, y) = (a.as_int(), b.as_int());
                Value::Int(match op {
                    Op::Or => x | y,
                    Op::And => x & y,
                    _ => x ^ y,
                })
            }
        }
        Op::ShiftL => {
            let (a, b) = two()?;
            Value::Int(a.as_int().wrapping_shl(b.as_int() as u32))
        }
        Op::ShiftR => {
            let (a, b) = two()?;
            Value::Int(a.as_int().wrapping_shr(b.as_int() as u32))
        }
        Op::ComboStr => {
            let (a, b) = two()?;
            Value::Str(format!("{}{}", a.as_str(), b.as_str()))
        }
        Op::Equal | Op::NEqual | Op::Big | Op::Small | Op::EBig | Op::ESmall => {
            let (a, b) = two()?;
            let ord = compare(a, b);
            Value::Flag(match op {
                Op::Equal => ord == std::cmp::Ordering::Equal,
                Op::NEqual => ord != std::cmp::Ordering::Equal,
                Op::Big => ord == std::cmp::Ordering::Greater,
                Op::Small => ord == std::cmp::Ordering::Less,
                Op::EBig => ord != std::cmp::Ordering::Less,
                _ => ord != std::cmp::Ordering::Greater,
            })
        }
        Op::To | Op::DimTo | Op::Func => bail!("operator {op:?} is not binary"),
    })
}

fn arith(a: &Value, b: &Value, int: impl Fn(i32, i32) -> i32, float: impl Fn(f64, f64) -> f64) -> Value {
    let is_float = |v: &Value| matches!(v, Value::Float(_)) || matches!(v, Value::Str(s) if s.contains('.'));
    if is_float(a) || is_float(b) {
        Value::Float(float(a.as_float(), b.as_float()))
    } else {
        Value::Int(int(a.as_int(), b.as_int()))
    }
}

pub fn compare(a: &Value, b: &Value) -> std::cmp::Ordering {
    let numeric_str = |s: &str| s.trim().parse::<f64>().is_ok();
    match (a, b) {
        (Value::Str(x), Value::Str(y)) => x.cmp(y),
        // A flag compares with TRUE/FALSE text and numbers alike.
        (Value::Flag(f), Value::Str(s)) | (Value::Str(s), Value::Flag(f)) if !numeric_str(s) => {
            let ord = f.cmp(&Value::Str(s.clone()).truthy());
            if matches!(a, Value::Flag(_)) { ord } else { ord.reverse() }
        }
        (Value::Str(s), n) | (n, Value::Str(s)) if n.is_numeric() && !numeric_str(s) => a.as_str().cmp(&b.as_str()),
        _ if matches!(a, Value::Float(_)) || matches!(b, Value::Float(_)) => {
            a.as_float().partial_cmp(&b.as_float()).unwrap_or(std::cmp::Ordering::Equal)
        }
        _ => a.as_int().cmp(&b.as_int()),
    }
}

pub fn sjis(s: &str) -> Vec<u8> {
    encoding_rs::SHIFT_JIS.encode(s).0.into_owned()
}
pub fn from_sjis(b: &[u8]) -> String {
    encoding_rs::SHIFT_JIS.decode(b).0.into_owned()
}

/// Implementation state of one function id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FuncStatus {
    /// Value function implemented here (may write by-reference arguments).
    Pure,
    /// Implemented by the VM (`Env::call`) against its own state.
    Vm,
    /// No implementation: evaluation fails with the function name.
    Open,
}

macro_rules! funcs {
    ($($id:literal $name:ident $status:ident;)*) => {
        /// `OpeFuncType` 0x00..=0xAA.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        #[allow(clippy::upper_case_acronyms)]
        pub enum Func { $($name = $id,)* }
        impl Func {
            pub fn from_u8(v: u8) -> Result<Self> {
                match v { $($id => Ok(Self::$name),)* other => bail!("LiveMaker function {other:#x}") }
            }
            pub fn name(self) -> &'static str {
                match self { $(Self::$name => stringify!($name),)* }
            }
            pub fn status(self) -> FuncStatus {
                match self { $(Self::$name => FuncStatus::$status,)* }
            }
        }
        pub const FUNCS: &[Func] = &[$(Func::$name,)*];
    };
}


funcs! {
    0x00 IntToStr Pure; 0x01 IntToHex Pure; 0x02 GetProp Vm; 0x03 SetProp Vm; 0x04 GetArraySize Vm;
    0x05 Length Pure; 0x06 JLength Pure; 0x07 Copy Pure; 0x08 JCopy Pure; 0x09 Delete Pure;
    0x0A JDelete Pure; 0x0B Insert Pure; 0x0C JInsert Pure; 0x0D CompareStr Pure; 0x0E CompareText Pure;
    0x0F Pos Pure; 0x10 JPos Pure; 0x11 Trim Pure; 0x12 JTrim Pure; 0x13 Exists Vm;
    0x14 Not Pure; 0x15 SetArray Vm; 0x16 FillMem Vm; 0x17 CopyMem Vm; 0x18 GetCheck Vm;
    0x19 SetCheck Vm; 0x1A Random Pure; 0x1B GetSaveCaption Vm; 0x1C ArrayToString Vm; 0x1D StringToArray Vm;
    0x1E IndexOfStr Vm; 0x1F SortStr Pure; 0x20 ListCompo Vm; 0x21 ToClientX Vm; 0x22 ToClientY Vm;
    0x23 ToScreenX Vm; 0x24 ToScreenY Vm; 0x25 Int Pure; 0x26 Float Pure; 0x27 Sin Pure;
    0x28 Cos Pure; 0x29 Tan Pure; 0x2A ArcSin Pure; 0x2B ArcCos Pure; 0x2C ArcTan Pure;
    0x2D ArcTan2 Pure; 0x2E Hypot Pure; 0x2F IndexOfMenu Vm; 0x30 Abs Pure; 0x31 Fabs Pure;
    0x32 VarExists Vm; 0x33 EncodeDate Pure; 0x34 EncodeTime Pure; 0x35 DecodeDate Pure; 0x36 DecodeTime Pure;
    0x37 GetYear Pure; 0x38 GetMonth Pure; 0x39 GetDay Pure; 0x3A GetHour Pure; 0x3B GetMin Pure;
    0x3C GetSec Pure; 0x3D GetWeek Pure; 0x3E GetWeekStr Pure; 0x3F GetWeekJStr Pure; 0x40 FixStr Pure;
    0x41 GetDisplayMode Vm; 0x42 AddArray Vm; 0x43 InsertArray Vm; 0x44 DeleteArray Vm; 0x45 InPrimary Vm;
    0x46 CopyArray Vm; 0x47 FileExists Vm; 0x48 LoadTextFile Vm; 0x49 LowerCase Pure; 0x4A UpperCase Pure;
    0x4B ExtractFilePath Pure; 0x4C ExtractFileName Pure; 0x4D ExtractFileExt Pure; 0x4E IsPathDelimiter Pure; 0x4F AddBackSlash Pure;
    0x50 ChangeFileExt Pure; 0x51 IsDelimiter Pure; 0x52 StringOfChar Pure; 0x53 StringReplace Pure; 0x54 AssignTemp Vm;
    0x55 HanToZen Pure; 0x56 ZenToHan Pure; 0x57 DBCreateTable Vm; 0x58 DBSetActive Vm; 0x59 DBAddField Vm;
    0x5A DBSetRecNo Vm; 0x5B DBInsert Vm; 0x5C DBDelete Vm; 0x5D DBGetInt Vm; 0x5E DBSetInt Vm;
    0x5F DBGetFloat Vm; 0x60 DBSetFloat Vm; 0x61 DBGetBool Vm; 0x62 DBSetBool Vm; 0x63 DBGetStr Vm;
    0x64 DBSetStr Vm; 0x65 DBRecordCount Vm; 0x66 DBFindFirst Vm; 0x67 DBFindLast Vm; 0x68 DBFindNext Vm;
    0x69 DBFindPrior Vm; 0x6A DBLocate Vm; 0x6B DBLoadTsvFile Vm; 0x6C DBDirectGetInt Vm; 0x6D DBDirectSetInt Vm;
    0x6E DBDirectGetFloat Vm; 0x6F DBDirectSetFloat Vm; 0x70 DBDirectGetBool Vm; 0x71 DBDirectSetBool Vm; 0x72 DBDirectGetStr Vm;
    0x73 DBDirectSetStr Vm; 0x74 DBCopyTable Vm; 0x75 DBDeleteTable Vm; 0x76 DBInsertTable Vm; 0x77 DBCopy Vm;
    0x78 DBClearTable Vm; 0x79 DBSort Vm; 0x7A DBGetActive Vm; 0x7B DBGetRecNo Vm; 0x7C DBClearRecord Vm;
    0x7D SetWallPaper Vm; 0x7E Min Pure; 0x7F Max Pure; 0x80 Fmin Pure; 0x81 Fmax Pure;
    0x82 GetVarType Vm; 0x83 GetEnabled Vm; 0x84 SetEnabled Vm; 0x85 AddDelimiter Pure; 0x86 ListSaveCaption Vm;
    0x87 OpenUrl Vm; 0x88 Calc Vm; 0x89 SaveScreen Vm; 0x8A StrToIntDef Pure; 0x8B StrToFloatDef Pure;
    0x8C GetVisible Vm; 0x8D SetVisible Vm; 0x8E GetHistoryCount Vm; 0x8F GetHistoryMaxCount Vm; 0x90 SetHistoryMaxCount Vm;
    0x91 GetGroupIndex Vm; 0x92 GetSelected Vm; 0x93 SetSelected Vm; 0x94 SelectOpenFile Vm; 0x95 SelectSaveFile Vm;
    0x96 SelectDirectory Vm; 0x97 ExtractFile Vm; 0x98 Chr Pure; 0x99 Ord Pure; 0x9A InCabinet Vm;
    0x9B PushVar Vm; 0x9C PopVar Vm; 0x9D DeleteStack Vm; 0x9E CopyFile Vm; 0x9F DBGetTableCount Vm;
    0xA0 DBGetTable Vm; 0xA1 CreateObject Vm; 0xA2 DeleteObject Vm; 0xA3 GetItem Vm; 0xA4 UniqueArray Pure;
    0xA5 TrimArray Vm; 0xA6 GetImeOpened Vm; 0xA7 SetImeOpened Vm; 0xA8 Alert Vm; 0xA9 GetCinemaProp Vm;
    0xAA SetCinemaProp Vm;
}

impl Func {
    /// Functions whose every argument must be readable (no by-reference
    /// output arguments).
    fn reads_all_args(self) -> bool {
        !matches!(
            self,
            Func::SelectOpenFile | Func::SelectSaveFile | Func::SelectDirectory | Func::ListSaveCaption | Func::DecodeDate | Func::DecodeTime | Func::StringToArray | Func::SetArray | Func::FillMem | Func::CopyMem | Func::CopyArray | Func::AddArray
                | Func::ListCompo | Func::LoadTextFile | Func::VarExists | Func::GetDisplayMode | Func::PopVar
                | Func::Delete | Func::JDelete | Func::Insert | Func::JInsert | Func::DBGetTable
        )
    }
}

fn arg(args: &[Value], i: usize, func: Func) -> Result<&Value> {
    args.get(i).with_context(|| format!("{} needs argument {}", func.name(), i + 1))
}

/// 1-based Delphi substring over a sequence.
fn copy<T: Clone>(items: &[T], index: i32, count: i32) -> Vec<T> {
    let start = (index.max(1) - 1) as usize;
    if start >= items.len() || count <= 0 {
        return Vec::new();
    }
    let end = start.saturating_add(count as usize).min(items.len());
    items[start..end].to_vec()
}
fn delete<T: Clone>(items: &[T], index: i32, count: i32) -> Vec<T> {
    if index < 1 {
        return items.to_vec();
    }
    let start = (index - 1) as usize;
    if start >= items.len() || count <= 0 {
        return items.to_vec();
    }
    let end = start.saturating_add(count as usize).min(items.len());
    [&items[..start], &items[end..]].concat()
}
fn insert<T: Clone>(items: &[T], sub: &[T], index: i32) -> Vec<T> {
    let at = ((index.max(1) - 1) as usize).min(items.len());
    [&items[..at], sub, &items[at..]].concat()
}
fn pos<T: PartialEq>(hay: &[T], needle: &[T]) -> i32 {
    if needle.is_empty() || needle.len() > hay.len() {
        return 0;
    }
    hay.windows(needle.len()).position(|w| w == needle).map_or(0, |p| p as i32 + 1)
}
fn ord_to_int(o: std::cmp::Ordering) -> i32 {
    match o {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

// The two optional booleans are packed by the v117 dispatcher, case 83.
// Track original character boundaries so replacing a Japanese/Latin mixed
// string never slices inside a multibyte character after case mapping.
fn replace_text(text:&str,old:&str,new:&str,all:bool,insensitive:bool)->String{
    if old.is_empty(){return text.to_owned()}
    let max=if all{usize::MAX}else{1};
    if !insensitive{return text.replacen(old,new,max)}
    let mut folded=String::new();
    let mut boundaries=Vec::with_capacity(text.len().min(4096));
    for (offset,ch) in text.char_indices(){
        boundaries.push((folded.len(),offset));
        folded.extend(ch.to_uppercase());
    }
    boundaries.push((folded.len(),text.len()));
    let needle=old.to_uppercase();
    let original=|index|boundaries.binary_search_by_key(&index,|p|p.0).ok().map(|i|boundaries[i].1);
    let mut written=String::new();
    let mut last=0;
    for (start,end) in folded.match_indices(&needle).filter_map(|(i,matched)|Some((original(i)?,original(i+matched.len())?))).take(max) {
        written.push_str(&text[last..start]);
        written.push_str(new);
        last=end;
    }
    written.push_str(&text[last..]);
    written
}

fn date_epoch() -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(1899, 12, 30).unwrap()
}

fn call(func: Func, args: &[Value], refs: &[Option<LValue>], env: &mut dyn Env) -> Result<Value> {
    let s = |i: usize| -> Result<String> { Ok(arg(args, i, func)?.as_str()) };
    let n = |i: usize| -> Result<i32> { Ok(arg(args, i, func)?.as_int()) };
    let f = |i: usize| -> Result<f64> { Ok(arg(args, i, func)?.as_float()) };
    let chars = |t: &str| t.chars().collect::<Vec<_>>();
    // Write a string result back through argument `i` when it is a reference.
    let write_back = |i: usize, v: &str, env: &mut dyn Env| -> Result<()> {
        if let Some(Some(t)) = refs.get(i) {
            env.write(t, Value::Str(v.to_owned()))?;
        }
        Ok(())
    };
    use Func::*;
    Ok(match func {
        EncodeDate => {
            let date = chrono::NaiveDate::from_ymd_opt(n(0)?, n(1)? as u32, n(2)? as u32).context("invalid EncodeDate date")?;
            Value::Float((date - date_epoch()).num_days() as f64)
        }
        EncodeTime => {
            use chrono::Timelike;
            let time = chrono::NaiveTime::from_hms_opt(n(0)? as u32, n(1)? as u32, n(2)? as u32).context("invalid EncodeTime time")?;
            Value::Float(f64::from(time.num_seconds_from_midnight()) / 86400.)
        }
        DecodeDate | DecodeTime | GetYear | GetMonth | GetDay | GetHour | GetMin | GetSec | GetWeek | GetWeekStr | GetWeekJStr => {
            use chrono::Datelike;
            let serial = f(0)?;
            ensure!(serial.is_finite() && serial.abs() < 4_000_000., "invalid LiveMaker date");
            let millis = (serial.abs().fract() * 86400000.).round() as i64;
            let days = serial.trunc() as i64 + millis / 86400000;
            let seconds = ((millis % 86400000) / 1000) as i32;
            let date = date_epoch().checked_add_signed(chrono::TimeDelta::days(days)).context("LiveMaker date out of range")?;
            let ymd = [date.year(), date.month() as i32, date.day() as i32];
            let hms = [seconds / 3600, seconds / 60 % 60, seconds % 60];
            let weekday = date.weekday().num_days_from_sunday() as usize;
            match func {
                DecodeDate | DecodeTime => {
                    let output = if func == DecodeDate { ymd } else { hms };
                    let targets: Vec<_> = (1..=3).map(|i| refs.get(i).and_then(Option::as_ref).context("date output must be a variable")).collect::<Result<_>>()?;
                    for (target, value) in targets.into_iter().zip(output) { env.write(target, Value::Int(value))?; }
                    Value::Int(0)
                }
                GetYear => Value::Int(ymd[0]),
                GetMonth => Value::Int(ymd[1]),
                GetDay => Value::Int(ymd[2]),
                GetHour => Value::Int(hms[0]),
                GetMin => Value::Int(hms[1]),
                GetSec => Value::Int(hms[2]),
                GetWeek => Value::Int(weekday as i32 + 1),
                GetWeekStr => Value::Str(["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"][weekday].into()),
                GetWeekJStr => Value::Str(["日", "月", "火", "水", "木", "金", "土"][weekday].into()),
                _ => unreachable!(),
            }
        }
        UniqueArray | SortStr => {
            let target = refs.first().and_then(Option::as_ref).context("array variable required")?;
            let mut values = arg(args, 0, func)?.as_array();
            if func == UniqueArray {
                let mut seen = Vec::new();
                values.retain(|v| {
                    if seen.contains(v) { return false; }
                    seen.push(v.clone());
                    true
                });
            } else {
                let numeric = args.get(2).is_some_and(Value::truthy);
                let reverse = args.get(1).is_some_and(Value::truthy);
                values.sort_by(|a, b| {
                    let ord = if numeric { a.as_float().total_cmp(&b.as_float()) } else { sjis(&a.as_str()).cmp(&sjis(&b.as_str())) };
                    if reverse { ord.reverse() } else { ord }
                });
            }
            let count = values.len();
            env.write(target, Value::Array(values))?;
            Value::Int(if func == UniqueArray { count as i32 } else { 0 })
        }
        IntToStr => {
            // IntToStr(v [, digits]): zero-padded to `digits` (chart use:
            // `IntToStr(1 + i, 2) ++ ". "` for slot numbers).
            let v = n(0)?;
            let width = args.get(1).map_or(0, Value::as_int).clamp(0, 32) as usize;
            Value::Str(if v < 0 { format!("-{:0width$}", -(v as i64), width = width.saturating_sub(1)) } else { format!("{v:0width$}") })
        }
        IntToHex => Value::Str(format!("{:0width$X}", n(0)?, width = args.get(1).map_or(0, Value::as_int).clamp(0, 16) as usize)),
        Length => Value::Int(sjis(&s(0)?).len() as i32),
        JLength => Value::Int(s(0)?.chars().count() as i32),
        Copy => Value::Str(from_sjis(&copy(&sjis(&s(0)?), n(1)?, n(2)?))),
        JCopy => Value::Str(copy(&chars(&s(0)?), n(1)?, n(2)?).into_iter().collect()),
        Delete => {
            let out = from_sjis(&delete(&sjis(&s(0)?), n(1)?, n(2)?));
            write_back(0, &out, env)?;
            Value::Str(out)
        }
        JDelete => {
            let out: String = delete(&chars(&s(0)?), n(1)?, n(2)?).into_iter().collect();
            write_back(0, &out, env)?;
            Value::Str(out)
        }
        Insert => {
            let out = from_sjis(&insert(&sjis(&s(1)?), &sjis(&s(0)?), n(2)?));
            write_back(1, &out, env)?;
            Value::Str(out)
        }
        JInsert => {
            let out: String = insert(&chars(&s(1)?), &chars(&s(0)?), n(2)?).into_iter().collect();
            write_back(1, &out, env)?;
            Value::Str(out)
        }
        CompareStr => Value::Int(ord_to_int(s(0)?.cmp(&s(1)?))),
        CompareText => Value::Int(ord_to_int(s(0)?.to_ascii_lowercase().cmp(&s(1)?.to_ascii_lowercase()))),
        Pos => Value::Int(pos(&sjis(&s(1)?), &sjis(&s(0)?))),
        JPos => Value::Int(pos(&chars(&s(1)?), &chars(&s(0)?))),
        HanToZen | ZenToHan => Value::Str(crate::width::convert(&s(0)?,func == HanToZen)),
        Trim => Value::Str(s(0)?.trim_matches(|c: char| c <= ' ').to_owned()),
        JTrim => Value::Str(s(0)?.trim_matches(|c: char| c <= ' ' || c == '\u{3000}').to_owned()),
        Not => match arg(args, 0, func)? {
            Value::Int(v) => Value::Int(!v),
            other => Value::Flag(!other.truthy()),
        },
        Random => {
            // Random(n) → 0..n-1 (Delphi `Random(Range)`); no argument → [0,1).
            let r = env.random();
            match args.first() {
                Some(v) => Value::Int((r * f64::from(v.as_int().max(0))) as i32),
                None => Value::Float(r),
            }
        }
        Int => Value::Int(f(0)?.trunc() as i32),
        Float => Value::Float(f(0)?),
        Sin => Value::Float(f(0)?.sin()),
        Cos => Value::Float(f(0)?.cos()),
        Tan => Value::Float(f(0)?.tan()),
        ArcSin => Value::Float(f(0)?.asin()),
        ArcCos => Value::Float(f(0)?.acos()),
        ArcTan => Value::Float(f(0)?.atan()),
        ArcTan2 => Value::Float(f(0)?.atan2(f(1)?)),
        Hypot => Value::Float(f(0)?.hypot(f(1)?)),
        Abs => Value::Int(n(0)?.wrapping_abs()),
        Fabs => Value::Float(f(0)?.abs()),
        LowerCase => Value::Str(s(0)?.to_ascii_lowercase()),
        UpperCase => Value::Str(s(0)?.to_ascii_uppercase()),
        ExtractFilePath => {
            let t = s(0)?;
            Value::Str(t.rfind(['\\', '/', ':']).map_or(String::new(), |i| t[..=i].to_owned()))
        }
        ExtractFileName => {
            let t = s(0)?;
            Value::Str(t.rfind(['\\', '/', ':']).map_or(t.clone(), |i| t[i + 1..].to_owned()))
        }
        ExtractFileExt => {
            let t = s(0)?;
            let name_start = t.rfind(['\\', '/', ':']).map_or(0, |i| i + 1);
            Value::Str(t[name_start..].rfind('.').map_or(String::new(), |i| t[name_start + i..].to_owned()))
        }
        IsPathDelimiter => {
            let b = sjis(&s(0)?);
            Value::Flag(usize::try_from(n(1)? - 1).ok().and_then(|i| b.get(i)) == Some(&b'\\'))
        }
        AddBackSlash => {
            let t = s(0)?;
            Value::Str(if t.is_empty() || t.ends_with('\\') { t } else { format!("{t}\\") })
        }
        // AddDelimiter(delimiter, text): text plus the delimiter when text is
        // non-empty (chart use: `AddDelimiter("\r\n", ids) ++ n` builds a
        // line list).
        AddDelimiter => {
            let (d, t) = (s(0)?, s(1)?);
            Value::Str(if t.is_empty() || t.ends_with(d.as_str()) { t } else { format!("{t}{d}") })
        }
        ChangeFileExt => {
            let t = s(0)?;
            let name_start = t.rfind(['\\', '/', ':']).map_or(0, |i| i + 1);
            let stem = t[name_start..].rfind('.').map_or(t.as_str(), |i| &t[..name_start + i]);
            Value::Str(format!("{stem}{}", s(1)?))
        }
        IsDelimiter => {
            // IsDelimiter(delims, s, index): CP932 byte at 1-based index.
            let delims = sjis(&s(0)?);
            let b = sjis(&s(1)?);
            Value::Flag(usize::try_from(n(2)? - 1).ok().and_then(|i| b.get(i)).is_some_and(|c| delims.contains(c)))
        }
        StringOfChar => {
            let c = s(0)?.chars().next().unwrap_or(' ');
            Value::Str(std::iter::repeat_n(c, n(1)?.clamp(0, 1 << 20) as usize).collect())
        }
        StringReplace => {
            let (t, old, new) = (s(0)?, s(1)?, s(2)?);
            let all=args.get(3).is_some_and(Value::truthy);
            let insensitive=args.get(4).is_some_and(Value::truthy);
            Value::Str(replace_text(&t,&old,&new,all,insensitive))
        }
        Min => Value::Int(n(0)?.min(n(1)?)),
        Max => Value::Int(n(0)?.max(n(1)?)),
        Fmin => Value::Float(f(0)?.min(f(1)?)),
        Fmax => Value::Float(f(0)?.max(f(1)?)),
        StrToIntDef => Value::Int(crate::value::parse_int(&s(0)?).unwrap_or(n(1)?)),
        StrToFloatDef => Value::Float(s(0)?.trim().parse().unwrap_or(f(1)?)),
        Chr => Value::Str(match n(0)? {
            c @ 0..=0xFF => from_sjis(&[c as u8]),
            c => from_sjis(&(c as u16).to_be_bytes()),
        }),
        Ord => {
            let b = sjis(&s(0)?);
            Value::Int(match b.as_slice() {
                [] => 0,
                [a, b2, ..] if (0x81..=0x9F).contains(a) || (0xE0..=0xFC).contains(a) => i32::from(u16::from_be_bytes([*a, *b2])),
                [a, ..] => i32::from(*a),
            })
        }
        FixStr => {
            // Drop a trailing CP932 lead byte left by a byte-wise Copy.
            let mut b = sjis(&s(0)?);
            let mut i = 0;
            while i < b.len() {
                let lead = (0x81..=0x9F).contains(&b[i]) || (0xE0..=0xFC).contains(&b[i]);
                if lead && i + 1 >= b.len() {
                    b.truncate(i);
                    break;
                }
                i += if lead { 2 } else { 1 };
            }
            Value::Str(from_sjis(&b))
        }
        _ => match func.status() {
            FuncStatus::Vm => env.call(func, args, refs)?,
            _ => bail!("LiveMaker function {} is not implemented", func.name()),
        },
    })
}

/// `Calc(text)`: parse and evaluate one `name = expression` (or a bare
/// expression) written in the chart syntax. Used by LiveNovel's "?" value
/// indirection (`Calc("@Result = " ++ s)`).
pub fn calc_text(text: &str, env: &mut dyn Env) -> Result<Value> {
    let mut p = TextParser { s: text.chars().collect(), i: 0 };
    p.ws();
    let save = p.i;
    if let Some(name) = p.ident() {
        p.ws();
        let mut index = Vec::new();
        while p.eat('[') {
            index.push(p.expr(env)?.as_int());
            ensure!(p.eat(']'), "Calc: missing ]");
            p.ws();
        }
        if p.eat('=') && !p.eat('=') {
            let v = p.expr(env)?;
            env.write(&LValue { name, index }, v.clone())?;
            return Ok(v);
        }
    }
    p.i = save;
    p.expr(env)
}

struct TextParser {
    s: Vec<char>,
    i: usize,
}
impl TextParser {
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
            if c.is_alphanumeric() || c == '_' || c == '@' || (c as u32) > 0x7F && !c.is_whitespace() && !"＋－＊／（）".contains(c) {
                self.i += 1;
            } else {
                break;
            }
        }
        (self.i > start && !self.s[start].is_ascii_digit()).then(|| self.s[start..self.i].iter().collect())
    }
    fn expr(&mut self, env: &mut dyn Env) -> Result<Value> {
        self.binary(env, 0)
    }
    fn binary(&mut self, env: &mut dyn Env, level: usize) -> Result<Value> {
        const LEVELS: &[&[(&str, Op)]] = &[
            &[("|", Op::Or)],
            &[("&", Op::And)],
            &[("==", Op::Equal), ("!=", Op::NEqual), (">=", Op::EBig), ("<=", Op::ESmall), (">", Op::Big), ("<", Op::Small)],
            &[("++", Op::ComboStr), ("+", Op::Plus), ("-", Op::Minus)],
            &[("*", Op::Mul), ("/", Op::Div), ("%", Op::Mod)],
        ];
        if level == LEVELS.len() {
            return self.unary(env);
        }
        let mut left = self.binary(env, level + 1)?;
        'outer: loop {
            self.ws();
            for (tok, op) in LEVELS[level] {
                let t: Vec<char> = tok.chars().collect();
                if self.s.get(self.i..self.i + t.len()) == Some(&t[..]) {
                    self.i += t.len();
                    let right = self.binary(env, level + 1)?;
                    left = binary(*op, &[left, right])?;
                    continue 'outer;
                }
            }
            return Ok(left);
        }
    }
    fn unary(&mut self, env: &mut dyn Env) -> Result<Value> {
        self.ws();
        if self.eat('-') {
            let v = self.unary(env)?;
            return binary(Op::Minus, &[Value::Int(0), v]);
        }
        if self.eat('(') {
            let v = self.expr(env)?;
            ensure!(self.eat(')'), "Calc: missing )");
            return Ok(v);
        }
        if self.eat('"') {
            let mut out = String::new();
            while let Some(&c) = self.s.get(self.i) {
                self.i += 1;
                if c == '"' {
                    return Ok(Value::Str(out));
                }
                out.push(c);
            }
            bail!("Calc: unterminated string");
        }
        let start = self.i;
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_digit() || *c == '.') {
            self.i += 1;
        }
        if self.i > start {
            let t: String = self.s[start..self.i].iter().collect();
            return Ok(if t.contains('.') { Value::Float(t.parse()?) } else { Value::Int(t.parse::<i64>()? as i32) });
        }
        let name = self.ident().context("Calc: expected a value")?;
        // Function calls take value arguments; variable arguments of
        // by-reference functions are passed as their names (refs).
        if let Some(func) = FUNCS.iter().copied().find(|f| f.name().eq_ignore_ascii_case(&name)) {
            self.ws();
            let mut args = Vec::new();
            let mut refs = Vec::new();
            if self.eat('(') {
                if !self.eat(')') {
                    loop {
                        let save = self.i;
                        let lvalue = self.ident().filter(|_| {
                            self.ws();
                            matches!(self.s.get(self.i), Some(',') | Some(')'))
                        });
                        self.i = save;
                        refs.push(lvalue.map(|n| LValue { name: n, index: Vec::new() }));
                        args.push(self.expr(env)?);
                        if self.eat(')') {
                            break;
                        }
                        ensure!(self.eat(','), "Calc: expected , or ) in {}", func.name());
                    }
                }
            }
            return call(func, &args, &refs, env);
        }
        if name.eq_ignore_ascii_case("TRUE") {
            return Ok(Value::Flag(true));
        }
        if name.eq_ignore_ascii_case("FALSE") {
            return Ok(Value::Flag(false));
        }
        let mut v = env.read(&name)?;
        let mut index = Vec::new();
        while self.eat('[') {
            index.push(self.expr(env)?.as_int());
            ensure!(self.eat(']'), "Calc: missing ]");
        }
        if !index.is_empty() {
            v = crate::value::element(&v, &index);
        }
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lsb::{Expr, Op, OpeData, Param};
    #[derive(Default)]
    struct Vars(BTreeMap<String, Value>);
    impl Env for Vars {
        fn read(&mut self, name: &str) -> Result<Value> {
            self.0.get(name).cloned().with_context(|| format!("{name} undefined"))
        }
        fn write(&mut self, t: &LValue, value: Value) -> Result<()> {
            let slot = self.0.entry(t.name.clone()).or_insert(Value::Str(String::new()));
            crate::value::set_element(slot, &t.index, value, &Value::Str(String::new()))
        }
        fn call(&mut self, func: Func, _: &[Value], _: &[Option<LValue>]) -> Result<Value> {
            bail!("{}", func.name())
        }
        fn random(&mut self) -> f64 {
            0.5
        }
    }
    #[test]
    fn replace_uses_two_independent_flags_and_preserves_dbcs_boundaries()->Result<()>{
        let mut env=Vars::default();
        let mut args=vec![Value::Str("ABCabc".into()),Value::Str("A".into()),Value::Str("X".into())];
        assert_eq!(call(Func::StringReplace,&args,&[],&mut env)?, Value::Str("XBCabc".into()));
        args.extend([Value::Flag(true),Value::Flag(true)]);
        assert_eq!(call(Func::StringReplace,&args,&[],&mut env)?, Value::Str("XBCXbc".into()));
        assert_eq!(replace_text("星ＡＢＣ・ａｂｃ","ｂ","光",true,true),"星Ａ光Ｃ・ａ光ｃ");
        Ok(())
    }
    #[test]
    fn delphi_dates_and_array_results() -> Result<()> {
        let mut env = Vars::default();
        let date = call(Func::EncodeDate, &[Value::Int(2000), Value::Int(2), Value::Int(29)], &[], &mut env)?;
        assert_eq!(date, Value::Float(36585.));
        let time = call(Func::EncodeTime, &[Value::Int(23), Value::Int(58), Value::Int(17)], &[], &mut env)?;
        let dt = [Value::Float(date.as_float() + time.as_float())];
        assert_eq!(call(Func::GetWeekStr, &dt, &[], &mut env)?, Value::Str("Tuesday".into()));
        let refs = [None, Some(LValue::var("h")), Some(LValue::var("m")), Some(LValue::var("s"))];
        call(Func::DecodeTime, &dt, &refs, &mut env)?;
        assert_eq!([env.read("h")?,env.read("m")?,env.read("s")?], [Value::Int(23),Value::Int(58),Value::Int(17)]);
        assert!(call(Func::EncodeDate, &[Value::Int(1900),Value::Int(2),Value::Int(29)], &[], &mut env).is_err());
        let array = Value::Array([2,1,2,3].map(Value::Int).to_vec());
        assert_eq!(call(Func::UniqueArray, &[array], &[Some(LValue::var("a"))], &mut env)?, Value::Int(3));
        assert_eq!(env.read("a")?, Value::Array([2,1,3].map(Value::Int).to_vec()));
        Ok(())
    }

    fn e(op: Op, name: &str, ops: Vec<Param>) -> OpeData {
        OpeData { op, name: name.into(), func: None, operands: ops }
    }
    fn f(id: Func, name: &str, ops: Vec<Param>) -> OpeData {
        OpeData { op: Op::Func, name: name.into(), func: Some(id as u8), operands: ops }
    }
    #[test]
    fn temporaries_chain_into_assignment() {
        let expr = Expr {
            entries: vec![
                e(Op::Plus, "____1", vec![Param::Var("a".into()), Param::Int(2)]),
                e(Op::Mul, "____2", vec![Param::Var("____1".into()), Param::Int(3)]),
                e(Op::To, "x", vec![Param::Var("____2".into())]),
            ],
        };
        let mut v = Vars::default();
        v.0.insert("a".into(), Value::Int(4));
        assert_eq!(eval(&expr, &mut v).unwrap(), Value::Int(18));
        assert_eq!(v.0["x"], Value::Int(18));
    }
    #[test]
    fn dim_temporaries_write_through_to_the_element() {
        // s[i] = s[i] ++ "_2" exactly as the 102 Processing chart encodes it.
        let expr = Expr {
            entries: vec![
                e(Op::To, "____0", vec![Param::Str("_2".into())]),
                e(Op::DimTo, "____d_1", vec![Param::Var("s".into()), Param::Var("i".into())]),
                e(Op::DimTo, "____d_2", vec![Param::Var("s".into()), Param::Var("i".into())]),
                e(Op::ComboStr, "____3", vec![Param::Var("____d_1".into()), Param::Var("____0".into())]),
                e(Op::To, "____d_2", vec![Param::Var("____3".into())]),
            ],
        };
        let mut v = Vars::default();
        v.0.insert("s".into(), Value::Array(vec![Value::Str("a".into()), Value::Str("b".into())]));
        v.0.insert("i".into(), Value::Int(1));
        eval(&expr, &mut v).unwrap();
        assert_eq!(v.0["s"], Value::Array(vec![Value::Str("a".into()), Value::Str("b_2".into())]));
    }
    #[test]
    fn delete_modifies_its_variable() {
        let expr = Expr { entries: vec![f(Func::Delete, "____0", vec![Param::Var("s".into()), Param::Int(1), Param::Int(1)])] };
        let mut v = Vars::default();
        v.0.insert("s".into(), Value::Str("?name".into()));
        eval(&expr, &mut v).unwrap();
        assert_eq!(v.0["s"], Value::Str("name".into()));
    }
    #[test]
    fn calc_text_calls_functions() -> Result<()> {
        let mut env = Vars::default();
        assert_eq!(calc_text("Length(\"abc\") + 1", &mut env)?, Value::Int(4));
        let r = calc_text("Random(10)", &mut env)?.as_int();
        assert!((0..10).contains(&r));
        Ok(())
    }

    #[test]
    fn calc_text_assigns() {
        let mut v = Vars::default();
        v.0.insert("vol".into(), Value::Int(0));
        v.0.insert("x".into(), Value::Int(7));
        calc_text("vol = (x + 3) * 2", &mut v).unwrap();
        assert_eq!(v.0["vol"], Value::Int(20));
        calc_text("@Result = \"ab\" ++ \"c\"", &mut v).unwrap();
        assert_eq!(v.0["@Result"], Value::Str("abc".into()));
    }
    #[test]
    fn string_functions_follow_delphi_indices() {
        let mut v = Vars::default();
        let mut c = |func: Func, a: Vec<Value>| call(func, &a, &vec![None; a.len()], &mut v).unwrap();
        assert_eq!(c(Func::JCopy, vec![Value::Str("あいうえ".into()), Value::Int(2), Value::Int(2)]), Value::Str("いう".into()));
        assert_eq!(c(Func::Length, vec![Value::Str("あa".into())]), Value::Int(3));
        assert_eq!(c(Func::IntToStr, vec![Value::Int(3), Value::Int(2)]), Value::Str("03".into()));
        assert_eq!(c(Func::IsDelimiter, vec![Value::Str("?".into()), Value::Str("?x".into()), Value::Int(1)]), Value::Flag(true));
    }
}
