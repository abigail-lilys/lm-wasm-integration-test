//! 语料调用点回放（长期保留）：
//! 把语料里每个函数调用所在的整条 LiveParser 取出来，用“按需合成”的变量/对象/属性去求值，
//! 不靠走剧情就拿到每个函数的运行证据。
//!
//! 合成规则（尽量笨、尽量透明）：
//!   - 遇到未知变量 => 先定义为 Int(1)；之后如果出现别的错误，就把“最近定义的那个变量”依次换成
//!     String("1") / 8 元素的 Array["1".."8"] / Array[Int 1..8] 再试；
//!   - 遇到未知对象 => 注册该对象；遇到未知对象属性 => 设为 Int(1)。
//! 结果只能说明“在这套合成输入下函数是否能跑完”，不是语义正确性证明：
//!   Ok    = 整条表达式求值成功；
//!   Err   = 报错（常见原因：合成输入类型不对、数据库/文件等状态没有、或真的有 bug），按错误文本聚合；
//!   Panic = 一定是 bug，测试直接失败。
//!
//! 环境变量：
//!   LM_ROUTE_COUNTS_DIR  设置且非空时，只回放“路线没走到”的函数；否则回放全部用到的函数。
//!   LM_REPLAY_ALL=1      无论如何回放全部用到的函数。
//!   LM_REPLAY_OUT=文件   写出 TSV（id、名字、站点数、Ok、Err、Panic、首要错误）。
use lm_wasm_probe::func_table::FUNC_NAMES;
use lm_wasm_probe::lsb::{CommandFieldValue, LiveParser, LsbScript, OpeDataType, ParamValue};
use lm_wasm_probe::vm_eval::{evaluate, set_host_stub, EvalContext, EvalError, EvalValue};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
struct M {
    extracted_filename: String,
}

/// 每个变量最多 4 种候选：Int(1)、String("1")、8 元素字符串数组、8 元素整数数组。
/// 被当作 `名字[下标]` 基底的变量先试数组，其余先试标量；其余候选按顺序补在后面。
fn candidate(is_array_base: bool, rank: usize) -> EvalValue {
    const SCALAR_FIRST: [usize; 4] = [0, 1, 2, 3];
    const ARRAY_FIRST: [usize; 4] = [2, 3, 0, 1];
    let k = if is_array_base {
        ARRAY_FIRST[rank]
    } else {
        SCALAR_FIRST[rank]
    };
    match k {
        0 => EvalValue::Int(1),
        1 => EvalValue::String(b"1".to_vec()),
        2 => EvalValue::Array(
            (1..=8)
                .map(|n| EvalValue::String(n.to_string().into_bytes()))
                .collect(),
        ),
        _ => EvalValue::Array((1..=8).map(EvalValue::Int).collect()),
    }
}

#[derive(Debug)]
enum Outcome {
    Ok,
    Err(String),
    Panic,
}

fn short_err(e: &EvalError) -> String {
    let s = format!("{e:?}");
    // 去掉变量名/对象名等具体字节，按错误种类聚合
    let kind: String = s.chars().take_while(|c| c.is_alphanumeric()).collect();
    match e {
        EvalError::InvalidFunctionArguments {
            function, expected, ..
        } => {
            format!("InvalidFunctionArguments(0x{function:02X}: {expected})")
        }
        EvalError::HostFunctionRequired(f) => format!("HostFunctionRequired(0x{f:02X})"),
        EvalError::TypeMismatch { expected, .. } => format!("TypeMismatch(expected {expected})"),
        _ => kind,
    }
}

/// 被当作数组基底（`名字[下标]`，运算符 10 的第一个操作数）的变量名。
fn array_bases(parser: &LiveParser) -> BTreeSet<Vec<u8>> {
    let mut set = BTreeSet::new();
    for e in &parser.entries {
        if e.type_id == 10 {
            if let Some(op) = e.operands.first() {
                if let ParamValue::StringBytes(n) = &op.value {
                    set.insert(n.clone());
                }
            }
        }
    }
    set
}

struct Synth {
    vars: Vec<(Vec<u8>, bool, usize)>, // (名字, 是否数组基底, 候选下标)
    objects: Vec<Vec<u8>>,
    props: Vec<(Vec<u8>, u8)>,
}

