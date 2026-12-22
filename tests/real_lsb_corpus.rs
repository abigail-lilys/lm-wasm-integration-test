use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use lm_wasm_probe::lsb::LsbScript;

#[test]
fn all_real_lsb_files_parse_without_unconsumed_bytes() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let corpus = root.join("testdata").join("lsb");

    assert!(
        corpus.is_dir(),
        "LSB corpus directory does not exist: {}",
        corpus.display()
    );

    let mut files: Vec<PathBuf> = fs::read_dir(&corpus)
        .expect("Cannot read LSB corpus")
        .map(|entry| entry.expect("Cannot read directory entry").path())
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

    assert_eq!(files.len(), 118, "Unexpected corpus file count");

    let mut total_commands = 0usize;
    let mut total_bytes = 0usize;
    let mut command_types = BTreeSet::new();

    for path in &files {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("<unknown>");

        let data = fs::read(path).unwrap_or_else(|e| panic!("Cannot read {}: {}", name, e));

        let script = LsbScript::parse(&data)
            .unwrap_or_else(|e| panic!("LSB parse failed for {}: {:?}", name, e));

        assert_eq!(script.version, 117, "{}: unexpected LSB version", name);

        let commands = script
            .parse_commands()
            .unwrap_or_else(|e| panic!("Command parse failed for {}: {:?}", name, e));

        assert_eq!(
            commands.len(),
            script.commands_count as usize,
            "{}: parsed command count mismatch",
            name
        );

        let mut expected_offset = 0usize;

        for (index, command) in commands.iter().enumerate() {
            assert_eq!(
                command.start_offset, expected_offset,
                "{} command #{}: command data has a gap or overlap",
                name, index
            );

            assert!(
                command.end_offset >= command.start_offset,
                "{} command #{}: invalid command offset range",
                name,
                index
            );

            expected_offset = command.end_offset;
            command_types.insert(command.header.command_type as u8);
        }

        assert_eq!(
            expected_offset,
            script.command_data.len(),
            "{}: command data was not consumed completely",
            name
        );

        total_commands += commands.len();
        total_bytes += data.len();
    }

    assert_eq!(total_commands, 43_726, "Unexpected total command count");
    assert_eq!(total_bytes, 5_723_222, "Unexpected total corpus size");
    assert_eq!(
        command_types.len(),
        53,
        "Command type coverage changed; review the corpus"
    );

    println!("Real LSB corpus regression passed");
    println!("Files: {}", files.len());
    println!("Commands: {}", total_commands);
    println!("Bytes: {}", total_bytes);
    println!("Command types covered: {}", command_types.len());
}
