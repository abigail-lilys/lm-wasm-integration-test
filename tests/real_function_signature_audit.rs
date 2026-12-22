use encoding_rs::SHIFT_JIS;
use lm_wasm_probe::func_table::FUNC_NAMES;
use lm_wasm_probe::lsb::{
    CommandFieldValue, LiveParser, LsbScript, OpeDataType, Param, ParamValue,
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    extracted_filename: String,
    archive_path: String,
}

#[derive(Default)]
struct ArgPosition {
    types: BTreeMap<String, usize>,
    symbols: BTreeMap<String, usize>,
    values: BTreeMap<String, usize>,
}

#[derive(Default)]
struct Usage {
    calls: usize,
    pages: BTreeSet<String>,
    arg_counts: BTreeMap<usize, usize>,
    signatures: BTreeMap<String, usize>,
    commands: BTreeMap<String, usize>,
    fields: BTreeMap<String, usize>,
    positions: BTreeMap<usize, ArgPosition>,
}

fn function_name(id: u8) -> &'static str {
    FUNC_NAMES
        .iter()
        .find(|(func_id, _)| *func_id == id)
        .map(|(_, name)| *name)
        .unwrap_or("UNKNOWN")
}

fn type_name(id: u8) -> &'static str {
    match id {
        0 => "VAR",
        1 => "INT",
        2 => "FLOAT",
        3 => "FLAG",
        4 => "STR",
        _ => "UNKNOWN",
    }
}

fn cp932(bytes: &[u8]) -> String {
    let (s, _) = SHIFT_JIS.decode_without_bom_handling(bytes);
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut out, "{b:02X}");
    }
    out
}

fn tsv_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\r', "\\r")
        .replace('\n', "\\n")
}

fn md_escape(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ").replace('\r', " ")
}

fn format_param(param: &Param) -> String {
    let ty = type_name(param.type_id);

    match &param.value {
        ParamValue::StringBytes(bytes) => {
            format!("{ty}:{}[{}]", cp932(bytes), hex(bytes))
        }
        ParamValue::Int(value) => format!("{ty}:{value}"),
        ParamValue::Float80(bytes) => format!("{ty}:RAW({})", hex(bytes)),
        ParamValue::Flag(value) => format!("{ty}:{value}"),
    }
}

// 这里只表示目前已核对到的源码分发入口。
// candidate-gap 只是待确认的缺口，不等于已经证明整个 VM 没有实现。
fn dispatch_status(id: u8) -> &'static str {
    match id {
        // 已在 call_function 中确认
        0x00 | 0x02 | 0x03 | 0x04 | 0x05 | 0x06 | 0x07 | 0x08 | 0x0E | 0x0F | 0x10 | 0x11
        | 0x13 | 0x14 | 0x1A | 0x1C | 0x1E | 0x25 | 0x26 | 0x2F | 0x30 | 0x32 | 0x47 | 0x4A
        | 0x4C | 0x4D | 0x50 | 0x51 | 0x52 | 0x53 | 0x57 | 0x58 | 0x5A | 0x5D | 0x6B | 0x75
        | 0x7E | 0x7F | 0x83 | 0x84 | 0x85 | 0x8A | 0x8C | 0x8D | 0x8E | 0x8F | 0x90 | 0x91 | 0x93
        | 0x98 | 0x99 | 0x9B | 0x9C | 0x9F | 0xA1 | 0xA2 | 0xA3 | 0xA5 | 0xA6 | 0xA7 => "call_function",

        // 已在专用 evaluator 路径确认
        0x09 | 0x15 | 0x16 | 0x18 | 0x19 | 0x1D | 0x20 | 0x23 | 0x24 | 0x42 | 0x48 | 0x88
        | 0x21 | 0x22 | 0x82 | 0x86 | 0x89 | 0x92 | 0x94 | 0x95 | 0x96 | 0xA0 => "special_evaluator",

        // 由 EvalContext 排队、VmProjectRuntime 提交的运行时调用栈操作
        0x9D => "runtime_callback",

        _ => "source-audit-needed",
    }
}