fn run_once(parser: &LiveParser, s: &Synth) -> Result<Result<EvalValue, EvalError>, ()> {
    std::panic::catch_unwind(|| {
        let mut ctx = EvalContext::new();
        for (n, is_arr, ci) in &s.vars {
            ctx.set(n.clone(), candidate(*is_arr, *ci));
        }
        for o in &s.objects {
            ctx.register_object(o.clone());
        }
        for (o, p) in &s.props {
            ctx.set_object_property(o, *p, EvalValue::Int(1));
        }
        evaluate(parser, &mut ctx)
    })
    .map_err(|_| ())
}

fn replay(parser: &LiveParser) -> Outcome {
    let bases = array_bases(parser);
    let mut s = Synth {
        vars: Vec::new(),
        objects: Vec::new(),
        props: Vec::new(),
    };
    // 阶段 1：按需补齐未知变量/对象/属性（各取第一个候选）。
    let mut last_err: Option<EvalError> = None;
    for _ in 0..120 {
        match run_once(parser, &s) {
            Err(()) => return Outcome::Panic,
            Ok(Ok(_)) => return Outcome::Ok,
            Ok(Err(EvalError::UnknownVariable(n))) => {
                if s.vars.iter().any(|(x, _, _)| *x == n) {
                    return Outcome::Err("UnknownVariable(unresolvable)".into());
                }
                let is_arr = bases.contains(&n);
                s.vars.push((n, is_arr, 0));
            }
            Ok(Err(EvalError::UnknownObject(o))) => {
                if s.objects.contains(&o) {
                    return Outcome::Err("UnknownObject(unresolvable)".into());
                }
                s.objects.push(o);
            }
            Ok(Err(EvalError::UnknownObjectProperty { object, property })) => {
                if s.props.contains(&(object.clone(), property)) {
                    return Outcome::Err("UnknownObjectProperty(unresolvable)".into());
                }
                if !s.objects.contains(&object) {
                    s.objects.push(object.clone());
                }
                s.props.push((object, property));
            }
            Ok(Err(e)) => {
                last_err = Some(e);
                break;
            }
        }
    }
    let Some(first) = last_err else {
        return Outcome::Err("synthesis-budget-exhausted".into());
    };
    let first_msg = short_err(&first);
    // 阶段 2：每个变量有 4 个候选，按里程表顺序枚举组合，任一组合求值成功即算 Ok。
    // 只动“最后定义的” 6 个变量（最多 4^6=4096 次）：报错的变量几乎总是离函数调用最近、最晚被发现的那几个。
    // 换了候选之后求值可能走到更后面、出现新的未知变量/对象/属性：补上后整轮重来（最多 40 轮）。
    'restart: for _ in 0..40 {
        let k = s.vars.len().min(6);
        let start = s.vars.len() - k;
        let total: u32 = 4u32.pow(k as u32);
        for combo in 0..total {
            let mut c = combo;
            for v in s.vars.iter_mut().skip(start) {
                v.2 = (c % 4) as usize;
                c /= 4;
            }
            match run_once(parser, &s) {
                Err(()) => return Outcome::Panic,
                Ok(Ok(_)) => return Outcome::Ok,
                Ok(Err(EvalError::UnknownVariable(n))) => {
                    if !s.vars.iter().any(|(x, _, _)| *x == n) {
                        let is_arr = bases.contains(&n);
                        s.vars.push((n, is_arr, 0));
                        continue 'restart;
                    }
                }
                Ok(Err(EvalError::UnknownObject(o))) => {
                    if !s.objects.contains(&o) {
                        s.objects.push(o);
                        continue 'restart;
                    }
                }
                Ok(Err(EvalError::UnknownObjectProperty { object, property })) => {
                    if !s.props.contains(&(object.clone(), property)) {
                        if !s.objects.contains(&object) {
                            s.objects.push(object.clone());
                        }
                        s.props.push((object, property));
                        continue 'restart;
                    }
                }
                Ok(Err(_)) => {}
            }
        }
        break;
    }
    Outcome::Err(first_msg)
}

fn route_hit_ids() -> Option<BTreeSet<u8>> {
    let dir = std::env::var("LM_ROUTE_COUNTS_DIR").ok()?;
    let mut hit = BTreeSet::new();
    let mut files = 0;
    for e in fs::read_dir(Path::new(&dir)).ok()?.flatten() {
        if e.path().extension().and_then(|x| x.to_str()) != Some("tsv") {
            continue;
        }
        files += 1;
        for line in fs::read_to_string(e.path()).ok()?.lines() {
            let mut it = line.split('\t');
            let (Some(id), Some(n)) = (it.next(), it.next()) else {
                continue;
            };
            let Ok(id) = u8::from_str_radix(id.trim_start_matches("0x"), 16) else {
                continue;
            };
            if n.parse::<u64>().unwrap_or(0) > 0 {
                hit.insert(id);
            }
        }
    }
    if files == 0 {
        None
    } else {
        Some(hit)
    }
}

