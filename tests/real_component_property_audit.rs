use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::{CommandFieldValue, CommandType, LsbScript};

const TARGET_IDS: &[usize] = &[44, 45, 50, 79, 80, 81, 90, 91, 97, 138, 141, 161];

const MAX_SAMPLES_PER_ID: usize = 4;

fn is_component_creation(command_type: &CommandType) -> bool {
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

fn property_name(id: usize) -> &'static str {
    lm_wasm_probe::prop_table::PROP_NAMES
        .get(id)
        .and_then(|name| *name)
        .unwrap_or("UNKNOWN")
}

#[test]
fn audit_real_component_property_expressions() {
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

    let mut property_counts = BTreeMap::<usize, usize>::new();
    let mut by_component = BTreeMap::<(usize, String), usize>::new();
    let mut parser_shapes = BTreeMap::<(usize, usize), usize>::new();
    let mut printed = BTreeMap::<usize, usize>::new();

    let mut total_components = 0usize;
    let mut total_properties = 0usize;

    for path in files {
        let page = path.file_name().unwrap().to_string_lossy().to_string();

        let data = fs::read(&path).unwrap();
        let script = LsbScript::parse(&data).unwrap();
        let commands = script.parse_commands().unwrap();

        for (pc, command) in commands.iter().enumerate() {
            let command_type = &command.header.command_type;

            if !is_component_creation(command_type) {
                continue;
            }

            let type_id = command.header.type_id as usize;
            let Some(bitmap) = script.command_params.get(type_id) else {
                continue;
            };

            let Some(components) = command.fields.iter().find_map(|field| {
                if field.name == "components" {
                    if let CommandFieldValue::LiveParserArray(values) = &field.value {
                        return Some(values);
                    }
                }
                None
            }) else {
                continue;
            };

            total_components += 1;

            let mut component_index = 0usize;

            for (bit_index, enabled) in bitmap.iter().enumerate() {
                if !enabled {
                    continue;
                }

                let property_id = bit_index + 1;
                let Some(parser) = components.get(component_index) else {
                    break;
                };
                component_index += 1;

                total_properties += 1;

                *property_counts.entry(property_id).or_default() += 1;

                *by_component
                    .entry((property_id, format!("{command_type:?}")))
                    .or_default() += 1;

                *parser_shapes
                    .entry((property_id, parser.entries.len()))
                    .or_default() += 1;

                if !TARGET_IDS.contains(&property_id) || *command_type != CommandType::PrevMenuNew {
                    continue;
                }

                let count = printed.entry(property_id).or_default();
                if *count >= MAX_SAMPLES_PER_ID {
                    continue;
                }
                *count += 1;

                println!("\n==================================================");
                println!(
                    "PROPERTY id={} name={} page={} PC={} command={:?} line={}",
                    property_id,
                    property_name(property_id),
                    page,
                    pc,
                    command_type,
                    command.header.line_no,
                );
                println!(
                    "parser_entries={} component_index={}",
                    parser.entries.len(),
                    component_index - 1,
                );

                for (entry_index, entry) in parser.entries.iter().enumerate() {
                    println!(
                        "  entry[{}] type_id={} name={:?} func={:?}",
                        entry_index,
                        entry.type_id,
                        String::from_utf8_lossy(&entry.name),
                        entry.func,
                    );

                    println!("    operands={:#?}", entry.operands);
                }
            }
        }
    }

    println!("\n========== COMPONENT PROPERTY TOTALS ==========");
    println!("Component creation commands: {total_components}");
    println!("Total enabled component properties: {total_properties}");

    println!("\n========== TARGET PROPERTY COUNTS ==========");
    for id in TARGET_IDS {
        println!(
            "id={:>3} {:<18} count={}",
            id,
            property_name(*id),
            property_counts.get(id).copied().unwrap_or(0),
        );
    }

    println!("\n========== TARGET PROPERTY / COMPONENT TYPE ==========");
    for ((id, component), count) in &by_component {
        if TARGET_IDS.contains(id) {
            println!(
                "id={:>3} {:<18} component={:<16} count={}",
                id,
                property_name(*id),
                component,
                count,
            );
        }
    }

    println!("\n========== TARGET PROPERTY / EXPRESSION LENGTH ==========");
    for ((id, entry_count), count) in &parser_shapes {
        if TARGET_IDS.contains(id) {
            println!(
                "id={:>3} {:<18} entries={:<3} count={}",
                id,
                property_name(*id),
                entry_count,
                count,
            );
        }
    }

    println!("\n========== TARGET IDS NOT PRESENT IN COMPONENT BITMAPS ==========");
    for id in TARGET_IDS {
        if !property_counts.contains_key(id) {
            println!(
                "id={:>3} {} -- absent from all component creation bitmaps",
                id,
                property_name(*id),
            );
        }
    }
}
