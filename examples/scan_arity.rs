use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use lm_wasm_probe::lsb::{CommandFieldValue, LiveParser, LsbScript};

fn sig(p: &lm_wasm_probe::lsb::Param) -> char {
    match p.type_id { 0 => 'v', 1 => 'i', 2 => 'f', 3 => 'b', 4 => 's', _ => '?' }
}
fn scan(p: &LiveParser, m: &mut BTreeMap<u8, BTreeMap<String, usize>>) {
    for e in &p.entries {
        if e.type_id != 11 { continue; }
        let Some(f) = e.func else { continue };
        let s: String = e.operands.iter().map(sig).collect();
        *m.entry(f).or_default().entry(s).or_insert(0) += 1;
    }
}
fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/lsb");
    let mut files: Vec<_> = fs::read_dir(&root).unwrap().filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().map_or(false, |x| x == "lsb")).collect();
    files.sort();
    let mut m = BTreeMap::new();
    for p in &files {
        let data = fs::read(p).unwrap();
        let script = LsbScript::parse(&data).unwrap();
        for c in script.parse_commands().unwrap() {
            for f in &c.fields {
                match &f.value {
                    CommandFieldValue::LiveParser(x) => scan(x, &mut m),
                    CommandFieldValue::LiveParserArray(xs) => for x in xs { scan(x, &mut m) },
                    _ => {}
                }
            }
        }
    }
    for (f, sigs) in &m {
        let total: usize = sigs.values().sum();
        let s: Vec<String> = sigs.iter().map(|(k, v)| format!("{}x{}", if k.is_empty() { "()" } else { k }, v)).collect();
        println!("0x{f:02X} total={total} sigs={}", s.join(" "));
    }
}
