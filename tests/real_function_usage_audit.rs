use lm_wasm_probe::func_table::FUNC_NAMES;
use lm_wasm_probe::lsb::{
    CommandFieldValue, LiveParser, LsbScript, OpeData, OpeDataType, Param, ParamValue,
};
use lm_wasm_probe::vm_eval::{
    evaluate, set_host_stub, EvalContext, EvalError, EvalProgress, EvalValue, LiveEvaluator,
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    extracted_filename: String,
    archive_path: String,
}

#[derive(Default)]
struct Usage {
    calls: usize,
    pages: BTreeSet<String>,
    page_calls: BTreeMap<String, usize>,
    examples: Vec<String>,
}

fn function_name(id: u8) -> &'static str {
    FUNC_NAMES
        .iter()
        .find(|(func_id, _)| *func_id == id)
        .map(|(_, name)| *name)
        .unwrap_or("UNKNOWN")
}

fn visit_parser(parser: &LiveParser, page: &str, usage: &mut BTreeMap<u8, Usage>) {
    for entry in &parser.entries {
        if OpeDataType::from_byte(entry.type_id) == Some(OpeDataType::Func) {
            if let Some(id) = entry.func {
                let item = usage.entry(id).or_default();
                item.calls += 1;
                item.pages.insert(page.to_owned());
                *item.page_calls.entry(page.to_owned()).or_insert(0) += 1;

                if item.examples.len() < 5 && !item.examples.iter().any(|s| s == page) {
                    item.examples.push(page.to_owned());
                }
            }
        }
    }
}

fn visit_field(value: &CommandFieldValue, page: &str, usage: &mut BTreeMap<u8, Usage>) {
    match value {
        CommandFieldValue::LiveParser(parser) => {
            visit_parser(parser, page, usage);
        }
        CommandFieldValue::LiveParserArray(parsers) => {
            for parser in parsers {
                visit_parser(parser, page, usage);
            }
        }
        CommandFieldValue::Bytes(_)
        | CommandFieldValue::U32(_)
        | CommandFieldValue::U8(_)
        | CommandFieldValue::TpWord(_) => {}
    }
}

// ---- 分发探测：不依赖手工维护的列表 ----
// 关闭 host stub 后，对每个函数 ID 用 0..=4 个不同类型的实参调用 evaluate。
// 只要有一次结果不是 HostFunctionRequired(该 ID)，就说明 vm_eval 里存在专用分支。
// 这只证明“有分支”，不证明语义正确；语义证据看 tests_refs 与 e2e 路线。
const PARAM_INT: u8 = 1;
const PARAM_STR: u8 = 4;

fn probe_param(kind: u8, i: usize) -> Param {
    match kind {
        0 => Param {
            type_id: PARAM_INT,
            value: ParamValue::Int(i as i32 + 1),
        },
        _ => Param {
            type_id: PARAM_STR,
            value: ParamValue::StringBytes(b"a".to_vec()),
        },
    }
}

