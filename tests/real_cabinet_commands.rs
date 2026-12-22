//! 语料中 SaveCabinet/LoadCabinet 的字段形状审计（长期保留）：
//! components[0] 必须是字面量存放柜名，Act 必须是字面量 0/1，并统计 Targets 个数。
use lm_wasm_probe::lsb::{CommandFieldValue, CommandType, LsbScript};
use lm_wasm_probe::vm_eval::{evaluate, EvalContext, EvalValue};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct M {
    extracted_filename: String,
}

#[test]
fn audit_cabinet_command_shapes() {
    let m: Vec<M> =
        serde_json::from_slice(&std::fs::read("testdata/lsb_manifest.json").unwrap()).unwrap();
    let mut names: BTreeMap<String, (usize, usize)> = BTreeMap::new(); // name -> (save, load)
    let mut acts: BTreeMap<(bool, i64), usize> = BTreeMap::new();
    let mut total = 0usize;
    for e in &m {
        let data = std::fs::read(format!("testdata/lsb/{}", e.extracted_filename)).unwrap();
        let cmds = LsbScript::parse(&data).unwrap().parse_commands().unwrap();
        for c in &cmds {
            let t = c.header.command_type;
            if t != CommandType::SaveCabinet && t != CommandType::LoadCabinet {
                continue;
            }
            total += 1;
            let save = t == CommandType::SaveCabinet;
            let comps = c
                .fields
                .iter()
                .find_map(|f| match (&f.name[..], &f.value) {
                    ("components", CommandFieldValue::LiveParserArray(v)) => Some(v),
                    _ => None,
                })
                .expect("components");
            let mut ctx = EvalContext::new();
            let EvalValue::String(n) = evaluate(&comps[0], &mut ctx).expect("name literal") else {
                panic!("cabinet name not a string in {}", e.extracted_filename)
            };
            let (dec, _, _) = encoding_rs::SHIFT_JIS.decode(&n);
            let slot = names.entry(dec.to_string()).or_default();
            if save {
                slot.0 += 1
            } else {
                slot.1 += 1
            }
            let act = c
                .fields
                .iter()
                .find_map(|f| match (&f.name[..], &f.value) {
                    ("Act", CommandFieldValue::LiveParser(p)) => Some(p),
                    _ => None,
                })
                .expect("Act");
            let v = match evaluate(act, &mut ctx).expect("Act literal") {
                EvalValue::Int(i) => i,
                EvalValue::Bool(b) => b as i64,
                o => panic!("Act not Int/Bool: {o:?}"),
            };
            *acts.entry((save, v)).or_default() += 1;
        }
    }
    println!("cabinet commands: {total}");
    for (n, (s, l)) in &names {
        println!("  {n}: save={s} load={l}");
    }
    println!("  (save?, act) -> count: {acts:?}");
    assert_eq!(total, 28);
}
