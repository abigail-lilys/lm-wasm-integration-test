use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::{CommandFieldValue, CommandType, LsbScript};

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

#[test]
fn audit_real_component_creation_layout() {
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

    let mut total = 0usize;
    let mut with_name = 0usize;
    let mut without_name = 0usize;
    let mut missing_bitmap = 0usize;
    let mut missing_components = 0usize;
    let mut count_mismatch = 0usize;
    let mut by_type = BTreeMap::<String, usize>::new();

    for path in files {
        let filename = path.file_name().unwrap().to_string_lossy();
        let data = fs::read(&path).unwrap();
        let script = LsbScript::parse(&data).unwrap();
        let commands = script.parse_commands().unwrap();

        for (pc, command) in commands.iter().enumerate() {
            let command_type = &command.header.command_type;

            if !is_component_creation(command_type) {
                continue;
            }

            total += 1;
            *by_type.entry(format!("{command_type:?}")).or_default() += 1;

            let type_id = command.header.type_id as usize;
            let bitmap = match script.command_params.get(type_id) {
                Some(bitmap) => bitmap,
                None => {
                    missing_bitmap += 1;
                    println!("MISSING BITMAP: {} PC={} type_id={}", filename, pc, type_id);
                    continue;
                }
            };

            let enabled_count = bitmap.iter().filter(|&&v| v).count();
            let has_name = bitmap.first().copied().unwrap_or(false);

            if has_name {
                with_name += 1;
            } else {
                without_name += 1;
                println!(
                    "NO PR_NAME: {} PC={} command={:?}",
                    filename, pc, command_type
                );
            }

            let components = command.fields.iter().find_map(|field| {
                if field.name == "components" {
                    if let CommandFieldValue::LiveParserArray(values) = &field.value {
                        return Some(values.len());
                    }
                }
                None
            });

            match components {
                None => {
                    missing_components += 1;
                    println!(
                        "MISSING COMPONENTS: {} PC={} enabled={}",
                        filename, pc, enabled_count
                    );
                }
                Some(actual_count) if actual_count != enabled_count => {
                    count_mismatch += 1;
                    println!(
                        "COUNT MISMATCH: {} PC={} enabled={} actual={}",
                        filename, pc, enabled_count, actual_count
                    );
                }
                Some(_) => {}
            }
        }
    }

    println!("\n========== REAL COMPONENT AUDIT ==========");
    println!("Component creation commands: {total}");
    println!("With PR_NAME: {with_name}");
    println!("Without PR_NAME: {without_name}");
    println!("Missing bitmap: {missing_bitmap}");
    println!("Missing components array: {missing_components}");
    println!("Bitmap/components count mismatch: {count_mismatch}");
    println!("\n========== BY COMMAND TYPE ==========");

    for (name, count) in by_type {
        println!("{name}: {count}");
    }

    assert_eq!(missing_bitmap, 0, "Some creation commands have no bitmap");
    assert_eq!(
        missing_components, 0,
        "Some creation commands have no components array"
    );
    assert_eq!(
        count_mismatch, 0,
        "Some component arrays do not match their bitmaps"
    );
}
