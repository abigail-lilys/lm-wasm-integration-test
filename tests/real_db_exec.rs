// SPDX-License-Identifier: GPL-3.0-or-later
use lm_wasm_probe::memory_db as db;
use std::path::Path;

fn cp932(s: &str) -> Vec<u8> {
    encoding_rs::SHIFT_JIS.encode(s).0.into_owned()
}

// 复现 trace 里的真实序列：Delete -> Create -> LoadTsv，再 SetActive -> SetRecNo(6) -> GetInt(5)
#[test]
fn real_passability_table_matches_raw_text() {
    let fs_path = Path::new("testdata/txt/グラフィック/マップチップ/自宅/自宅通行設定.txt");
    let Ok(raw) = std::fs::read(fs_path) else {
        eprintln!("skip: {} not present", fs_path.display());
        return;
    };
    db::add_file(
        &cp932("グラフィック\\マップチップ\\自宅\\自宅通行設定.txt"),
        &raw,
    );
    db::delete_table(&cp932("通行設定"));
    db::create_table(&cp932("通行設定"));
    // 扩展名大小写故意不同
    assert!(db::load_tsv(&cp932(
        "グラフィック\\マップチップ\\自宅\\自宅通行設定.TXT"
    )));
    assert!(db::set_active(&cp932("通行設定")));
    let (fields, records) = db::table_shape(&cp932("通行設定")).unwrap();
    eprintln!("shape: fields={fields} records={records}");
    assert_eq!(fields, 16);

    assert!(db::set_rec_no(6));
    let got = db::get_int(b"5");

    let text = encoding_rs::SHIFT_JIS.decode(&raw).0.into_owned();
    let lines: Vec<&str> = text.split('\n').map(|l| l.trim_end_matches('\r')).collect();
    let expected: i64 = lines[1 + 6]
        .split('\t')
        .nth(5)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_eq!(got, expected);
}

// 固化 REC_NO_BASE = 0：房间上下边界墙（数据第 0 行、第 11 行）正好对应屏幕第 0 行、第 11 行（16x12 个 50px 格子）。
// 证据：主角在 y=500（第 10 行）被下边界挡住；若按 1 起读，整表会错位一行。尚未在浏览器里实测。
#[test]
fn home_passability_border_rows_pin_rec_no_base() {
    let fs_path = Path::new("testdata/txt/グラフィック/マップチップ/自宅/自宅通行設定.txt");
    let Ok(raw) = std::fs::read(fs_path) else {
        eprintln!("skip: {} not present", fs_path.display());
        return;
    };
    let name = cp932("通行設定");
    let file = cp932("グラフィック\\マップチップ\\自宅\\自宅通行設定.txt");
    db::add_file(&file, &raw);
    db::delete_table(&name);
    db::create_table(&name);
    assert!(db::load_tsv(&file));
    assert_eq!(db::table_shape(&name), Some((16, 12)));
    for rec in [0i64, 11] {
        assert!(db::set_rec_no(rec));
        for f in 0..16 {
            assert_eq!(
                db::get_int(f.to_string().as_bytes()),
                1,
                "rec {rec} field {f} should be a border wall"
            );
        }
    }
    assert!(!db::set_rec_no(12));
    assert_eq!(
        db::get_int(b"5"),
        1,
        "out-of-range rec 12 must preserve the previous valid cursor (rec 11)"
    );
    assert!(db::set_rec_no(6));
    assert_eq!(db::get_int(b"5"), 0, "start tile (5,6) must be passable");
}
