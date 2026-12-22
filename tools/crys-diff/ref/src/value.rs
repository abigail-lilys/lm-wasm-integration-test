// SPDX-License-Identifier: MPL-2.0
//! Script values and variables.
//!
//! Variable storage follows `TComVarNew.Execute` (0x19BB80) and the resolver
//! 0x1905B4 of 102 Processing's runtime (live102, sha256 3c69c369…): one
//! table; scope 2 entries are private to the call level that created them,
//! every other entry is visible everywhere; the resolver prefers a private
//! entry of the current level, otherwise the most recent visible one. Scope 1
//! and 2 entries belong to their level; scope 3 entries keep their value
//! when declared again.
use anyhow::{Result, bail};

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Value {
    Int(i32),
    Float(f64),
    Flag(bool),
    Str(String),
    /// Array variable contents, 0-based.
    Array(Vec<Value>),
}

/// `ParamType` of a declared variable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum VarType {
    Int,
    Float,
    Flag,
    Str,
}
impl VarType {
    pub fn from_param(ty: u8) -> Result<Self> {
        Ok(match ty {
            1 => Self::Int,
            2 => Self::Float,
            3 => Self::Flag,
            4 => Self::Str,
            other => bail!("LiveMaker variable type {other}"),
        })
    }
    pub fn default_value(self) -> Value {
        match self {
            Self::Int => Value::Int(0),
            Self::Float => Value::Float(0.0),
            Self::Flag => Value::Flag(false),
            Self::Str => Value::Str(String::new()),
        }
    }
    pub fn code(self) -> i32 {
        match self {
            Self::Int => 1,
            Self::Float => 2,
            Self::Flag => 3,
            Self::Str => 4,
        }
    }
}

pub fn parse_int(s: &str) -> Option<i32> {
    let t = s.trim();
    if let Some(hex) = t.strip_prefix('$') {
        return i64::from_str_radix(hex, 16).ok().map(|v| v as i32);
    }
    t.parse::<i64>().ok().map(|v| v as i32).or_else(|| t.parse::<f64>().ok().map(|f| f.trunc() as i32))
}

fn format_float(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 { format!("{}", v as i64) } else { format!("{v}") }
}

impl Value {
    pub fn truthy(&self) -> bool {
        match self {
            Value::Int(v) => *v != 0,
            Value::Float(v) => *v != 0.0,
            Value::Flag(v) => *v,
            Value::Str(s) => {
                let t = s.trim();
                !t.is_empty() && t != "0" && !t.eq_ignore_ascii_case("false")
            }
            Value::Array(a) => !a.is_empty(),
        }
    }
    pub fn as_int(&self) -> i32 {
        match self {
            Value::Int(v) => *v,
            Value::Float(v) => v.trunc() as i32,
            Value::Flag(v) => i32::from(*v),
            Value::Str(s) => {
                if s.trim().eq_ignore_ascii_case("true") {
                    1
                } else {
                    parse_int(s).unwrap_or(0)
                }
            }
            Value::Array(a) => a.first().map_or(0, Value::as_int),
        }
    }
    pub fn as_float(&self) -> f64 {
        match self {
            Value::Float(v) => *v,
            Value::Str(s) => s.trim().parse().unwrap_or_else(|_| f64::from(self.as_int())),
            other => f64::from(other.as_int()),
        }
    }
    pub fn as_str(&self) -> String {
        match self {
            Value::Int(v) => v.to_string(),
            Value::Float(v) => format_float(*v),
            Value::Flag(v) => if *v { "TRUE" } else { "FALSE" }.into(),
            Value::Str(s) => s.clone(),
            Value::Array(a) => a.iter().map(Value::as_str).collect::<Vec<_>>().join("\r\n"),
        }
    }
    pub fn as_array(&self) -> Vec<Value> {
        match self {
            Value::Array(a) => a.clone(),
            Value::Str(s) if s.is_empty() => Vec::new(),
            other => vec![other.clone()],
        }
    }
    /// Conversion into a variable of `ty` (arrays convert element-wise).
    pub fn coerce(self, ty: VarType) -> Value {
        match (ty, self) {
            (ty, Value::Array(a)) => Value::Array(a.into_iter().map(|v| v.coerce(ty)).collect()),
            (VarType::Int, v) => Value::Int(v.as_int()),
            (VarType::Float, v) => Value::Float(v.as_float()),
            (VarType::Flag, v) => Value::Flag(v.truthy()),
            (VarType::Str, v) => Value::Str(v.as_str()),
        }
    }
    pub fn is_numeric(&self) -> bool {
        matches!(self, Value::Int(_) | Value::Float(_) | Value::Flag(_))
    }
}

