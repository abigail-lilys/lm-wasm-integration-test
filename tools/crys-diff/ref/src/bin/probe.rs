use crys_ref::expr::{self, Env, Func};
use crys_ref::lsb::{Expr, Op, OpeData, Param};
use crys_ref::value::{set_element, LValue, Value};
use serde_json::{json, Value as J};
use std::collections::BTreeMap;
use std::io::Read;

fn tv(j: &J) -> Value {
    match j["t"].as_str().unwrap() {
        "i" => Value::Int(j["v"].as_i64().unwrap() as i32),
        "f" => Value::Float(j["v"].as_f64().unwrap()),
        "b" => Value::Flag(j["v"].as_bool().unwrap()),
        "s" => Value::Str(j["v"].as_str().unwrap().to_owned()),
        "a" => Value::Array(j["v"].as_array().unwrap().iter().map(tv).collect()),
        t => panic!("bad type {t}"),
    }
}
fn vt(v: &Value) -> J {
    match v {
        Value::Int(x) => json!({"t":"i","v":x}),
        Value::Float(x) => json!({"t":"f","v":x}),
        Value::Flag(x) => json!({"t":"b","v":x}),
        Value::Str(x) => json!({"t":"s","v":x}),
        Value::Array(a) => json!({"t":"a","v":a.iter().map(vt).collect::<Vec<_>>()}),
    }
}

struct M { vars: BTreeMap<String, Value> }
impl M {
    fn write_var(&mut self, t: &LValue, v: Value) -> anyhow::Result<()> {
        let e = self.vars.entry(t.name.clone()).or_insert(Value::Str(String::new()));
        set_element(e, &t.index, v, &Value::Str(String::new()))
    }
}
impl Env for M {
    fn read(&mut self, name: &str) -> anyhow::Result<Value> {
        self.vars.get(name).cloned().ok_or_else(|| anyhow::anyhow!("unknown variable {name}"))
    }
    fn write(&mut self, t: &LValue, v: Value) -> anyhow::Result<()> { self.write_var(t, v) }
    fn random(&mut self) -> f64 { 0.5 }
    // Faithful copies of the data-only handlers of crysirror-livemaker vm.rs `call`.
    fn call(&mut self, func: Func, args: &[Value], refs: &[Option<LValue>]) -> anyhow::Result<Value> {
        use anyhow::Context;
        let s = |i: usize| args.get(i).map(Value::as_str).with_context(|| format!("{} argument {}", func.name(), i + 1));
        let n = |i: usize| args.get(i).map_or(0, Value::as_int);
        let out = |i: usize| refs.get(i).cloned().flatten().with_context(|| format!("{} argument {} must be a variable", func.name(), i + 1));
        Ok(match func {
            Func::Exists => Value::Flag(false),
            Func::VarExists => {
                let name = match refs.first().cloned().flatten() {
                    Some(r) if !matches!(args.first(), Some(Value::Str(s)) if !s.is_empty()) => r.name,
                    _ => s(0)?,
                };
                Value::Flag(self.vars.contains_key(&name))
            }
            Func::GetArraySize => Value::Int(match args.first() {
                Some(Value::Array(a)) => a.len() as i32,
                Some(Value::Str(s)) if s.is_empty() => 0,
                Some(_) => 1,
                None => 0,
            }),
            Func::ArrayToString => {
                let sep = args.get(1).map_or_else(|| "\r\n".to_owned(), Value::as_str);
                Value::Str(args.first().map(Value::as_array).unwrap_or_default().iter().map(Value::as_str).collect::<Vec<_>>().join(&sep))
            }
            Func::IndexOfStr => {
                let needle = s(1)?;
                Value::Int(args.first().map(Value::as_array).unwrap_or_default().iter().position(|v| v.as_str() == needle).map_or(-1, |i| i as i32))
            }
            Func::StringToArray => {
                let text = s(0)?;
                let sep = args.get(2).map(Value::as_str).filter(|s| !s.is_empty()).unwrap_or_else(|| "\r\n".into());
                let parts: Vec<Value> = if text.is_empty() { Vec::new() } else { text.split(sep.as_str()).map(|x| Value::Str(x.to_owned())).collect() };
                let count = parts.len() as i32;
                self.write_var(&out(1)?, Value::Array(parts))?;
                Value::Int(count)
            }
            Func::SetArray => {
                let size = usize::try_from(n(1)).unwrap_or(0).min(1 << 16);
                let target = out(0)?;
                let fill = Value::Str(String::new());
                self.write_var(&target, Value::Array(vec![fill; size]))?;
                Value::Int(size as i32)
            }
            Func::FillMem => {
                let target = out(0)?;
                let value = args.get(1).cloned().unwrap_or(Value::Int(0));
                let filled = match args.first() { Some(Value::Array(a)) if !a.is_empty() => Value::Array(vec![value; a.len()]), _ => value };
                self.write_var(&target, filled)?;
                Value::Flag(true)
            }
            Func::CopyMem | Func::CopyArray => {
                let value = args.get(1).cloned().unwrap_or(Value::Str(String::new()));
                self.write_var(&out(0)?, value)?;
                Value::Flag(true)
            }
            Func::AddArray => {
                let mut a = args.first().map(Value::as_array).unwrap_or_default();
                match args.get(1) { Some(Value::Array(more)) => a.extend(more.iter().cloned()), Some(v) => a.push(v.clone()), None => {} }
                let count = a.len() as i32;
                self.write_var(&out(0)?, Value::Array(a))?;
                Value::Int(count)
            }
            Func::InsertArray => {
                let mut a = args.first().map(Value::as_array).unwrap_or_default();
                let at = usize::try_from(n(1)).unwrap_or(0).min(a.len());
                a.insert(at, args.get(2).cloned().unwrap_or(Value::Str(String::new())));
                self.write_var(&out(0)?, Value::Array(a))?;
                Value::Flag(true)
            }
            Func::DeleteArray => {
                let mut a = args.first().map(Value::as_array).unwrap_or_default();
                let at = usize::try_from(n(1)).unwrap_or(0).min(a.len());
                let count = usize::try_from(args.get(2).map_or(1, Value::as_int)).unwrap_or(0).min(a.len() - at);
                a.drain(at..at + count);
                self.write_var(&out(0)?, Value::Array(a))?;
                Value::Flag(true)
            }
            Func::TrimArray => {
                let mut a = args.first().map(Value::as_array).unwrap_or_default();
                a.retain(|v| !v.as_str().is_empty());
                self.write_var(&out(0)?, Value::Array(a))?;
                Value::Flag(true)
            }
            Func::Calc => expr::calc_text(&s(0)?, self)?,
            other => anyhow::bail!("vm-only {}", other.name()),
        })
    }
}