fn count_string(map: &BTreeMap<String, usize>) -> String {
    map.iter()
        .map(|(k, v)| format!("{k}:{v}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn count_number(map: &BTreeMap<usize, usize>) -> String {
    map.iter()
        .map(|(k, v)| format!("{k}:{v}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn add_param_stats(item: &mut Usage, index: usize, param: &Param) {
    let position = item.positions.entry(index).or_default();
    let ty = type_name(param.type_id).to_owned();

    *position.types.entry(ty).or_insert(0) += 1;

    let value = format_param(param);
    *position.values.entry(value.clone()).or_insert(0) += 1;

    // 只有 LSB 参数类型为 VAR 时，才把字节解释为变量标识符。
    if param.type_id == 0 {
        if let ParamValue::StringBytes(bytes) = &param.value {
            let name = cp932(bytes);
            let symbol = format!("{name} [{}]", hex(bytes));
            *position.symbols.entry(symbol).or_insert(0) += 1;
        }
    }
}

fn collect_parser(
    parser: &LiveParser,
    page: &str,
    pc: usize,
    command_type: &str,
    command_offset: usize,
    field_name: &str,
    usage: &mut BTreeMap<u8, Usage>,
    sites: &mut Vec<String>,
) {
    for (expr_index, entry) in parser.entries.iter().enumerate() {
        if OpeDataType::from_byte(entry.type_id) != Some(OpeDataType::Func) {
            continue;
        }

        let Some(id) = entry.func else {
            continue;
        };

        let item = usage.entry(id).or_default();
        item.calls += 1;
        item.pages.insert(page.to_owned());

        *item.arg_counts.entry(entry.operands.len()).or_insert(0) += 1;

        let signature = entry
            .operands
            .iter()
            .map(|p| type_name(p.type_id))
            .collect::<Vec<_>>()
            .join("+");

        *item.signatures.entry(signature.clone()).or_insert(0) += 1;
        *item.commands.entry(command_type.to_owned()).or_insert(0) += 1;
        *item.fields.entry(field_name.to_owned()).or_insert(0) += 1;

        for (index, param) in entry.operands.iter().enumerate() {
            add_param_stats(item, index, param);
        }

        let args = entry
            .operands
            .iter()
            .map(format_param)
            .collect::<Vec<_>>()
            .join(" | ");

        let row = [
            format!("0x{id:02X}"),
            function_name(id).to_owned(),
            page.to_owned(),
            pc.to_string(),
            command_type.to_owned(),
            field_name.to_owned(),
            format!("0x{command_offset:X}"),
            expr_index.to_string(),
            cp932(&entry.name),
            entry.operands.len().to_string(),
            signature,
            args,
        ]
        .iter()
        .map(|s| tsv_escape(s))
        .collect::<Vec<_>>()
        .join("\t");

        sites.push(row);
    }
}

fn collect_field(
    value: &CommandFieldValue,
    page: &str,
    pc: usize,
    command_type: &str,
    command_offset: usize,
    field_name: &str,
    usage: &mut BTreeMap<u8, Usage>,
    sites: &mut Vec<String>,
) {
    match value {
        CommandFieldValue::LiveParser(parser) => {
            collect_parser(
                parser,
                page,
                pc,
                command_type,
                command_offset,
                field_name,
                usage,
                sites,
            );
        }
        CommandFieldValue::LiveParserArray(parsers) => {
            for (index, parser) in parsers.iter().enumerate() {
                let name = format!("{field_name}[{index}]");
                collect_parser(
                    parser,
                    page,
                    pc,
                    command_type,
                    command_offset,
                    &name,
                    usage,
                    sites,
                );
            }
        }
        CommandFieldValue::Bytes(_)
        | CommandFieldValue::U32(_)
        | CommandFieldValue::U8(_)
        | CommandFieldValue::TpWord(_) => {}
    }
}

fn top_values(map: &BTreeMap<String, usize>, limit: usize) -> String {
    let mut rows: Vec<_> = map.iter().map(|(k, v)| (k.clone(), *v)).collect();

    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    rows.truncate(limit);

    rows.iter()
        .map(|(k, v)| format!("{k} x{v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

#[test]
fn audit_real_game_function_signatures() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .expect("invalid LSB manifest");

    assert_eq!(manifest.len(), 118);

    let lsb_dir = root.join("testdata/lsb");
    let mut usage: BTreeMap<u8, Usage> = BTreeMap::new();
    let mut sites: Vec<String> = Vec::new();
    let mut total_commands = 0usize;

    for entry in &manifest {
        let path = lsb_dir.join(&entry.extracted_filename);
        let data =
            fs::read(&path).unwrap_or_else(|e| panic!("read failed {}: {e}", path.display()));

        let script = LsbScript::parse(&data)
            .unwrap_or_else(|e| panic!("parse failed {}: {e}", entry.archive_path));

        let commands = script
            .parse_commands()
            .unwrap_or_else(|e| panic!("command parse failed {}: {e}", entry.archive_path));

        total_commands += commands.len();
        let page = format!("{} [{}]", entry.extracted_filename, entry.archive_path);

        for (pc, command) in commands.iter().enumerate() {
            let command_type = command.header.command_type.name();

            for field in &command.fields {
                collect_field(
                    &field.value,
                    &page,
                    pc,
                    command_type,
                    command.start_offset,
                    field.name,
                    &mut usage,
                    &mut sites,
                );
            }
        }
    }

    let total_calls: usize = usage.values().map(|u| u.calls).sum();
    let observed: BTreeSet<u8> = usage.keys().copied().collect();

    let mut rows: Vec<_> = usage.iter().collect();
    rows.sort_by(|(a_id, a), (b_id, b)| b.calls.cmp(&a.calls).then_with(|| a_id.cmp(b_id)));

    let home = PathBuf::from(std::env::var_os("HOME").expect("HOME is not set"));
    let out = home.join(".lm-build-tmp");
    fs::create_dir_all(&out).unwrap();

    let mut md = String::new();
    writeln!(&mut md, "# Real-game function matrix").unwrap();
    writeln!(&mut md, "").unwrap();
    writeln!(&mut md, "- Pages: 118").unwrap();
    writeln!(&mut md, "- Commands: {total_commands}").unwrap();
    writeln!(&mut md, "- Observed function IDs: {}", usage.len()).unwrap();
    writeln!(&mut md, "- Total calls: {total_calls}").unwrap();
    writeln!(&mut md, "").unwrap();
    writeln!(
        &mut md,
        "A dispatch status is a source-audit hint, not proof of semantic completeness."
    )
    .unwrap();
    writeln!(&mut md, "").unwrap();
    writeln!(
        &mut md,
        "| ID | Function | Calls | Pages | Arity | Signatures | Command contexts | Status |"
    )
    .unwrap();
    writeln!(&mut md, "|---|---|---:|---:|---|---|---|---|").unwrap();

    let mut matrix_tsv =
        String::from("id\tfunction\tcalls\tpages\tarities\tsignatures\tcommands\tfields\tstatus\n");

    let mut symbols_tsv = String::from("id\tfunction\targument_position\tvariable_symbol\tcalls\n");

    for (id, item) in &rows {
        let arities = count_number(&item.arg_counts);
        let signatures = count_string(&item.signatures);
        let commands = count_string(&item.commands);
        let fields = count_string(&item.fields);
        let status = dispatch_status(**id);

        writeln!(
            &mut md,
            "| 0x{id:02X} | {} | {} | {} | `{}` | `{}` | `{}` | {} |",
            function_name(**id),
            item.calls,
            item.pages.len(),
            md_escape(&arities),
            md_escape(&signatures),
            md_escape(&commands),
            status,
        )
        .unwrap();

        writeln!(
            &mut matrix_tsv,
            "0x{id:02X}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            function_name(**id),
            item.calls,
            item.pages.len(),
            tsv_escape(&arities),
            tsv_escape(&signatures),
            tsv_escape(&commands),
            tsv_escape(&fields),
            status,
        )
        .unwrap();

        for (position, stats) in &item.positions {
            for (symbol, count) in &stats.symbols {
                writeln!(
                    &mut symbols_tsv,
                    "0x{id:02X}\t{}\t{}\t{}\t{}",
                    function_name(**id),
                    position,
                    tsv_escape(symbol),
                    count,
                )
                .unwrap();
            }
        }
    }

    let mut sites_tsv = String::from(
        "id\tfunction\tpage\tpc\tcommand\tfield\toffset\texpr_index\texpr_name\targc\tsignature\targs\n"
    );

    for row in &sites {
        sites_tsv.push_str(row);
        sites_tsv.push('\n');
    }

    let mut unused = String::new();
    for (id, name) in FUNC_NAMES {
        if !observed.contains(id) {
            writeln!(&mut unused, "0x{id:02X}\t{name}").unwrap();
        }
    }

    let unknown: Vec<_> = usage
        .keys()
        .filter(|id| FUNC_NAMES.iter().all(|(known, _)| known != *id))
        .copied()
        .collect();

    fs::write(out.join("real_function_matrix.md"), md).unwrap();
    fs::write(out.join("real_function_matrix.tsv"), matrix_tsv).unwrap();
    fs::write(out.join("real_function_argument_symbols.tsv"), symbols_tsv).unwrap();
    fs::write(out.join("real_function_call_sites.tsv"), sites_tsv).unwrap();
    fs::write(out.join("real_function_unused_ids.tsv"), unused).unwrap();

    println!();
    println!("========== FULL FUNCTION MATRIX ==========");
    println!("Pages: 118");
    println!("Commands: {total_commands}");
    println!("Observed function IDs: {}", usage.len());
    println!("Total calls: {total_calls}");
    println!();
    println!(
        "{:>4} {:<22} {:>7} {:>5}  {:<24} STATUS",
        "ID", "FUNCTION", "CALLS", "PAGES", "ARITY"
    );

    for (id, item) in &rows {
        println!(
            "0x{id:02X} {:<22} {:>7} {:>5}  {:<24} {}",
            function_name(**id),
            item.calls,
            item.pages.len(),
            count_number(&item.arg_counts),
            dispatch_status(**id),
        );
    }

    println!();
    println!("========== ARTIFACTS ==========");
    println!("~/.lm-build-tmp/real_function_matrix.md");
    println!("~/.lm-build-tmp/real_function_matrix.tsv");
    println!("~/.lm-build-tmp/real_function_argument_symbols.tsv");
    println!("~/.lm-build-tmp/real_function_call_sites.tsv");
    println!("~/.lm-build-tmp/real_function_unused_ids.tsv");
    println!("Unknown IDs: {:?}", unknown);
    println!("========== AUDIT COMPLETE ==========");

    assert_eq!(total_calls, sites.len());
}
