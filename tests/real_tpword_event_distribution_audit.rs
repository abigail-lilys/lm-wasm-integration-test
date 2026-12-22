use lm_wasm_probe::lsb::{CommandFieldValue, CommandType, LsbScript};
use lm_wasm_probe::tpword::Node;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    archive_index: usize,
    archive_path: String,
    extracted_filename: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Default, Debug)]
struct PageStats {
    commands: usize,
    doevent: usize,
    textins: usize,
    events: usize,
    chars: usize,
    returns: usize,
    vars: usize,
    unknown: usize,
}

#[test]
fn audit_tpword_event_distribution() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    let mut total_commands = 0usize;
    let mut total_doevent = 0usize;
    let mut total_textins = 0usize;

    let mut total_events = 0usize;
    let mut total_chars = 0usize;
    let mut total_returns = 0usize;
    let mut total_vars = 0usize;
    let mut total_unknown = 0usize;

    let mut pages_with_doevent = 0usize;
    let mut pages_with_textins = 0usize;
    let mut pages_with_events = 0usize;
    let mut pages_with_both = 0usize;

    let mut event_frequency = BTreeMap::<Vec<u8>, usize>::new();
    let mut page_stats = BTreeMap::<String, PageStats>::new();

    for page in &manifest {
        let path = root.join("testdata/lsb").join(&page.extracted_filename);
        let script = LsbScript::parse(&fs::read(path).unwrap()).unwrap();
        let commands = script.parse_commands().unwrap();

        let mut stats = PageStats::default();
        stats.commands = commands.len();

        total_commands += commands.len();

        for (pc, command) in commands.iter().enumerate() {
            if command.header.command_type == CommandType::DoEvent {
                total_doevent += 1;
                stats.doevent += 1;
            }

            if command.header.command_type != CommandType::TextIns {
                continue;
            }

            total_textins += 1;
            stats.textins += 1;

            for field in &command.fields {
                let CommandFieldValue::TpWord(tpword) = &field.value else {
                    continue;
                };

                for (node_index, node) in tpword.body.iter().enumerate() {
                    match node {
                        Node::Event { condition, event } => {
                            total_events += 1;
                            stats.events += 1;
                            *event_frequency.entry(event.clone()).or_default() += 1;

                            println!();
                            println!("========== TPWORD EVENT #{total_events} ==========");
                            println!("ARCHIVE INDEX: {}", page.archive_index);
                            println!("PAGE: {}", page.archive_path);
                            println!("FILE: {}", page.extracted_filename);
                            println!("PC: {pc}");
                            println!("COMMAND: {:?}", command.header.command_type);
                            println!("NODE INDEX: {node_index}");
                            println!("TPWORD VERSION: {}", tpword.version);
                            println!("CONDITION: {condition:?}");
                            println!("EVENT RAW HEX: {}", hex(event));
                            println!("EVENT UTF8 LOSSY: {}", String::from_utf8_lossy(event));
                        }
                        Node::Char { .. } => {
                            total_chars += 1;
                            stats.chars += 1;
                        }
                        Node::Return { .. } => {
                            total_returns += 1;
                            stats.returns += 1;
                        }
                        Node::Var { .. } => {
                            total_vars += 1;
                            stats.vars += 1;
                        }
                        Node::Unknown(_) => {
                            total_unknown += 1;
                            stats.unknown += 1;
                        }
                    }
                }
            }
        }

        if stats.doevent > 0 {
            pages_with_doevent += 1;
        }

        if stats.textins > 0 {
            pages_with_textins += 1;
        }

        if stats.events > 0 {
            pages_with_events += 1;
        }

        if stats.doevent > 0 && stats.textins > 0 {
            pages_with_both += 1;

            println!();
            println!("========== PAGE HAS BOTH DOEVENT AND TEXTINS ==========");
            println!("ARCHIVE INDEX: {}", page.archive_index);
            println!("PAGE: {}", page.archive_path);
            println!("DOEVENT COUNT: {}", stats.doevent);
            println!("TEXTINS COUNT: {}", stats.textins);
            println!("TPWORD EVENT COUNT: {}", stats.events);
        }

        page_stats.insert(page.archive_path.clone(), stats);
    }

    println!();
    println!("========== GLOBAL SUMMARY ==========");
    println!("TOTAL PAGES: {}", manifest.len());
    println!("TOTAL COMMANDS: {total_commands}");
    println!("TOTAL DOEVENT: {total_doevent}");
    println!("TOTAL TEXTINS: {total_textins}");
    println!("TOTAL NODE EVENT: {total_events}");
    println!("TOTAL NODE CHAR: {total_chars}");
    println!("TOTAL NODE RETURN: {total_returns}");
    println!("TOTAL NODE VAR: {total_vars}");
    println!("TOTAL NODE UNKNOWN: {total_unknown}");

    println!();
    println!("========== PAGE DISTRIBUTION ==========");
    println!("PAGES WITH DOEVENT: {pages_with_doevent}");
    println!("PAGES WITH TEXTINS: {pages_with_textins}");
    println!("PAGES WITH TPWORD EVENT: {pages_with_events}");
    println!("PAGES WITH BOTH DOEVENT AND TEXTINS: {pages_with_both}");

    println!();
    println!("========== TPWORD EVENT STRING FREQUENCY ==========");
    for (event, count) in &event_frequency {
        println!(
            "COUNT={count:>5} HEX={} UTF8_LOSSY={}",
            hex(event),
            String::from_utf8_lossy(event)
        );
    }

    println!();
    println!("========== PAGE STATISTICS ==========");
    for (page, stats) in &page_stats {
        if stats.doevent == 0 && stats.textins == 0 && stats.events == 0 {
            continue;
        }

        println!(
            "DOEVENT={:>3} TEXTINS={:>4} EVENTS={:>4} CHAR={:>6} RETURN={:>4} VAR={:>4} UNKNOWN={:>4}  {}",
            stats.doevent,
            stats.textins,
            stats.events,
            stats.chars,
            stats.returns,
            stats.vars,
            stats.unknown,
            page
        );
    }
}