fn main() {
    let mut inp = String::new();
    std::io::stdin().read_to_string(&mut inp).unwrap();
    let probes: Vec<J> = serde_json::from_str(&inp).unwrap();
    let mut outv = Vec::new();
    for p in probes {
        let mut m = M { vars: BTreeMap::new() };
        if let Some(o) = p["vars"].as_object() { for (k, v) in o { m.vars.insert(k.clone(), tv(v)); } }
        let mut ops = Vec::new();
        for a in p["args"].as_array().unwrap() {
            ops.push(match a["t"].as_str().unwrap() {
                "i" => Param::Int(a["v"].as_i64().unwrap() as i32),
                "f" => Param::Float(a["v"].as_f64().unwrap()),
                "b" => Param::Flag(a["v"].as_bool().unwrap() as u8),
                "s" => Param::Str(a["v"].as_str().unwrap().to_owned()),
                "v" => Param::Var(a["v"].as_str().unwrap().to_owned()),
                t => panic!("{t}"),
            });
        }
        let e = Expr { entries: vec![OpeData { op: Op::Func, name: "____r".into(), func: Some(p["func"].as_u64().unwrap() as u8), operands: ops }] };
        let res = expr::eval(&e, &mut m);
        let r = match res { Ok(v) => vt(&v), Err(e) => json!({"t":"err","v":format!("{e:#}")}) };
        let vars: BTreeMap<_, _> = m.vars.iter().map(|(k, v)| (k.clone(), vt(v))).collect();
        outv.push(json!({"id": p["id"], "result": r, "vars": vars}));
    }
    println!("{}", serde_json::to_string(&outv).unwrap());
}
