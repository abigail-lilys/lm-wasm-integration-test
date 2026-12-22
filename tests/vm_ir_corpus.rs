use lm_wasm_probe::lsb::LsbScript;
use lm_wasm_probe::vm_ir::VmProgram;

use std::fs;
use std::path::PathBuf;

#[test]
fn all_real_lsb_files_convert_to_vm_ir_without_data_loss() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join("lsb");

    let mut files: Vec<PathBuf> = fs::read_dir(&root)
        .expect("cannot read LSB corpus directory")
        .map(|entry| entry.expect("directory entry error").path())
        .filter(|path| {
            path.extension()
                .and_then(|s| s.to_str())
                .map(|s| s.eq_ignore_ascii_case("lsb"))
                .unwrap_or(false)
        })
        .collect();

    files.sort();

    assert_eq!(files.len(), 118, "unexpected LSB corpus size");

    let mut total_commands = 0usize;
    let mut total_fields = 0usize;
    let mut total_bytes = 0usize;

    for path in &files {
        let data = fs::read(path).expect("cannot read LSB file");

        let script = LsbScript::parse(&data)
            .unwrap_or_else(|e| panic!("LSB parse failed: {:?}: {e:?}", path));

        let commands = script
            .parse_commands()
            .unwrap_or_else(|e| panic!("command parse failed: {:?}: {e:?}", path));

        let program = VmProgram::from_commands(script.version, script.flags, &commands)
            .unwrap_or_else(|e| panic!("VM IR conversion failed: {:?}: {e}", path.display()));

        // 转换前后命令数量必须完全一致。
        assert_eq!(
            program.instruction_count(),
            commands.len(),
            "instruction count mismatch: {:?}",
            path
        );

        // 文件级元数据必须保留。
        assert_eq!(program.version, script.version);
        assert_eq!(program.flags, script.flags);

        // 每条指令必须保留原始命令类型、字段数量和偏移。
        for (index, (command, instruction)) in
            commands.iter().zip(program.instructions.iter()).enumerate()
        {
            assert_eq!(instruction.pc.0, index);
            assert_eq!(instruction.source_index, index);

            assert_eq!(
                instruction.header.type_id, command.header.type_id,
                "type ID mismatch: {:?}, command {}",
                path, index
            );

            assert_eq!(
                instruction.header.command_type, command.header.command_type,
                "command type mismatch: {:?}, command {}",
                path, index
            );

            assert_eq!(instruction.header.indent, command.header.indent);

            assert_eq!(instruction.header.line_no, command.header.line_no);

            assert_eq!(instruction.header.mute, command.header.mute);

            assert_eq!(instruction.header.not_update, command.header.not_update);

            assert_eq!(
                instruction.fields.len(),
                command.fields.len(),
                "field count mismatch: {:?}, command {}",
                path,
                index
            );

            assert_eq!(instruction.source_start, command.start_offset);

            assert_eq!(instruction.source_end, command.end_offset);

            for (ir_field, source_field) in instruction.fields.iter().zip(command.fields.iter()) {
                assert_eq!(ir_field.name, source_field.name);
            }
        }

        // 完整验证指令之间的原始字节范围。
        program.validate().unwrap();

        if let Some(last) = program.instructions.last() {
            assert_eq!(
                last.source_end,
                script.command_data.len(),
                "final command offset mismatch: {:?}",
                path
            );
        } else {
            assert_eq!(script.command_data.len(), 0);
        }

        total_commands += commands.len();
        total_fields += program
            .instructions
            .iter()
            .map(|instruction| instruction.fields.len())
            .sum::<usize>();
        total_bytes += data.len();
    }

    assert_eq!(total_commands, 43_726);

    println!("========== VM IR CORPUS SUMMARY ==========");
    println!("Files:             {}", files.len());
    println!("Commands:          {}", total_commands);
    println!("Command fields:    {}", total_fields);
    println!("Input bytes:       {}", total_bytes);
    println!("IR conversion:     ALL PASSED");
}
