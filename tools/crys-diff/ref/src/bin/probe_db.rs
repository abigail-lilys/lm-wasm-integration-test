use crys_ref::db::Db;
use crys_ref::expr::Func;
use crys_ref::value::Value;
use serde_json::{json, Value as J};
use std::io::Read;

fn tv(j: &J) -> Value {
    match j["t"].as_str().unwrap() {
        "i" => Value::Int(j["v"].as_i64().unwrap() as i32),
        "f" => Value::Float(j["v"].as_f64().unwrap()),
        "b" => Value::Flag(j["v"].as_bool().unwrap()),
        "s" => Value::Str(j["v"].as_str().unwrap().to_owned()),
        "a" => Value::Array(j["v"].as_array().unwrap().iter().map(tv).collect()),
        t => panic!("{t}"),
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
fn main() {
    let mut inp = String::new();
    std::io::stdin().read_to_string(&mut inp).unwrap();
    let seqs: Vec<J> = serde_json::from_str(&inp).unwrap();
    let mut all = Vec::new();
    for sq in seqs {
        let mut db = Db::default();
        let mut res = Vec::new();
        for st in sq["steps"].as_array().unwrap() {
            let f = Func::from_u8(st["func"].as_u64().unwrap() as u8).unwrap();
            let args: Vec<Value> = st["args"].as_array().unwrap().iter().map(tv).collect();
            let tsv = st["tsv"].as_str().map(|s| s.to_owned());
            let r = db.call(f, &args, tsv);
            res.push(match r { Ok((v, outs)) => json!({"r": vt(&v), "outs": outs.iter().map(|(i,v)| json!([i, vt(v)])).collect::<Vec<_>>()}), Err(e) => json!({"r":{"t":"err","v":format!("{e:#}")}}) });
        }
        all.push(json!({"id": sq["id"], "res": res}));
    }
    println!("{}", serde_json::to_string(&all).unwrap());
}