/// 返回 (是否有专用分支, 命中的实参形态说明)
fn probe_dispatch(id: u8) -> (bool, String) {
    // SelectOpenFile / SelectSaveFile / SelectDirectory 是可暂停的宿主函数，
    // 不经 evaluate() 的同步 call_function；使用 by-ref 输出参数确认请求和续体。
    if matches!(id, 0x94 | 0x95 | 0x96) {
        let parser = LiveParser {
            entries: vec![OpeData {
                type_id: OpeDataType::Func as u8,
                name: b"____probe_result".to_vec(),
                func: Some(id),
                operands: vec![
                    Param {
                        type_id: 0,
                        value: ParamValue::StringBytes(b"probe_selected_path".to_vec()),
                    },
                    Param {
                        type_id: PARAM_STR,
                        value: ParamValue::StringBytes(b"All files|*.*".to_vec()),
                    },
                ],
            }],
        };
        let result = std::panic::catch_unwind(|| {
            let mut ctx = EvalContext::new();
            let mut evaluator = LiveEvaluator::new(&mut ctx);
            evaluator.evaluate_resumable(&parser, None, false)
        });
        return match result {
            Ok(Ok(EvalProgress::FileDialogRequested { request, .. }))
                if request.function == id && request.filter == b"All files|*.*" =>
            {
                (true, "host-file-dialog-request".to_string())
            }
            Ok(Err(EvalError::HostFunctionRequired(function))) if function == id => {
                (false, "host-required".to_string())
            }
            Ok(Err(_)) => (true, "err".to_string()),
            Ok(Ok(_)) => (true, "ok".to_string()),
            Err(_) => (true, "panic".to_string()),
        };
    }

    let mut hits: Vec<String> = Vec::new();
    // arity 0 和未定义变量会在分发前就报别的错，会把“无分支”误判成“有分支”，所以只用 1..=4 个 int/str。
    for arity in 1..=4usize {
        for kind in 0..2u8 {
            let operands: Vec<Param> = (0..arity).map(|i| probe_param(kind, i)).collect();
            let parser = LiveParser {
                entries: vec![OpeData {
                    type_id: OpeDataType::Func as u8,
                    name: b"____r".to_vec(),
                    func: Some(id),
                    operands,
                }],
            };
            let res = std::panic::catch_unwind(|| {
                let mut ctx = EvalContext::new();
                if id == 0x9D {
                    // DeleteStack 需要运行时调用栈；探测时提供足够深度以验证分发入口。
                    ctx.set(b"@StackCount".to_vec(), EvalValue::Int(8));
                    ctx.set_delete_stack_enabled(true);
                }
                evaluate(&parser, &mut ctx)
            });
            let tag = match res {
                Err(_) => Some("panic"),
                Ok(Err(EvalError::HostFunctionRequired(x))) if x == id => None,
                Ok(Err(_)) => Some("err"),
                Ok(Ok(_)) => Some("ok"),
            };
            if let Some(t) = tag {
                let k = ["int", "str"][kind as usize];
                hits.push(format!("{t}@{arity}{k}"));
            }
        }
    }
    let dedicated = !hits.is_empty();
    hits.truncate(3);
    (dedicated, hits.join(","))
}

/// 读取 `$LM_ROUTE_COUNTS_DIR/*.tsv`（由无头路线测试的 Drop 守卫写出），按函数 ID 求和。
/// 没设置该环境变量或目录为空 => None（矩阵里路线列显示 "-"，不当作 0 次）。
fn load_route_counts() -> Option<(BTreeMap<u8, u64>, usize)> {
    let dir = std::env::var("LM_ROUTE_COUNTS_DIR").ok()?;
    let mut sum: BTreeMap<u8, u64> = BTreeMap::new();
    let mut files = 0usize;
    for e in fs::read_dir(&dir).ok()?.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("tsv") {
            continue;
        }
        files += 1;
        for line in fs::read_to_string(&p).ok()?.lines() {
            let mut it = line.split('\t');
            let (Some(id), Some(n)) = (it.next(), it.next()) else {
                continue;
            };
            let Ok(id) = u8::from_str_radix(id.trim_start_matches("0x"), 16) else {
                continue;
            };
            let Ok(n) = n.parse::<u64>() else { continue };
            *sum.entry(id).or_insert(0) += n;
        }
    }
    if files == 0 {
        None
    } else {
        Some((sum, files))
    }
}

/// 宽松度探测：给每个函数塞 9 个实参（远超任何真实签名）。严格实现应当报参数个数错误；
/// 返回 Ok 说明它会忽略多余/错误的实参（可能是变参，也可能是在掩盖错误，需要人工复核）。
fn probe_overarity(id: u8) -> String {
    let mut out = Vec::new();
    for kind in 0..2u8 {
        let operands: Vec<Param> = (0..9usize).map(|i| probe_param(kind, i)).collect();
        let parser = LiveParser {
            entries: vec![OpeData {
                type_id: OpeDataType::Func as u8,
                name: b"____r".to_vec(),
                func: Some(id),
                operands,
            }],
        };
        let res = std::panic::catch_unwind(|| {
            let mut ctx = EvalContext::new();
            evaluate(&parser, &mut ctx)
        });
        out.push(match res {
            Err(_) => "panic",
            Ok(Err(EvalError::HostFunctionRequired(x))) if x == id => "host",
            Ok(Err(_)) => "err",
            Ok(Ok(_)) => "OK",
        });
    }
    out.join("/")
}

