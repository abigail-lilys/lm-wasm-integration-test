use lm_wasm_probe::lsb::LsbScript;
use lm_wasm_probe::vm_ir::VmPc;
use lm_wasm_probe::vm_project::VmProject;
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    archive_index: usize,
    archive_path: String,
    path_cp932_hex: String,
    basename_cp932_hex: String,
    extracted_filename: String,
}

fn decode_hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn dump_range(project: &VmProject, page_index: usize, start: usize, end: usize) {
    let page = project.page(page_index).unwrap();

    println!();
    println!("==================================================");
    println!("PAGE INDEX: {}", page_index);
    println!("RANGE: PC {}..{}", start, end);
    println!("==================================================");

    let instruction_count = page.program.instruction_count();

    for pc in start..end.min(instruction_count) {
        let ins = page.program.instruction(VmPc(pc)).unwrap();

        println!();
        println!(
            "---------- PC {} {:?} ----------",
            pc, ins.header.command_type
        );
        println!("{:#?}", ins.fields);
    }
}

#[test]
fn dump_0115_bootstrap_and_game_main_context() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

    let manifest: Vec<ManifestEntry> =
        serde_json::from_slice(&fs::read(root.join("testdata/lsb_manifest.json")).unwrap())
            .unwrap();

    let mut scripts = Vec::new();

    for entry in &manifest {
        let full_path = decode_hex(&entry.path_cp932_hex);
        let basename = decode_hex(&entry.basename_cp932_hex);

        let data = fs::read(root.join("testdata/lsb").join(&entry.extracted_filename)).unwrap();

        scripts.push((full_path, basename, LsbScript::parse(&data).unwrap()));
    }

    let project = VmProject::from_scripts_with_basenames(scripts).unwrap();

    let entry_115 = manifest
        .iter()
        .find(|entry| entry.archive_index == 115)
        .unwrap();

    let entry_27 = manifest
        .iter()
        .find(|entry| entry.archive_index == 27)
        .unwrap();

    println!("TARGET 115: {}", entry_115.archive_path);
    println!("TARGET 27: {}", entry_27.archive_path);

    // Label 0：完整检查 PC0–35，包括对象读取、删除和创建流程。
    dump_range(&project, 115, 0, 36);

    // Label 115：历史记录初始化流程。
    dump_range(&project, 115, 105, 145);

    // 游戏主入口：检查全局变量和连续 Call。
    dump_range(&project, 27, 0, 25);
}
