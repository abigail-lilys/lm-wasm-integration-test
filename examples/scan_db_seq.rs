use std::fs;
use std::path::PathBuf;
use lm_wasm_probe::lsb::{CommandFieldValue, LiveParser, LsbScript};
fn names(p:&LiveParser,out:&mut Vec<String>){
    for e in &p.entries { if e.type_id==11 { if let Some(f)=e.func { if (0x57..=0x7C).contains(&f)||f==0x9F||f==0xA0 { let a:Vec<String>=e.operands.iter().map(|o| match &o.value { lm_wasm_probe::lsb::ParamValue::StringBytes(b)=>format!("{}{:?}", if o.type_id==0 {"$"} else {"'"}, String::from_utf8_lossy(b)), lm_wasm_probe::lsb::ParamValue::Int(i)=>i.to_string(), lm_wasm_probe::lsb::ParamValue::Flag(b)=>format!("{}",b), _=>"f".into()}).collect(); out.push(format!("0x{f:02X}({})",a.join(","))); } } } }
}
fn main(){
    let root=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/lsb");
    let mut files:Vec<_>=fs::read_dir(&root).unwrap().filter_map(|e|e.ok().map(|e|e.path())).filter(|p|p.extension().map_or(false,|x|x=="lsb")).collect(); files.sort();
    for p in &files { let data=fs::read(p).unwrap(); let s=LsbScript::parse(&data).unwrap();
        let cmds=s.parse_commands().unwrap(); let mut lines=Vec::new();
        for (pc,c) in cmds.iter().enumerate(){ let mut o=Vec::new(); for f in &c.fields { match &f.value { CommandFieldValue::LiveParser(x)=>names(x,&mut o), CommandFieldValue::LiveParserArray(xs)=>for x in xs { names(x,&mut o) }, _=>{} } } if !o.is_empty(){ lines.push(format!("  pc{pc}: {}",o.join(" "))); } }
        if !lines.is_empty(){ println!("{}",p.file_name().unwrap().to_string_lossy()); for l in lines { println!("{l}"); } } }
}