/// 统计测试源码里出现 0xNN 的次数（近似的“语义证据”，不是覆盖率）。
fn tests_refs(root: &PathBuf) -> BTreeMap<u8, usize> {
    let mut map = BTreeMap::new();
    // 从 src/*.rs 里收集 `const FUNC_XXX: u8 = 0xNN;`，得到 函数ID -> 常量名。
    let mut consts: BTreeMap<u8, Vec<String>> = BTreeMap::new();
    if let Ok(rd) = fs::read_dir(root.join("src")) {
        for e in rd.flatten() {
            let Ok(text) = fs::read_to_string(e.path()) else {
                continue;
            };
            for line in text.lines() {
                let line = line.trim_start_matches("pub ").trim();
                let Some(rest) = line.strip_prefix("const FUNC_") else {
                    continue;
                };
                let Some((name, tail)) = rest.split_once(": u8 = 0x") else {
                    continue;
                };
                let hex: String = tail.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
                if let Ok(id) = u8::from_str_radix(&hex, 16) {
                    consts.entry(id).or_default().push(format!("FUNC_{name}"));
                }
            }
        }
    }
    let mut files: Vec<PathBuf> = Vec::new();
    for dir in ["tests", "src"] {
        if let Ok(rd) = fs::read_dir(root.join(dir)) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().and_then(|x| x.to_str()) == Some("rs") {
                    files.push(p);
                }
            }
        }
    }
    for f in files {
        // 当前审计文件自己不算证据
        if f.file_name().and_then(|n| n.to_str()) == Some("real_function_usage_audit.rs") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&f) else {
            continue;
        };
        let in_src = f.starts_with(root.join("src"));
        let body = if in_src {
            match text.find("#[cfg(test)]") {
                Some(pos) => &text[pos..],
                None => continue,
            }
        } else {
            &text[..]
        };
        let lower = body.to_ascii_lowercase();
        for (id, _) in FUNC_NAMES {
            let needle = format!("0x{id:02x}");
            *map.entry(*id).or_insert(0) += lower.matches(&needle).count();
            // 许多函数在测试里是用 FUNC_XXX 常量引用的，只数十六进制会严重低估。
            if let Some(names) = consts.get(id) {
                for n in names {
                    *map.entry(*id).or_insert(0) += body.matches(n.as_str()).count();
                }
            }
        }
    }
    map
}

