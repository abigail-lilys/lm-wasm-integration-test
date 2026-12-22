use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::{CommandFieldValue, CommandType, LsbScript};

const TARGETS: &[usize] = &[50, 81, 138];

fn is_creation(t: &CommandType) -> bool {
    matches!(
        t,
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

#[test]
fn inspect_component_property_anomalies() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let corpus = root.join("testdata/lsb");

    let mut files: Vec<_> = fs::read_dir(corpus)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case("lsb"))
                    .unwrap_or(false)
        })
        .collect();

    files.sort();

    let mut operand_types = BTreeMap::<(usize, u8), usize>::new();
    let mut expression_lengths = BTreeMap::<(usize, usize), usize>::new();

    for path in files {
        let page = path.file_name().unwrap().to_string_lossy();
        let data = fs::read(&path).unwrap();
        let script = LsbScript::parse(&data).unwrap();
        let commands = script.parse_commands().unwrap();

        for (pc, command) in commands.iter().enumerate() {
            if !is_creation(&command.header.command_type) {
                continue;
            }

            let Some(bitmap) = script.command_params.get(command.header.type_id as usize) else {
                continue;
            };

            let Some(parsers) = command.fields.iter().find_map(|f| {
                if f.name == "components" {
                    if let CommandFieldValue::LiveParserArray(v) = &f.value {
                        return Some(v);
                    }
                }
                None
            }) else {
                continue;
            };

            let mut parser_index = 0usize;

            for (bit_index, enabled) in bitmap.iter().enumerate() {
                if !enabled {
                    continue;
                }

                let id = bit_index + 1;
                let Some(parser) = parsers.get(parser_index) else {
                    break;
                };
                parser_index += 1;

                if !TARGETS.contains(&id) {
                    continue;
                }

                *expression_lengths
                    .entry((id, parser.entries.len()))
                    .or_default() += 1;

                for entry in &parser.entries {
                    for operand in &entry.operands {
                        *operand_types.entry((id, operand.type_id)).or_default() += 1;
                    }
                }

                // Print every non-simple expression, not merely the first samples.
                if parser.entries.len() != 1 {
                    println!("\n========== NON-SIMPLE PROPERTY ==========");
                    println!(
                        "page={} PC={} command={:?} line={} property_id={}",
                        page, pc, command.header.command_type, command.header.line_no, id,
                    );

                    for (i, entry) in parser.entries.iter().enumerate() {
                        println!(
                            "entry[{}] type_id={} name={:?} func={:?}",
                            i,
                            entry.type_id,
                            String::from_utf8_lossy(&entry.name),
                            entry.func,
                        );
                        println!("operands={:#?}", entry.operands);
                    }
                }
            }
        }
    }

    println!("\n========== EXPRESSION LENGTH DISTRIBUTION ==========");
    for ((id, length), count) in expression_lengths {
        println!("property_id={} entries={} count={}", id, length, count);
    }

    println!("\n========== OPERAND TYPE DISTRIBUTION ==========");
    for ((id, type_id), count) in operand_types {
        println!(
            "property_id={} operand_type_id={} count={}",
            id, type_id, count
        );
    }
}
