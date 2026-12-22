use lm_wasm_probe::lsb::{LiveParser, OpeData, Param, ParamValue};
use lm_wasm_probe::vm_eval::{EvalContext, EvalValue, LiveEvaluator};
use serde_json::{json, Value as J};
use std::collections::BTreeMap;
use std::io::Read;

fn enc(s: &str) -> Vec<u8> { encoding_rs::SHIFT_JIS.encode(s).0.into_owned() }
fn dec(b: &[u8]) -> String { encoding_rs::SHIFT_JIS.decode_without_bom_handling(b).0.into_owned() }

fn f80(x: f64) -> [u8; 10] {
    let mut out = [0u8; 10];
    if x == 0.0 { if x.is_sign_negative() { out[9] = 0x80; } return out; }
    let bits = x.to_bits();
    let sign = (bits >> 63) as u16;
    let exp = ((bits >> 52) & 0x7FF) as i32;
    let frac = bits & ((1u64 << 52) - 1);
    let (e80, mant) = if exp == 0 {
        let lz = frac.leading_zeros() as i32;
        ((16383 - 1022 - (lz - 11)) as u16, frac << lz)
    } else {
        ((exp - 1023 + 16383) as u16, (1u64 << 63) | (frac << 11))
    };
    out[..8].copy_from_slice(&mant.to_le_bytes());
    let se = (sign << 15) | e80;
    out[8..].copy_from_slice(&se.to_le_bytes());
    out
}

fn tv(j: &J) -> EvalValue {
    match j["t"].as_str().unwrap() {
        "i" => EvalValue::Int(j["v"].as_i64().unwrap()),
        "f" => EvalValue::Float(j["v"].as_f64().unwrap()),
        "b" => EvalValue::Bool(j["v"].as_bool().unwrap()),
        "s" => EvalValue::String(enc(j["v"].as_str().unwrap())),
        "a" => EvalValue::Array(j["v"].as_array().unwrap().iter().map(tv).collect()),
        t => panic!("{t}"),
    }
}
fn vt(v: &EvalValue) -> J {
    match v {
        EvalValue::Null => json!({"t":"null"}),
        EvalValue::Bool(x) => json!({"t":"b","v":x}),
        EvalValue::Int(x) => json!({"t":"i","v":x}),
        EvalValue::Float(x) => json!({"t":"f","v":x}),
        EvalValue::String(b) => json!({"t":"s","v":dec(b)}),
        EvalValue::Array(a) => json!({"t":"a","v":a.iter().map(vt).collect::<Vec<_>>()}),
        EvalValue::Float80(_) => json!({"t":"f80"}),
    }
}

fn main() {
    let mut inp = String::new();
    std::io::stdin().read_to_string(&mut inp).unwrap();
    let probes: Vec<J> = serde_json::from_str(&inp).unwrap();
    let mut outv = Vec::new();
    for p in probes {
        let mut ctx = EvalContext::new();
        if let Some(o) = p["vars"].as_object() { for (k, v) in o { ctx.set(k.as_bytes().to_vec(), tv(v)); } }
        let mut ops = Vec::new();
        for a in p["args"].as_array().unwrap() {
            ops.push(match a["t"].as_str().unwrap() {
                "i" => Param { type_id: 1, value: ParamValue::Int(a["v"].as_i64().unwrap() as i32) },
                "f" => Param { type_id: 2, value: ParamValue::Float80(f80(a["v"].as_f64().unwrap())) },
                "b" => Param { type_id: 3, value: ParamValue::Flag(a["v"].as_bool().unwrap() as u8) },
                "s" => Param { type_id: 4, value: ParamValue::StringBytes(enc(a["v"].as_str().unwrap())) },
                "v" => Param { type_id: 0, value: ParamValue::StringBytes(a["v"].as_str().unwrap().as_bytes().to_vec()) },
                t => panic!("{t}"),
            });
        }
        let parser = LiveParser { entries: vec![OpeData { type_id: 11, name: b"____r".to_vec(), func: Some(p["func"].as_u64().unwrap() as u8), operands: ops }] };
        let res = LiveEvaluator::new(&mut ctx).evaluate(&parser);
        let r = match res { Ok(v) => vt(&v), Err(e) => json!({"t":"err","v":format!("{e:?}")}) };
        let vars: BTreeMap<String, J> = ctx.variables().iter().map(|(k, v)| (String::from_utf8_lossy(k).into_owned(), vt(v))).collect();
        outv.push(json!({"id": p["id"], "result": r, "vars": vars}));
    }
    println!("{}", serde_json::to_string(&outv).unwrap());
}
