use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use lm_wasm_probe::lsb::{CommandFieldValue, CommandType, LiveParser, LsbScript, ParamValue};

const FUNC_GET_PROP: u8 = 0x02;
const MAX_SAMPLES_PER_ID: usize = 8;

#[derive(Default)]
struct IdStats {
    total: usize,
    seen_before: usize,
    not_seen_before: usize,
    pages: BTreeSet<String>,
    unmatched_samples: Vec<String>,
}

fn is_component_creation(command_type: CommandType) -> bool {
    matches!(
        command_type,
        CommandType::BoxNew
            | CommandType::ImgNew
            | CommandType::MesNew
            | CommandType::Timer
            | CommandType::Movie
            | CommandType::Cinema
            | CommandType::Caption
            | CommandType::Menu
            | CommandType::Button
            | CommandType::ParticleNew
            | CommandType::FireNew
            | CommandType::Sound
            | CommandType::EditNew
            | CommandType::MemoNew
            | CommandType::MapImgNew
            | CommandType::WaveNew
            | CommandType::TileNew
            | CommandType::SliderNew
            | CommandType::ScrollbarNew
            | CommandType::GaugeNew
            | CommandType::CGCaption
            | CommandType::PrevMenuNew
    )
}

fn bytes_hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join("")
}

fn describe_first_operand(param: &lm_wasm_probe::lsb::Param) -> String {
    match &param.value {
        ParamValue::StringBytes(bytes) => {
            let kind = match param.type_id {
                0 => "Var",
                4 => "Str",
                _ => "StringBytes",
            };

            format!("{kind}(hex={})", bytes_hex(bytes))
        }
        ParamValue::Int(value) => format!("Int({value})"),
        ParamValue::Float80(value) => {
            format!("Float80({})", bytes_hex(value))
        }
        ParamValue::Flag(value) => format!("Flag({value})"),
    }
}

fn scan_parser(
    parser: &LiveParser,
    page: &str,
    command_index: usize,
    command_type: CommandType,
    line_no: u32,
    previous_property_ids: &BTreeSet<i64>,
    stats: &mut BTreeMap<i64, IdStats>,
    malformed: &mut usize,
) {
    for (entry_index, entry) in parser.entries.iter().enumerate() {
        if entry.func != Some(FUNC_GET_PROP) {
            continue;
        }

        if entry.operands.len() != 2 {
            *malformed += 1;
            continue;
        }

        let property_id = match &entry.operands[1].value {
            ParamValue::Int(id) => *id as i64,
            _ => {
                *malformed += 1;
                continue;
            }
        };

        let first_operand = describe_first_operand(&entry.operands[0]);
        let existed_before = previous_property_ids.contains(&property_id);

        let item = stats.entry(property_id).or_default();
        item.total += 1;
        item.pages.insert(page.to_string());

        if existed_before {
            item.seen_before += 1;
        } else {
            item.not_seen_before += 1;

            if item.unmatched_samples.len() < MAX_SAMPLES_PER_ID {
                item.unmatched_samples.push(format!(
                    "{page} cmd#{command_index} {} line={} entry#{} arg={}",
                    command_type.name(),
                    line_no,
                    entry_index,
                    first_operand,
                ));
            }
        }
    }
}

fn scan_command_fields(
    command: &lm_wasm_probe::lsb::Command,
    page: &str,
    command_index: usize,
    previous_property_ids: &BTreeSet<i64>,
    stats: &mut BTreeMap<i64, IdStats>,
    malformed: &mut usize,
) {
    for field in &command.fields {
        match &field.value {
            CommandFieldValue::LiveParser(parser) => {
                scan_parser(
                    parser,
                    page,
                    command_index,
                    command.header.command_type,
                    command.header.line_no,
                    previous_property_ids,
                    stats,
                    malformed,
                );
            }
            CommandFieldValue::LiveParserArray(parsers) => {
                for parser in parsers {
                    scan_parser(
                        parser,
                        page,
                        command_index,
                        command.header.command_type,
                        command.header.line_no,
                        previous_property_ids,
                        stats,
                        malformed,
                    );
                }
            }
            _ => {}
        }
    }
}

fn page_name(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("<unknown>")
        .to_string()
}

