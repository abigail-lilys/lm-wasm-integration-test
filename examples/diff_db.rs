use lm_wasm_probe::lsb::{LiveParser, OpeData, Param, ParamValue};
use lm_wasm_probe::vm_eval::{EvalContext, EvalValue, LiveEvaluator};
use serde_json::{json, Value as J};
use std::io::Read;
fn enc(s: &str) -> Vec<u8> { encoding_rs::SHIFT_JIS.encode(s).0.into_owned() }
fn dec(b: &[u8]) -> String { encoding_rs::SHIFT_JIS.decode_without_bom_handling(b).0.into_owned() }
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
    let seqs: Vec<J> = serde_json::from_str(&inp).unwrap();
    let mut all = Vec::new();
    for sq in seqs {
        lm_wasm_probe::memory_db::reset_tables();
        let mut ctx = EvalContext::new();
        let mut res = Vec::new();
        for (si, st) in sq["steps"].as_array().unwrap().iter().enumerate() {
            if let Some(t) = st["tsv"].as_str() { lm_wasm_probe::memory_db::add_file(b"x.tsv", &enc(t)); }
            let mut ops = Vec::new();
            for (ai, a) in st["args"].as_array().unwrap().iter().enumerate() {
                let t = a["t"].as_str().unwrap();
                if t == "a" {
                    let name = format!("arg_{si}_{ai}");
                    ctx.set(name.as_bytes().to_vec(), tv(a));
                    ops.push(Param { type_id: 0, value: ParamValue::StringBytes(name.into_bytes()) });
                } else {
                    ops.push(match t {
                        "i" => Param { type_id: 1, value: ParamValue::Int(a["v"].as_i64().unwrap() as i32) },
                        "b" => Param { type_id: 3, value: ParamValue::Flag(a["v"].as_bool().unwrap() as u8) },
                        "s" => Param { type_id: 4, value: ParamValue::StringBytes(enc(a["v"].as_str().unwrap())) },
                        "f" => { // via variable to avoid float80 encoding
                            let name = format!("arg_{si}_{ai}");
                            ctx.set(name.as_bytes().to_vec(), EvalValue::Float(a["v"].as_f64().unwrap()));
                            Param { type_id: 0, value: ParamValue::StringBytes(name.into_bytes()) }
                        }
                        _ => panic!(),
                    });
                }
            }
            let parser = LiveParser { entries: vec![OpeData { type_id: 11, name: b"____r".to_vec(), func: Some(st["func"].as_u64().unwrap() as u8), operands: ops }] };
            let r = LiveEvaluator::new(&mut ctx).evaluate(&parser);
            res.push(json!({"r": match r { Ok(v) => vt(&v), Err(e) => json!({"t":"err","v":format!("{e:?}")}) }}));
        }
        all.push(json!({"id": sq["id"], "res": res}));
    }
    println!("{}", serde_json::to_string(&all).unwrap());
}