#[test]
fn audit_real_game_function_usage() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest_path = root.join("testdata/lsb_manifest.json");
    let lsb_dir = root.join("testdata/lsb");

    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).expect("invalid LSB manifest");

    assert_eq!(manifest.len(), 118);

    let mut usage: BTreeMap<u8, Usage> = BTreeMap::new();
    let mut total_commands = 0usize;
    let mut parsed_pages = 0usize;

    for entry in &manifest {
        let path = lsb_dir.join(&entry.extracted_filename);
        let data =
            fs::read(&path).unwrap_or_else(|e| panic!("read failed: {}: {e}", path.display()));

        let script = LsbScript::parse(&data)
            .unwrap_or_else(|e| panic!("LSB parse failed: {}: {e}", entry.archive_path));

        let commands = script
            .parse_commands()
            .unwrap_or_else(|e| panic!("command parse failed: {}: {e}", entry.archive_path));

        total_commands += commands.len();
        parsed_pages += 1;

        let page = entry.extracted_filename.as_str();

        for command in &commands {
            for field in &command.fields {
                visit_field(&field.value, page, &mut usage);
            }
        }
    }

    let total_calls: usize = usage.values().map(|u| u.calls).sum();

    println!();
    println!("========== REAL GAME FUNCTION USAGE ==========");
    println!("Pages: {parsed_pages}");
    println!("Commands: {total_commands}");
    println!("Distinct function IDs: {}", usage.len());
    println!("Total function calls: {total_calls}");
    println!();
    println!("{:>4} {:>8} {:>7}  {}", "ID", "CALLS", "PAGES", "NAME");
    println!("{}", "-".repeat(65));

    let mut rows: Vec<_> = usage.iter().collect();
    rows.sort_by(|(id_a, a), (id_b, b)| b.calls.cmp(&a.calls).then_with(|| id_a.cmp(id_b)));

    for (id, item) in rows {
        println!(
            "{:>4} {:>8} {:>7}  {}",
            format!("0x{id:02X}"),
            item.calls,
            item.pages.len(),
            function_name(*id),
        );

        for page in &item.examples {
            println!("                         - {page}");
        }
    }

    // ---- 函数矩阵：语料使用 x 分发探测 x 测试证据 ----
    set_host_stub(false);
    let refs = tests_refs(&root);
    struct Row {
        id: u8,
        name: &'static str,
        calls: usize,
        pages: usize,
        dedicated: bool,
        probe: String,
        over9: String,
        refs: usize,
        route: Option<u64>,
    }
    let route_counts = load_route_counts();
    let mut matrix: Vec<Row> = Vec::new();
    for (id, name) in FUNC_NAMES {
        let (dedicated, probe) = probe_dispatch(*id);
        let (calls, pages) = usage
            .get(id)
            .map(|u| (u.calls, u.pages.len()))
            .unwrap_or((0, 0));
        matrix.push(Row {
            id: *id,
            name,
            calls,
            pages,
            dedicated,
            probe,
            over9: probe_overarity(*id),
            refs: refs.get(id).copied().unwrap_or(0),
            route: route_counts
                .as_ref()
                .map(|(m, _)| m.get(id).copied().unwrap_or(0)),
        });
    }

    let used_missing: Vec<&Row> = {
        let mut v: Vec<&Row> = matrix
            .iter()
            .filter(|r| r.calls > 0 && !r.dedicated)
            .collect();
        v.sort_by(|a, b| b.calls.cmp(&a.calls).then(a.id.cmp(&b.id)));
        v
    };
    let used_ok: Vec<&Row> = matrix
        .iter()
        .filter(|r| r.calls > 0 && r.dedicated)
        .collect();
    let unused_missing = matrix
        .iter()
        .filter(|r| r.calls == 0 && !r.dedicated)
        .count();
    let unused_ok = matrix
        .iter()
        .filter(|r| r.calls == 0 && r.dedicated)
        .count();

    println!();
    println!("========== FUNCTION MATRIX ==========");
    println!(
        "table={} used={} | used+dedicated={} used+MISSING={} | unused+dedicated={} unused+missing={}",
        matrix.len(),
        usage.len(),
        used_ok.len(),
        used_missing.len(),
        unused_ok,
        unused_missing
    );
    let calls_missing: usize = used_missing.iter().map(|r| r.calls).sum();
    println!(
        "corpus calls covered by dedicated arms: {}/{} ({} calls still MISSING)",
        total_calls - calls_missing,
        total_calls,
        calls_missing
    );
    println!();
    println!("-- USED but no dedicated arm (fix queue, by calls) --");
    for r in &used_missing {
        println!(
            "  0x{:02X} {:<16} calls={:<5} pages={:<3}",
            r.id, r.name, r.calls, r.pages
        );
    }
    println!();
    println!("-- USED with dedicated arm (probe | hex refs in tests, 0 = no test evidence) --");
    for r in &used_ok {
        println!(
            "  0x{:02X} {:<16} calls={:<5} pages={:<3} refs={:<3} route={:<5} {}",
            r.id,
            r.name,
            r.calls,
            r.pages,
            r.refs,
            r.route.map(|n| n.to_string()).unwrap_or_else(|| "-".into()),
            r.probe
        );
    }

    println!();
    println!("-- LENIENT? dedicated arms that return Ok for 9 junk operands (int/str) -- review: variadic or masking");
    for r in used_ok.iter().filter(|r| r.over9.contains("OK")) {
        println!(
            "  0x{:02X} {:<16} calls={:<5} over9={}",
            r.id, r.name, r.calls, r.over9
        );
    }
    match &route_counts {
        None => println!(
            "\n(route counts: LM_ROUTE_COUNTS_DIR not set or empty; route column shows '-')"
        ),
        Some((_, files)) => {
            let hit = used_ok.iter().filter(|r| r.route.unwrap_or(0) > 0).count();
            println!(
                "\nroute evidence ({} route test files): used+dedicated functions hit on route = {}/{}",
                files,
                hit,
                used_ok.len()
            );
            println!("-- used+dedicated but NOT hit on any route test (no runtime evidence yet, by corpus calls) --");
            let mut v: Vec<&&Row> = used_ok
                .iter()
                .filter(|r| r.route.unwrap_or(0) == 0)
                .collect();
            v.sort_by(|a, b| b.calls.cmp(&a.calls).then(a.id.cmp(&b.id)));
            // 路线目标页：按“该页能覆盖多少个未命中函数（以及调用次数）”排序，决定下一条路线该走进哪些页面。
            let mut per_page: BTreeMap<&str, (BTreeSet<u8>, usize)> = BTreeMap::new();
            for r in &v {
                if let Some(u) = usage.get(&r.id) {
                    for (pg, n) in &u.page_calls {
                        let e = per_page.entry(pg.as_str()).or_default();
                        e.0.insert(r.id);
                        e.1 += n;
                    }
                }
            }
            for r in v {
                println!(
                    "  0x{:02X} {:<16} calls={:<5} pages={:<3} refs={}",
                    r.id, r.name, r.calls, r.pages, r.refs
                );
            }
            let mut ranked: Vec<(&str, usize, usize)> = per_page
                .iter()
                .map(|(pg, (ids, n))| (*pg, ids.len(), *n))
                .collect();
            ranked.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)).then(a.0.cmp(b.0)));
            println!("-- route target pages (unhit functions covered / calls) --");
            for (pg, nfunc, ncalls) in ranked.iter().take(15) {
                println!("  {pg}  funcs={nfunc} calls={ncalls}");
            }
        }
    }

    if let Ok(out) = std::env::var("LM_MATRIX_OUT") {
        let mut tsv =
            String::from("id\tname\tcalls\tpages\tstatus\ttests_refs\troute_calls\tover9\tprobe\n");
        for r in &matrix {
            let status = match (r.calls > 0, r.dedicated) {
                (true, true) => "used-dedicated",
                (true, false) => "used-MISSING",
                (false, true) => "unused-dedicated",
                (false, false) => "unused-missing",
            };
            tsv.push_str(&format!(
                "0x{:02X}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                r.id,
                r.name,
                r.calls,
                r.pages,
                status,
                r.refs,
                r.route.map(|n| n.to_string()).unwrap_or_else(|| "-".into()),
                r.over9,
                r.probe
            ));
        }
        fs::write(&out, tsv).expect("write LM_MATRIX_OUT");
        println!("matrix written to {out}");
    }

    // 语料里出现的函数 ID 必须都在函数表中，否则审计本身不可信。
    for id in usage.keys() {
        assert!(
            FUNC_NAMES.iter().any(|(fid, _)| fid == id),
            "function id 0x{id:02X} used in corpus but absent from FUNC_NAMES"
        );
    }

    println!();
    println!("========== UNUSED FUNCTION TABLE ENTRIES ==========");

    for (id, name) in FUNC_NAMES {
        if !usage.contains_key(id) {
            println!("0x{id:02X}  {name}");
        }
    }

    println!("========== AUDIT COMPLETE ==========");
}
