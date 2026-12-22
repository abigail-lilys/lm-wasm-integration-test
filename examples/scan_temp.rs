use std::fs; use std::path::PathBuf;
use lm_wasm_probe::lsb::{CommandFieldValue, LiveParser, LsbScript, ParamValue};
fn dump(p:&LiveParser)->String{ p.entries.iter().map(|e| format!("[t{} {} f{:?} {}]",e.type_id,String::from_utf8_lossy(&e.name),e.func,e.operands.iter().map(|o| match &o.value {ParamValue::StringBytes(b)=>format!("{}{}",if o.type_id==0{"$"}else{"'"},String::from_utf8_lossy(b)),ParamValue::Int(i)=>i.to_string(),_=>"?".into()}).collect::<Vec<_>>().join(","))).collect::<Vec<_>>().join(" ") }
fn main(){
 let root=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/lsb");
 let mut files:Vec<_>=fs::read_dir(&root).unwrap().filter_map(|e|e.ok().map(|e|e.path())).collect(); files.sort();
 for p in &files { let Ok(data)=fs::read(p) else{continue}; let Ok(s)=LsbScript::parse(&data) else{continue}; let Ok(cmds)=s.parse_commands() else{continue};
  for (pc,c) in cmds.iter().enumerate(){ for f in &c.fields { let ps:Vec<&LiveParser>=match &f.value { CommandFieldValue::LiveParser(x)=>vec![x], CommandFieldValue::LiveParserArray(xs)=>xs.iter().collect(), _=>vec![] };
    for x in ps { let d=dump(x); if d.contains("__ss") { println!("{} pc{}: {}",p.file_name().unwrap().to_string_lossy(),pc,d); } } } } }
}