#[test]
fn audit_real_getprop_property_ids_against_component_bitmaps() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let corpus = root.join("testdata").join("lsb");

    let mut files: Vec<PathBuf> = fs::read_dir(&corpus)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case("lsb"))
                    .unwrap_or(false)
        })
        .collect();

    files.sort();

    let mut stats = BTreeMap::<i64, IdStats>::new();
    let mut malformed = 0usize;

    let mut creation_commands = 0usize;
    let mut creation_commands_missing_bitmap = 0usize;
    let mut creation_property_ids = BTreeSet::<i64>::new();
    let mut creation_property_counts = BTreeMap::<i64, usize>::new();

    let mut total_commands = 0usize;
    let mut pages_with_getprop = BTreeSet::<String>::new();

    for path in &files {
        let page = page_name(path);
        let data = fs::read(path).unwrap();
        let script = LsbScript::parse(&data).unwrap();
        let commands = script.parse_commands().unwrap();

        // Each page gets its own history. Never share this set across files.
        let mut previous_property_ids = BTreeSet::<i64>::new();
        let mut page_getprop_count = 0usize;

        for (command_index, command) in commands.iter().enumerate() {
            total_commands += 1;

            // Evaluate the command's expressions against only properties
            // created by earlier commands in this same page.
            let before_total: usize = stats.values().map(|s| s.total).sum();

            scan_command_fields(
                command,
                &page,
                command_index,
                &previous_property_ids,
                &mut stats,
                &mut malformed,
            );

            let after_total: usize = stats.values().map(|s| s.total).sum();
            page_getprop_count += after_total - before_total;

            // Use the actual CommandType whitelist, not bitmap heuristics.
            if !is_component_creation(command.header.command_type) {
                continue;
            }

            creation_commands += 1;

            let type_id = command.header.type_id as usize;
            let bitmap = match script.command_params.get(type_id) {
                Some(bitmap) => bitmap,
                None => {
                    creation_commands_missing_bitmap += 1;
                    continue;
                }
            };

            for (index, enabled) in bitmap.iter().enumerate() {
                if *enabled {
                    let property_id = (index + 1) as i64;

                    creation_property_ids.insert(property_id);
                    previous_property_ids.insert(property_id);

                    *creation_property_counts.entry(property_id).or_default() += 1;
                }
            }
        }

        if page_getprop_count > 0 {
            pages_with_getprop.insert(page);
        }
    }

    let total_getprop: usize = stats.values().map(|s| s.total).sum();

    println!("\n========== GETPROP PAGE-ORDER AUDIT ==========");
    println!("LSB files: {}", files.len());
    println!("Pages containing GetProp: {}", pages_with_getprop.len());
    println!("Total commands: {total_commands}");
    println!("GetProp calls: {total_getprop}");
    println!("Distinct GetProp property IDs: {}", stats.len());
    println!("Malformed GetProp calls: {malformed}");

    println!("\n========== VERIFIED COMPONENT CREATION ==========");
    println!("Component creation commands: {creation_commands}");
    println!("Creation commands missing bitmap: {creation_commands_missing_bitmap}");
    println!(
        "Distinct property IDs in creation bitmaps: {}",
        creation_property_ids.len()
    );

    println!("\n========== GETPROP ID -> CREATION BITMAP ==========");
    println!(
        "{:>8} {:>8} {:>12} {:>12} {:>8} {:>10}",
        "property", "calls", "seen_before", "not_seen", "pages", "global"
    );

    for (id, item) in &stats {
        let global_count = creation_property_counts.get(id).copied().unwrap_or(0);
        let global_present = creation_property_ids.contains(id);

        println!(
            "{:>8} {:>8} {:>12} {:>12} {:>8} {:>10}",
            id,
            item.total,
            item.seen_before,
            item.not_seen_before,
            item.pages.len(),
            if global_present { "present" } else { "absent" },
        );
    }

    let globally_absent: Vec<i64> = stats
        .keys()
        .filter(|id| !creation_property_ids.contains(id))
        .copied()
        .collect();

    println!("\nGetProp IDs absent from all verified creation bitmaps: {globally_absent:?}");

    println!("\n========== UNMATCHED PAGE-ORDER SAMPLES ==========");

    for (id, item) in &stats {
        if item.not_seen_before == 0 {
            continue;
        }

        println!("\nproperty={id}, not_seen_before={}", item.not_seen_before);

        for sample in &item.unmatched_samples {
            println!("  {sample}");
        }
    }

    println!("\n========== AUDIT INTEGRITY ==========");
    println!("Malformed GetProp calls: {malformed}");
    println!("Creation commands missing bitmap: {creation_commands_missing_bitmap}");

    assert_eq!(malformed, 0, "Malformed GetProp calls found");
    assert_eq!(
        creation_commands_missing_bitmap, 0,
        "Component creation command missing bitmap"
    );
}
