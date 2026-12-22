use lm_wasm_probe::memory_db;

#[test]
fn get_file_loads_injected_content() {
    memory_db::add_file(b"load_test_existing.txt", b"hello");
    assert_eq!(
        memory_db::get_file(b"load_test_existing.txt"),
        Some(b"hello".to_vec())
    );
}

#[test]
fn get_file_missing_returns_none() {
    let _ = memory_db::drain_missing_files();
    assert_eq!(memory_db::get_file(b"load_test_not_exist.txt"), None);
}

#[test]
fn get_file_missing_registers_missing() {
    let _ = memory_db::drain_missing_files();
    let _ = memory_db::get_file(b"load_test_missing_reg.txt");
    let missing = memory_db::drain_missing_files();
    assert!(
        missing.contains(&memory_db::normalize_path(b"load_test_missing_reg.txt")),
        "missing should contain normalized path, got {:?}",
        missing
    );
}

#[test]
fn get_file_preserves_cp932_bytes() {
    let cp932 = vec![0x83, 0x65, 0x83, 0x58, 0x83, 0x67]; // "テスト"
    memory_db::add_file(b"load_test_cp932.txt", &cp932);
    assert_eq!(memory_db::get_file(b"load_test_cp932.txt"), Some(cp932));
}

#[test]
fn get_file_japanese_backslash_path() {
    // 日文目录 + 反斜杠：グラ + "\\CG\\test.TXT"
    let path: &[u8] = b"\x83\x82\x81\x5b\x83\x68\\CG\\test.TXT";
    memory_db::add_file(path, b"content");
    assert_eq!(memory_db::get_file(path), Some(b"content".to_vec()));
}

#[test]
fn real_0034_load_text_file_operand_order() {
    // 直接验证 0034_START.lsb 中 0x48 的字节级 operand 结构。
    // LiveParser::parse 期望的是内嵌子结构，不是整个 LSB 文件。
    let data = std::fs::read("testdata/lsb/0034_START.lsb").expect("0034_START.lsb 应存在");

    let pattern: &[u8] = &[
        0x48, 0x00, 0x0e, 0x00, 0x00, 0x00, 0x43, 0x47, 0x83, 0x82, 0x81, 0x5b, 0x83, 0x68, 0x83,
        0x8a, 0x83, 0x58, 0x83, 0x67, 0x00, 0x05, 0x00, 0x00, 0x00, 0x5f, 0x5f, 0x5f, 0x5f, 0x30,
    ];
    let pos = data
        .windows(pattern.len())
        .position(|w| w == pattern)
        .expect("0034_START.lsb 中应存在 0x48(target=CGグラフィック, path=____0)");

    let p = &data[pos..];
    assert_eq!(p[1], 0, "operand[0] 应为 PARAM_VAR(0)");
    let len0 = u32::from_le_bytes([p[2], p[3], p[4], p[5]]) as usize;
    assert_eq!(len0, 14);
    assert_eq!(
        &p[6..6 + len0],
        b"CG\x83\x82\x81\x5b\x83\x68\x83\x8a\x83\x58\x83\x67"
    );

    let off1 = 6 + len0;
    assert_eq!(p[off1], 0, "operand[1] 应为 PARAM_VAR(0)");
    let len1 = u32::from_le_bytes([p[off1 + 1], p[off1 + 2], p[off1 + 3], p[off1 + 4]]) as usize;
    assert_eq!(len1, 5);
    assert_eq!(&p[off1 + 5..off1 + 5 + len1], b"____0");
}