/// Assignable location: a variable and an element path into it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LValue {
    pub name: String,
    pub index: Vec<i32>,
}
impl LValue {
    pub fn var(name: &str) -> Self {
        Self { name: name.into(), index: Vec::new() }
    }
}

/// Read an element path; missing elements read as an empty value.
pub fn element(value: &Value, index: &[i32]) -> Value {
    let mut cur = value.clone();
    for &i in index {
        cur = match cur {
            Value::Array(a) => usize::try_from(i).ok().and_then(|i| a.get(i).cloned()).unwrap_or(Value::Str(String::new())),
            // A scalar indexed at 0 is itself (a one-element list).
            other if i == 0 => other,
            _ => Value::Str(String::new()),
        };
    }
    cur
}

/// Write an element path, growing arrays as needed (bounded).
pub fn set_element(target: &mut Value, index: &[i32], value: Value, fill: &Value) -> Result<()> {
    let Some((&first, rest)) = index.split_first() else {
        *target = value;
        return Ok(());
    };
    let i = usize::try_from(first).map_err(|_| anyhow::anyhow!("negative array index {first}"))?;
    anyhow::ensure!(i < 1 << 20, "array index {i} beyond limit");
    if !matches!(target, Value::Array(_)) {
        let old = std::mem::replace(target, Value::Array(Vec::new()));
        if let (Value::Array(a), false) = (&mut *target, matches!(&old, Value::Str(s) if s.is_empty())) {
            a.push(old);
        }
    }
    let Value::Array(a) = target else { unreachable!() };
    while a.len() <= i {
        a.push(fill.clone());
    }
    set_element(&mut a[i], rest, value, fill)
}

/// One declared variable.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Var {
    pub name: String,
    pub ty: VarType,
    pub value: Value,
    /// Scope 2: visible only to its own call level.
    pub private: bool,
    /// Owning call level for scopes 1 and 2 (`None` for global).
    pub level: Option<usize>,
    /// Scope 3: a repeated declaration keeps the value.
    pub keep: bool,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Vars {
    list: Vec<Var>,
}
impl Vars {
    pub fn iter(&self) -> impl Iterator<Item = &Var> {
        self.list.iter()
    }
    /// Resolver 0x1905B4.
    pub fn find(&self, name: &str, level: usize) -> Option<usize> {
        let mut visible = None;
        for (i, v) in self.list.iter().enumerate() {
            if !v.name.eq_ignore_ascii_case(name) {
                continue;
            }
            if v.private {
                if v.level == Some(level) {
                    return Some(i);
                }
            } else {
                visible = Some(i);
            }
        }
        visible
    }
    /// Lookup used by VarNew (0x1869F0): private entries of this level, or
    /// visible entries only.
    pub fn find_for_declare(&self, name: &str, private: bool, level: usize) -> Option<usize> {
        self.list.iter().rposition(|v| {
            v.name.eq_ignore_ascii_case(name) && if private { v.private && v.level == Some(level) } else { !v.private }
        })
    }
    pub fn get(&self, i: usize) -> &Var {
        &self.list[i]
    }
    pub fn get_mut(&mut self, i: usize) -> &mut Var {
        &mut self.list[i]
    }
    pub fn push(&mut self, var: Var) -> Result<()> {
        anyhow::ensure!(self.list.len() < 200_000, "LiveMaker variable limit");
        self.list.push(var);
        Ok(())
    }
    pub fn remove(&mut self, i: usize) {
        self.list.remove(i);
    }
    /// Level-owned variables go with their call level (inferred from the
    /// owner field written by VarNew; the release site is not traced).
    pub fn drop_level(&mut self, level: usize) {
        self.list.retain(|v| v.level != Some(level));
    }
    pub fn remove_level(&mut self, level: usize) {
        self.drop_level(level);
        for v in &mut self.list {
            if let Some(l) = &mut v.level && *l > level { *l -= 1; }
        }
    }
    pub fn clear_non_keep(&mut self) {
        self.list.retain(|v| v.keep);
    }
    pub fn clear(&mut self) {
        self.list.clear();
    }
}