fn parsers_of(value: &CommandFieldValue, out: &mut Vec<LiveParser>) {
    match value {
        CommandFieldValue::LiveParser(p) => out.push(p.clone()),
        CommandFieldValue::LiveParserArray(a) => out.extend(a.iter().cloned()),
        _ => {}
    }
}

#[test]
fn replay_corpus_call_sites() {
    set_host_stub(false);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest: Vec<M> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    let replay_all = std::env::var("LM_REPLAY_ALL").ok().as_deref() == Some("1");
    let skip: BTreeSet<u8> = if replay_all {
        BTreeSet::new()
    } else {
        route_hit_ids().unwrap_or_default()
    };

    #[derive(Default)]
    struct Row {
        sites: usize,
        ok: usize,
        err: usize,
        panic: usize,
        errs: BTreeMap<String, usize>,
        panic_pages: Vec<String>,
    }
    let mut rows: BTreeMap<u8, Row> = BTreeMap::new();

    for e in &manifest {
        let data = fs::read(root.join("testdata/lsb").join(&e.extracted_filename)).unwrap();
        let cmds = LsbScript::parse(&data).unwrap().parse_commands().unwrap();
        for (pc, c) in cmds.iter().enumerate() {
            let mut parsers = Vec::new();
            for f in &c.fields {
                parsers_of(&f.value, &mut parsers);
            }
            for p in &parsers {
                let ids: BTreeSet<u8> = p
                    .entries
                    .iter()
                    .filter(|x| OpeDataType::from_byte(x.type_id) == Some(OpeDataType::Func))
                    .filter_map(|x| x.func)
                    .filter(|id| !skip.contains(id))
                    .collect();
                if ids.is_empty() {
                    continue;
                }
                let outcome = replay(p);
                for id in ids {
                    let row = rows.entry(id).or_default();
                    row.sites += 1;
                    match &outcome {
                        Outcome::Ok => row.ok += 1,
                        Outcome::Err(s) => {
                            row.err += 1;
                            *row.errs.entry(s.clone()).or_insert(0) += 1;
                        }
                        Outcome::Panic => {
                            row.panic += 1;
                            row.panic_pages
                                .push(format!("{}@{}", e.extracted_filename, pc));
                        }
                    }
                }
            }
        }
    }

    println!();
    println!(
        "========== CALL-SITE REPLAY ({}) ==========",
        if replay_all {
            "all used functions"
        } else {
            "functions without route evidence"
        }
    );
    let mut tsv = String::from("id\tname\tsites\tok\terr\tpanic\ttop_error\n");
    let mut total_panics = 0;
    for (id, r) in &rows {
        let name = FUNC_NAMES
            .iter()
            .find(|(i, _)| i == id)
            .map(|(_, n)| *n)
            .unwrap_or("?");
        let mut errs: Vec<_> = r.errs.iter().collect();
        errs.sort_by(|a, b| b.1.cmp(a.1));
        let top = errs
            .first()
            .map(|(k, v)| format!("{k} x{v}"))
            .unwrap_or_default();
        println!(
            "  0x{id:02X} {name:<16} sites={:<5} ok={:<5} err={:<5} panic={:<3} {top}",
            r.sites, r.ok, r.err, r.panic
        );
        tsv.push_str(&format!(
            "0x{id:02X}\t{name}\t{}\t{}\t{}\t{}\t{top}\n",
            r.sites, r.ok, r.err, r.panic
        ));
        total_panics += r.panic;
    }
    let never_ok: Vec<_> = rows
        .iter()
        .filter(|(_, r)| r.ok == 0)
        .map(|(id, _)| *id)
        .collect();
    println!(
        "functions replayed={} | never succeeded on synthesized input={} ({})",
        rows.len(),
        never_ok.len(),
        never_ok
            .iter()
            .map(|i| format!("0x{i:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    );
    if let Ok(out) = std::env::var("LM_REPLAY_OUT") {
        fs::write(&out, tsv).expect("write LM_REPLAY_OUT");
        println!("replay written to {out}");
    }
    for (id, r) in &rows {
        assert_eq!(
            r.panic, 0,
            "panic replaying 0x{id:02X}: {:?}",
            r.panic_pages
        );
    }
    assert_eq!(total_panics, 0);
}
