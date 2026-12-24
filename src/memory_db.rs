// SPDX-License-Identifier: GPL-3.0-or-later
//! LiveMaker 内存数据库（DB* 系列）的纯逻辑实现。
//! 不做文件 IO：TSV 字节由宿主通过 `add_file` 预先注入。
//! 表格式：首行为 "字段名 类型" 单元格，其后每行一条记录，单元格两端可能带空格。

use std::cell::RefCell;
use std::collections::HashMap;

/// 记录号起点。语料证据不足以判定 0 起还是 1 起，先按 0 起，待渲染后核对。
pub const REC_NO_BASE: i64 = 0;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum DbFieldType {
    #[default]
    Str,
    Int,
    Float,
    Flag,
}

#[derive(Debug, Default, Clone)]
pub struct Table {
    header: Vec<Vec<u8>>,
    field_types: Vec<DbFieldType>,
    field_sizes: Vec<u32>,
    rows: Vec<Vec<Vec<u8>>>,
    rec_no: i64,
    /// LiveMaker DBCreateTable 的 Status 标志。
    status: bool,
}

impl Table {
    pub(crate) fn field_type(&self, index: usize) -> Option<DbFieldType> {
        self.field_types.get(index).copied()
    }

    pub(crate) fn field_size(&self, index: usize) -> Option<u32> {
        self.field_sizes.get(index).copied()
    }

    pub fn field_count(&self) -> usize {
        self.header.len()
    }

    pub fn record_count(&self) -> usize {
        self.rows.len()
    }

    fn cell(&self, field: &[u8]) -> Option<&[u8]> {
        let row = usize::try_from(self.rec_no.checked_sub(REC_NO_BASE)?).ok()?;
        let col = self
            .header
            .iter()
            .position(|name| name.as_slice() == field)?;
        self.rows.get(row)?.get(col).map(|c| c.as_slice())
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DbTrace {
    pub load_tsv_calls: Vec<(Vec<u8>, Vec<u8>, bool)>,
    pub set_rec_no_calls: Vec<(Vec<u8>, i64, usize)>,
    /// (表名, 当前记录号, 字段号, 读到的值)
    pub get_int_calls: Vec<(Vec<u8>, i64, i64, i64)>,
}

/// GameSave 需要保存的内存数据库运行状态。
/// 注入文件、存档标题、显示模式和诊断日志属于宿主/资源状态，不随游戏快照回滚。
#[derive(Debug, Clone)]
pub struct RuntimeDbSnapshot {
    tables: HashMap<Vec<u8>, Table>,
    table_order: Vec<Vec<u8>>,
    active: Option<Vec<u8>>,
}

#[derive(Default)]
struct Db {
    tables: HashMap<Vec<u8>, Table>,
    /// 按创建顺序枚举，不能依赖 HashMap 的迭代顺序。
    table_order: Vec<Vec<u8>>,
    active: Option<Vec<u8>>,
    files: HashMap<Vec<u8>, Vec<u8>>,
    missing: Vec<Vec<u8>>,
    trace_enabled: bool,
    load_tsv_log: Vec<(Vec<u8>, Vec<u8>, bool)>,
    get_int_log: Vec<(Vec<u8>, i64, i64, i64)>,
    set_rec_no_log: Vec<(Vec<u8>, i64, usize)>,
    save_captions: HashMap<i64, Vec<u8>>,
    display_modes: Vec<(i64, i64, i64, i64)>,
    /// 宿主注入的图片尺寸（单帧宽高），键为 normalize_path 后的资源路径。
    image_sizes: HashMap<Vec<u8>, (i64, i64)>,
}

thread_local! {
    static DB: RefCell<Db> = RefCell::new(Db::default());
}

/// 路径规范化：'\' -> '/'，ASCII 大写转小写；CP932 双字节整体保留（避免把尾字节 0x5C 当分隔符）。
pub fn normalize_path(path: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(path.len());
    let mut i = 0;
    while i < path.len() {
        let b = path[i];
        let is_lead = matches!(b, 0x81..=0x9F | 0xE0..=0xFC);
        if is_lead && i + 1 < path.len() {
            out.push(b);
            out.push(path[i + 1]);
            i += 2;
            continue;
        }
        out.push(match b {
            b'\\' => b'/',
            b'A'..=b'Z' => b + 32,
            _ => b,
        });
        i += 1;
    }
    out
}

fn split_cells(line: &[u8]) -> Vec<Vec<u8>> {
    line.split(|&b| b == b'\t').map(|c| c.to_vec()).collect()
}

fn parse_header(line: &[u8]) -> (Vec<Vec<u8>>, Vec<DbFieldType>, Vec<u32>) {
    let mut fields = Vec::new();
    let mut types = Vec::new();
    let mut sizes = Vec::new();

    for cell in split_cells(line) {
        let mut words = cell
            .split(|b| b.is_ascii_whitespace())
            .filter(|part| !part.is_empty());

        fields.push(words.next().unwrap_or_default().to_vec());

        types.push(match words.next() {
            Some(b"int") => DbFieldType::Int,
            Some(b"float") => DbFieldType::Float,
            Some(b"bool") => DbFieldType::Flag,
            _ => DbFieldType::Str,
        });

        sizes.push(
            words
                .next()
                .and_then(|word| std::str::from_utf8(word).ok())
                .and_then(|word| word.parse::<u32>().ok())
                .unwrap_or(80),
        );
    }

    (fields, types, sizes)
}

/// 匹配 Rust str::lines() 的 LF / CRLF 行边界行为，同时保留原始字节。
fn parse_tsv(data: &[u8]) -> (Vec<Vec<u8>>, Vec<DbFieldType>, Vec<u32>, Vec<Vec<Vec<u8>>>) {
    let mut lines: Vec<&[u8]> = Vec::new();
    let mut start = 0;

    for (i, &byte) in data.iter().enumerate() {
        if byte == b'\n' {
            let mut line = &data[start..i];
            if let Some(without_cr) = line.strip_suffix(b"\r") {
                line = without_cr;
            }
            lines.push(line);
            start = i + 1;
        }
    }

    // 末尾没有 LF 时，保留最后一行及其可能存在的孤立 CR。
    if start < data.len() {
        lines.push(&data[start..]);
    }

    // 空输入的 lines() 为空，但上游对默认空 header 执行 split('\t')，
    // 因而仍会得到一个空字段。
    let header_line = lines.first().copied().unwrap_or_default();
    let (header, types, sizes) = parse_header(header_line);
    let width = header.len();

    let rows = lines
        .into_iter()
        .skip(1)
        // 有意偏离 CrySirror（它只丢弃长度为 0 的行）：语料里 172 个 TSV 有 169 个以单个空格结尾
        // （地图 イベント設定/通行設定：1 行表头 + 12 行数据，16 列 = 16x12 地块网格）。
        // 若把这行算作第 13 条记录，按 DBRecordCount 遍历的脚本会多走一行，所以这里丢弃纯空白行。
        .filter(|line| !line.iter().all(u8::is_ascii_whitespace))
        .map(|line| {
            let mut row = split_cells(line);
            row.resize(width.max(row.len()), Vec::new());
            row
        })
        .collect();

    (header, types, sizes, rows)
}

/// CrySirror-compatible integer parser used by DBGetInt.
///
/// Supports `$`-prefixed hexadecimal, parses decimal integers through i64
/// and narrows them to i32, then falls back to truncated f64 -> i32.
pub(crate) fn parse_int(cell: &[u8]) -> i64 {
    let Ok(s) = std::str::from_utf8(cell) else {
        return 0;
    };
    let t = s.trim();

    let parsed = if let Some(hex) = t.strip_prefix('$') {
        i64::from_str_radix(hex, 16).ok().map(|v| v as i32)
    } else {
        t.parse::<i64>()
            .ok()
            .map(|v| v as i32)
            .or_else(|| t.parse::<f64>().ok().map(|f| f.trunc() as i32))
    };

    parsed.map(i64::from).unwrap_or(0)
}

/// Preserve the historical numeric interpretation used only by DB tracing.
fn parse_int_trace(cell: &[u8]) -> i64 {
    match std::str::from_utf8(cell) {
        Ok(s) => {
            let s = s.trim();
            s.parse::<i64>()
                .ok()
                .or_else(|| s.parse::<f64>().ok().map(|f| f as i64))
                .unwrap_or(0)
        }
        Err(_) => 0,
    }
}

/// 宿主注入一个数据文件（路径为脚本里写的 CP932 路径）。
/// 按规范化路径查询已注入的文件内容。找不到返回 None。
/// 与 add_file 共用同一 files 存储；宿主经 add_file 预注入资源。
pub fn get_file(path: &[u8]) -> Option<Vec<u8>> {
    let normalized = normalize_path(path);
    let result = DB.with(|d| d.borrow().files.get(&normalized).cloned());
    if result.is_none() {
        DB.with(|d| d.borrow_mut().missing.push(normalized));
    }
    result
}

thread_local!(static FILE_REVISION: std::cell::Cell<u32> = std::cell::Cell::new(0));

/// 虚拟文件每写入一次加 1，宿主据此丢弃旧的图片缓存。
pub fn file_revision() -> u32 {
    FILE_REVISION.with(|r| r.get())
}

thread_local!(static CINEMA_LENGTHS: std::cell::RefCell<std::collections::HashMap<Vec<u8>, u64>> = Default::default());

/// 宿主注入动画总帧数（60 帧/秒）。
pub fn set_cinema_length(source: &[u8], frames: u64) {
    CINEMA_LENGTHS.with(|m| m.borrow_mut().insert(normalize_path(source), frames));
}

pub fn get_cinema_length(source: &[u8]) -> Option<u64> {
    CINEMA_LENGTHS.with(|m| m.borrow().get(&normalize_path(source)).copied())
}

pub fn add_file(path: &[u8], data: &[u8]) {
    FILE_REVISION.with(|r| r.set(r.get().wrapping_add(1)));
    DB.with(|d| {
        d.borrow_mut()
            .files
            .insert(normalize_path(path), data.to_vec());
    });
}

/// 检查宿主已注入的虚拟文件是否存在；不读取内容，也不记录 missing-file。
/// 路径比较沿用 CP932 安全的规范化规则，与 get_file/add_file 保持一致。
pub fn file_exists(path: &[u8]) -> bool {
    let normalized = normalize_path(path);
    DB.with(|d| d.borrow().files.contains_key(&normalized))
}

/// DBCreateTable：新建（或覆盖）空表并设为当前表。
/// 兼容旧 API：创建普通表。
pub fn create_table(name: &[u8]) {
    create_table_with_status(name, false);
}

/// DBCreateTable：新建或覆盖表；覆盖时从枚举末尾重新加入。
pub fn create_table_with_status(name: &[u8], status: bool) {
    DB.with(|d| {
        let mut d = d.borrow_mut();

        d.table_order.retain(|entry| entry.as_slice() != name);
        d.table_order.push(name.to_vec());

        d.tables.insert(
            name.to_vec(),
            Table {
                status,
                rec_no: -1,
                ..Table::default()
            },
        );

        d.active = Some(name.to_vec());
    });
}

/// DBDeleteTable：表不存在时静默返回 false。
/// DBDeleteTable：表不存在时返回 false。
pub fn delete_table(name: &[u8]) -> bool {
    DB.with(|d| {
        let mut d = d.borrow_mut();
        let removed = d.tables.remove(name).is_some();

        if removed {
            d.table_order.retain(|entry| entry.as_slice() != name);
        }

        if d.active.as_deref() == Some(name) {
            d.active = None;
        }

        removed
    })
}

/// DBDeleteTable()：删除当前活动表；没有活动表时返回 false。
pub fn delete_active_table() -> bool {
    let active = DB.with(|d| d.borrow().active.clone());
    match active {
        Some(name) => delete_table(&name),
        None => false,
    }
}

/// DBSetActive：表不存在时保留原活动表，返回 false。
pub fn set_active(name: &[u8]) -> bool {
    DB.with(|d| {
        let mut d = d.borrow_mut();
        if d.tables.contains_key(name) {
            d.active = Some(name.to_vec());
            true
        } else {
            false
        }
    })
}

/// DBSetRecNo：作用于当前表。
pub fn set_rec_no(n: i64) -> bool {
    DB.with(|d| {
        let mut d = d.borrow_mut();
        let Some(name) = d.active.clone() else {
            return false;
        };

        let (ok, rec_count) = match d.tables.get_mut(&name) {
            Some(t) => {
                let row = n
                    .checked_sub(REC_NO_BASE)
                    .and_then(|v| usize::try_from(v).ok());
                let valid = row.is_some_and(|r| r < t.record_count());
                if valid {
                    t.rec_no = n;
                }
                (valid, t.record_count())
            }
            None => (false, 0),
        };

        if ok && d.trace_enabled {
            d.set_rec_no_log.push((name, n, rec_count));
        }
        ok
    })
}

/// DBGetInt：按字段名读取当前记录；字段缺失或无法解析时返回 0。
pub fn get_int(field: &[u8]) -> i64 {
    DB.with(|d| {
        let mut d = d.borrow_mut();
        let trace_field = parse_int_trace(field);
        let found = d.active.clone().and_then(|n| {
            d.tables.get(&n).map(|t| {
                (
                    n.clone(),
                    t.rec_no,
                    t.cell(field).map(parse_int).unwrap_or(0),
                )
            })
        });

        match found {
            Some((name, rec, value)) => {
                if d.trace_enabled {
                    // Keep the legacy numeric trace field for existing diagnostics.
                    d.get_int_log.push((name, rec, trace_field, value));
                }
                value
            }
            None => 0,
        }
    })
}

/// DBGetFloat：按字段名读取当前记录；字段缺失或无法解析时返回 0.0。
pub fn get_float(field: &[u8]) -> f64 {
    DB.with(|d| {
        let d = d.borrow();
        d.active
            .as_ref()
            .and_then(|name| d.tables.get(name))
            .and_then(|table| table.cell(field))
            .and_then(|cell| std::str::from_utf8(cell).ok())
            .and_then(|value| value.trim().parse::<f64>().ok())
            .unwrap_or(0.0)
    })
}

/// DBLoadTsvFile：把已注入的文件载入当前表；文件缺失时记入缺失列表并返回 false。
pub fn load_tsv(path: &[u8]) -> bool {
    DB.with(|d| {
        let mut d = d.borrow_mut();
        let key = normalize_path(path);
        let Some(data) = d.files.get(&key).cloned() else {
            if !d.missing.contains(&key) {
                d.missing.push(key.clone());
            }
            if d.trace_enabled {
                let name = d.active.clone().unwrap_or_default();
                d.load_tsv_log.push((name, key, false));
            }
            return false;
        };
        let Some(name) = d.active.clone() else {
            if d.trace_enabled {
                d.load_tsv_log.push((Vec::new(), key, false));
            }
            return false;
        };
        let (header, field_types, field_sizes, rows) = parse_tsv(&data);
        let ok = match d.tables.get_mut(&name) {
            Some(t) => {
                t.header = header;
                t.field_types = field_types;
                t.field_sizes = field_sizes;
                t.rows = rows;
                // CrySirror：载入后有数据行时游标在第 0 行，否则为 -1。
                t.rec_no = if t.rows.is_empty() { -1 } else { REC_NO_BASE };
                true
            }
            None => false,
        };
        if d.trace_enabled {
            d.load_tsv_log.push((name, key, ok));
        }
        ok
    })
}

/// 取走“脚本要载入但宿主没注入”的规范化路径，供宿主补齐。
pub fn drain_missing_files() -> Vec<Vec<u8>> {
    DB.with(|d| std::mem::take(&mut d.borrow_mut().missing))
}

/// DBAddField：按 LiveMaker VarType 代码向活动表添加字段。
/// 类型码：1 Int / 2 Float / 3 Flag / 4 Str。
pub(crate) fn db_add_field(name: &[u8], type_code: i64, size: i64) -> Result<bool, &'static str> {
    let field_type = match type_code {
        1 => DbFieldType::Int,
        2 => DbFieldType::Float,
        3 => DbFieldType::Flag,
        4 => DbFieldType::Str,
        _ => return Err("invalid field type"),
    };

    DB.with(|d| {
        let mut d = d.borrow_mut();
        let active = d.active.clone().ok_or("no active table")?;
        let table = d.tables.get_mut(&active).ok_or("no active table")?;

        if table.header.iter().any(|field| field.as_slice() == name) {
            return Ok(false);
        }

        table
            .field_types
            .resize(table.header.len(), DbFieldType::Str);
        table.field_sizes.resize(table.header.len(), 80);
        table.header.push(name.to_vec());
        table.field_types.push(field_type);
        table.field_sizes.push(size.clamp(0, 1 << 20) as u32);

        let default_value: &[u8] = match field_type {
            DbFieldType::Int | DbFieldType::Float => b"0",
            DbFieldType::Flag => b"FALSE",
            DbFieldType::Str => b"",
        };

        for row in &mut table.rows {
            row.push(default_value.to_vec());
        }

        Ok(true)
    })
}

/// DBGetStr：字段必须存在；没有有效当前记录时返回空字符串。
pub(crate) fn db_get_str(field: &[u8]) -> Result<Vec<u8>, &'static str> {
    DB.with(|d| {
        let d = d.borrow();
        let active = d.active.as_ref().ok_or("no active table")?;
        let table = d.tables.get(active).ok_or("no active table")?;

        let col = table
            .header
            .iter()
            .position(|name| name.as_slice() == field)
            .ok_or("field not found")?;

        let Some(row_index) = table
            .rec_no
            .checked_sub(REC_NO_BASE)
            .and_then(|n| usize::try_from(n).ok())
        else {
            return Ok(Vec::new());
        };

        Ok(table
            .rows
            .get(row_index)
            .and_then(|row| row.get(col))
            .cloned()
            .unwrap_or_default())
    })
}

/// DBSet*：四种设置函数共用同一写入语义，不按函数名转换字段值。
pub(crate) fn db_set_field(field: &[u8], value: &[u8]) -> Result<(), &'static str> {
    DB.with(|d| {
        let mut d = d.borrow_mut();
        let active = d.active.clone().ok_or("no active table")?;
        let table = d.tables.get_mut(&active).ok_or("no active table")?;

        let col = table
            .header
            .iter()
            .position(|name| name.as_slice() == field)
            .ok_or("field not found")?;

        let row_index = table
            .rec_no
            .checked_sub(REC_NO_BASE)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("no current record")?;

        let row = table.rows.get_mut(row_index).ok_or("no current record")?;
        let cell = row.get_mut(col).ok_or("no current record")?;
        *cell = value.to_vec();
        Ok(())
    })
}

/// DBInsert 的参数值。保持递归结构，以复现 CrySirror Value::coerce/as_str。
#[derive(Debug, Clone)]
pub(crate) enum DbValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(Vec<u8>),
    Array(Vec<DbValue>),
}

impl DbValue {
    fn truthy(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(v) => *v,
            Self::Int(v) => *v != 0,
            Self::Float(v) => *v != 0.0,
            Self::String(bytes) => {
                let s = encoding_rs::SHIFT_JIS.decode_without_bom_handling(bytes).0;
                let s = s.trim();
                !s.is_empty() && s != "0" && !s.eq_ignore_ascii_case("false")
            }
            Self::Array(v) => !v.is_empty(),
        }
    }

    fn as_int(&self) -> i32 {
        match self {
            Self::Int(v) => *v as i32,
            Self::Float(v) => v.trunc() as i32,
            Self::Bool(v) => i32::from(*v),
            Self::String(bytes) => {
                let s = encoding_rs::SHIFT_JIS.decode_without_bom_handling(bytes).0;
                let s = s.trim();

                if s.eq_ignore_ascii_case("true") {
                    return 1;
                }

                if let Some(hex) = s.strip_prefix('$') {
                    return i64::from_str_radix(hex, 16).map(|v| v as i32).unwrap_or(0);
                }

                s.parse::<i64>()
                    .map(|v| v as i32)
                    .or_else(|_| s.parse::<f64>().map(|v| v.trunc() as i32))
                    .unwrap_or(0)
            }
            Self::Array(v) => v.first().map_or(0, Self::as_int),
            Self::Null => 0,
        }
    }

    fn as_float(&self) -> f64 {
        match self {
            Self::Float(v) => *v,
            Self::String(bytes) => {
                let s = encoding_rs::SHIFT_JIS.decode_without_bom_handling(bytes).0;
                s.trim()
                    .parse::<f64>()
                    .unwrap_or_else(|_| f64::from(self.as_int()))
            }
            _ => f64::from(self.as_int()),
        }
    }

    fn float_string(v: f64) -> Vec<u8> {
        if v.fract() == 0.0 && v.abs() < 1e15 {
            format!("{}", v as i64).into_bytes()
        } else {
            v.to_string().into_bytes()
        }
    }

    fn as_string_bytes(&self) -> Vec<u8> {
        match self {
            Self::Null => Vec::new(),
            Self::Bool(true) => b"TRUE".to_vec(),
            Self::Bool(false) => b"FALSE".to_vec(),
            Self::Int(v) => v.to_string().into_bytes(),
            Self::Float(v) => Self::float_string(*v),
            Self::String(v) => v.clone(),
            Self::Array(values) => {
                let mut out = Vec::new();
                for (i, value) in values.iter().enumerate() {
                    if i > 0 {
                        out.extend_from_slice(b"\r\n");
                    }
                    out.extend_from_slice(&value.as_string_bytes());
                }
                out
            }
        }
    }

    fn as_array_values(&self) -> Vec<DbValue> {
        match self {
            Self::Array(values) => values.clone(),
            Self::String(bytes) if bytes.is_empty() => Vec::new(),
            _ => vec![self.clone()],
        }
    }

    fn coerce_to(&self, ty: DbFieldType) -> Vec<u8> {
        match ty {
            DbFieldType::Int => self.as_int().to_string().into_bytes(),
            DbFieldType::Float => Self::float_string(self.as_float()),
            DbFieldType::Flag => {
                if self.truthy() {
                    b"TRUE".to_vec()
                } else {
                    b"FALSE".to_vec()
                }
            }
            DbFieldType::Str => self.as_string_bytes(),
        }
    }
}

fn db_cell_string(bytes: &[u8]) -> String {
    encoding_rs::SHIFT_JIS
        .decode_without_bom_handling(bytes)
        .0
        .into_owned()
}

fn db_matching_rows(table: &Table, args: &[DbValue]) -> Result<Vec<usize>, &'static str> {
    if args.is_empty() {
        return Ok((0..table.rows.len()).collect());
    }

    let names = args[0].as_array_values();
    let values = args
        .get(1)
        .ok_or("missing record criterion")?
        .as_array_values();

    if names.len() != values.len() {
        return Err("record criteria have different lengths");
    }

    let nocase = args.get(2).is_some_and(DbValue::truthy);
    let partial = args.get(3).is_some_and(DbValue::truthy);

    let mut criteria = Vec::with_capacity(names.len());
    for (name, value) in names.iter().zip(values.iter()) {
        let field_name = name.as_string_bytes();
        let field = table
            .header
            .iter()
            .position(|candidate| candidate == &field_name)
            .ok_or("field not found")?;

        let mut expected = db_cell_string(&value.as_string_bytes());
        if nocase {
            expected = expected.to_lowercase();
        }
        criteria.push((field, expected));
    }

    Ok(table
        .rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| {
            let matches = criteria.iter().all(|(field, expected)| {
                let cell = row.get(*field).map(Vec::as_slice).unwrap_or_default();
                let mut actual = db_cell_string(cell);
                if nocase {
                    actual = actual.to_lowercase();
                }
                if partial {
                    actual.starts_with(expected)
                } else {
                    actual == *expected
                }
            });
            matches.then_some(index)
        })
        .collect())
}

/// DBDirectGet：按指定表和查询条件读取首条匹配记录，不修改 active table/cursor。
pub(crate) fn db_direct_get(function: u8, args: &[DbValue]) -> Result<DbValue, &'static str> {
    DB.with(|d| {
        let d = d.borrow();

        // CrySirror direct_cell：表不存在时立即返回 None，不检查结果字段参数。
        let cell = if let Some(name) = args.first() {
            let table_name = name.as_string_bytes();
            if let Some(table) = d.tables.get(&table_name) {
                let rows = db_matching_rows(table, &args[1..])?;

                // 即使没有匹配记录，也必须解析结果字段并验证字段存在。
                let field_name = args.get(5).ok_or("missing result field")?.as_string_bytes();

                let field = table
                    .header
                    .iter()
                    .position(|candidate| candidate == &field_name)
                    .ok_or("field not found")?;

                rows.first()
                    .and_then(|row_index| table.rows.get(*row_index))
                    .and_then(|row| row.get(field))
                    .cloned()
            } else {
                None
            }
        } else {
            None
        };

        // 未匹配 / 表不存在时使用 args[6]，否则默认为空字符串。
        let value = cell
            .map(DbValue::String)
            .or_else(|| args.get(6).cloned())
            .unwrap_or_else(|| DbValue::String(Vec::new()));

        Ok(match function {
            0x6C => DbValue::Int(i64::from(value.as_int())),
            0x6E => DbValue::Float(value.as_float()),
            0x70 => DbValue::Bool(value.truthy()),
            0x72 => DbValue::String(value.as_string_bytes()),
            _ => return Err("invalid DBDirectGet function"),
        })
    })
}

/// DBDirectSet：按指定表和查询条件写入首条匹配记录，不修改 active table/cursor。
pub(crate) fn db_direct_set(function: u8, args: &[DbValue]) -> Result<bool, &'static str> {
    DB.with(|d| {
        let mut d = d.borrow_mut();

        // 表不存在时直接 false；不检查结果字段或新值参数。
        let Some(name) = args.first() else {
            return Ok(false);
        };
        let table_name = name.as_string_bytes();
        let Some(table) = d.tables.get_mut(&table_name) else {
            return Ok(false);
        };

        let rows = db_matching_rows(table, &args[1..])?;

        // direct_cell 在 matching_rows 之后解析结果字段，即使没有匹配行也会验证。
        let field_name = args.get(5).ok_or("missing result field")?.as_string_bytes();

        let field = table
            .header
            .iter()
            .position(|candidate| candidate == &field_name)
            .ok_or("field not found")?;

        // 无匹配记录时 false，且不会要求 args[6]。
        let Some(row_index) = rows.first().copied() else {
            return Ok(false);
        };

        let value = args.get(6).ok_or("missing new field value")?;

        let encoded = match function {
            0x6D => DbValue::Int(i64::from(value.as_int())).as_string_bytes(),
            0x6F => DbValue::Float(value.as_float()).as_string_bytes(),
            0x71 => DbValue::Bool(value.truthy()).as_string_bytes(),
            0x73 => value.as_string_bytes(),
            _ => return Err("invalid DBDirectSet function"),
        };

        let cell = table
            .rows
            .get_mut(row_index)
            .and_then(|row| row.get_mut(field))
            .ok_or("field not found")?;

        *cell = encoded;
        Ok(true)
    })
}

/// DBLocate：首条匹配记录成为当前记录；未匹配时不改变游标。
pub(crate) fn db_locate(args: &[DbValue]) -> Result<bool, &'static str> {
    DB.with(|d| {
        let mut d = d.borrow_mut();
        let active = d.active.clone().ok_or("no active table")?;
        let table = d.tables.get_mut(&active).ok_or("no active table")?;
        let matches = db_matching_rows(table, args)?;

        if let Some(index) = matches.first().copied() {
            table.rec_no = index as i64 + REC_NO_BASE;
            Ok(true)
        } else {
            Ok(false)
        }
    })
}

fn db_sort_int(bytes: &[u8]) -> Option<i32> {
    let s = db_cell_string(bytes);
    let s = s.trim();

    if let Some(hex) = s.strip_prefix('$') {
        return i64::from_str_radix(hex, 16).ok().map(|v| v as i32);
    }

    s.parse::<i64>()
        .ok()
        .map(|v| v as i32)
        .or_else(|| s.parse::<f64>().ok().map(|v| v.trunc() as i32))
}

/// DBSort：按字段声明类型稳定排序，不改变当前记录号。
pub(crate) fn db_sort(args: &[DbValue]) -> Result<bool, &'static str> {
    let names = args.first().ok_or("missing sort key")?.as_array_values();
    let reverse = args
        .get(1)
        .map(DbValue::as_array_values)
        .unwrap_or_default();

    DB.with(|d| {
        let mut d = d.borrow_mut();
        let active = d.active.clone().ok_or("no active table")?;
        let table = d.tables.get_mut(&active).ok_or("no active table")?;

        let mut keys = Vec::with_capacity(names.len());
        for (index, name) in names.iter().enumerate() {
            let field_name = name.as_string_bytes();
            let field = table
                .header
                .iter()
                .position(|candidate| candidate == &field_name)
                .ok_or("field not found")?;
            let ty = table
                .field_types
                .get(field)
                .copied()
                .unwrap_or(DbFieldType::Str);
            let descending = reverse.get(index).is_some_and(DbValue::truthy);
            keys.push((field, ty, descending));
        }

        table.rows.sort_by(|left, right| {
            for (field, ty, descending) in &keys {
                let a = left.get(*field).map(Vec::as_slice).unwrap_or_default();
                let b = right.get(*field).map(Vec::as_slice).unwrap_or_default();

                let ordering = match ty {
                    DbFieldType::Int => db_sort_int(a).cmp(&db_sort_int(b)),
                    DbFieldType::Float => {
                        let x = db_cell_string(a).trim().parse::<f64>().unwrap_or_default();
                        let y = db_cell_string(b).trim().parse::<f64>().unwrap_or_default();
                        x.total_cmp(&y)
                    }
                    DbFieldType::Flag => DbValue::String(a.to_vec())
                        .truthy()
                        .cmp(&DbValue::String(b.to_vec()).truthy()),
                    DbFieldType::Str => {
                        let x = encoding_rs::SHIFT_JIS
                            .encode(&db_cell_string(a))
                            .0
                            .into_owned();
                        let y = encoding_rs::SHIFT_JIS
                            .encode(&db_cell_string(b))
                            .0
                            .into_owned();
                        x.cmp(&y)
                    }
                };

                if !ordering.is_eq() {
                    return if *descending {
                        ordering.reverse()
                    } else {
                        ordering
                    };
                }
            }
            std::cmp::Ordering::Equal
        });

        Ok(true)
    })
}

/// DBCopyTable / DBInsertTable / DBCopy。
/// function: 0x74 / 0x76 / 0x77；criteria 是原始参数中除表名外的部分。
pub(crate) fn db_copy_table(
    function: u8,
    named_table: &[u8],
    criteria: &[DbValue],
) -> Result<bool, &'static str> {
    if !matches!(function, 0x74 | 0x76 | 0x77) {
        return Err("unknown DB copy function");
    }

    DB.with(|d| {
        let mut d = d.borrow_mut();
        let Some(active) = d.active.clone() else {
            return Ok(false);
        };
        if !d.tables.contains_key(named_table) {
            return Ok(false);
        }

        let (source_name, destination_name) = match function {
            0x76 => (named_table.to_vec(), active),
            _ => (active, named_table.to_vec()),
        };

        // 先克隆源表快照，允许源表和目标表是同一张表。
        let Some(source) = d.tables.get(&source_name).cloned() else {
            return Ok(false);
        };

        let selected = if function == 0x77 {
            let Some(index) = source
                .rec_no
                .checked_sub(REC_NO_BASE)
                .and_then(|n| usize::try_from(n).ok())
                .filter(|index| *index < source.rows.len())
            else {
                return Ok(false);
            };
            vec![index]
        } else {
            db_matching_rows(&source, criteria)?
        };

        let rows: Vec<Vec<Vec<u8>>> = selected
            .iter()
            .map(|index| source.rows[*index].clone())
            .collect();

        let destination = d
            .tables
            .get_mut(&destination_name)
            .ok_or("destination table not found")?;

        if function == 0x74 {
            destination.header = source.header;
            destination.field_types = source.field_types;
            destination.field_sizes = source.field_sizes;
            destination.rows = rows;
            destination.rec_no = if destination.rows.is_empty() {
                -1
            } else {
                REC_NO_BASE
            };
            return Ok(true);
        }

        if destination.header.is_empty() {
            destination.header = source.header.clone();
            destination.field_types = source.field_types.clone();
            destination.field_sizes = source.field_sizes.clone();
        }

        if destination.header != source.header {
            return Ok(false);
        }

        destination.rows.extend(rows);
        if destination.rec_no < REC_NO_BASE && !destination.rows.is_empty() {
            destination.rec_no = REC_NO_BASE;
        }

        Ok(true)
    })
}

/// DBInsert：按字段类型 coercion 后追加一条记录。
pub(crate) fn db_insert(values: &[DbValue]) -> Result<bool, &'static str> {
    DB.with(|d| {
        let mut d = d.borrow_mut();
        let active = d.active.clone().ok_or("no active table")?;
        let table = d.tables.get_mut(&active).ok_or("no active table")?;

        let row = (0..table.header.len())
            .map(|i| {
                let ty = table
                    .field_types
                    .get(i)
                    .copied()
                    .unwrap_or(DbFieldType::Str);

                match values.get(i) {
                    Some(value) => value.coerce_to(ty),
                    None => match ty {
                        DbFieldType::Int | DbFieldType::Float => b"0".to_vec(),
                        DbFieldType::Flag => b"FALSE".to_vec(),
                        DbFieldType::Str => Vec::new(),
                    },
                }
            })
            .collect();

        table.rows.push(row);
        table.rec_no = table.rows.len() as i64 - 1;
        Ok(true)
    })
}

/// DBDelete：删除当前记录；删除后游标尽量保持原索引。
pub(crate) fn db_delete() -> Result<bool, &'static str> {
    DB.with(|d| {
        let mut d = d.borrow_mut();
        let active = d.active.clone().ok_or("no active table")?;
        let table = d.tables.get_mut(&active).ok_or("no active table")?;

        let row = usize::try_from(table.rec_no)
            .ok()
            .filter(|&r| r < table.rows.len())
            .ok_or("no current record")?;

        table.rows.remove(row);

        if table.rec_no as usize >= table.rows.len() {
            table.rec_no = table.rows.len() as i64 - 1;
        }

        Ok(true)
    })
}

/// (字段数, 记录数)，主要给测试用。
pub fn table_shape(name: &[u8]) -> Option<(usize, usize)> {
    DB.with(|d| {
        d.borrow()
            .tables
            .get(name)
            .map(|t| (t.field_count(), t.record_count()))
    })
}

/// DBGetTableCount：返回当前存在的表数量。
pub fn table_count() -> usize {
    DB.with(|d| d.borrow().tables.len())
}

/// DBGetTable：按创建顺序取得表名和 Status 标志。
/// index 从 0 开始；负数或越界返回 None。
pub fn table_at(index: i64) -> Option<(Vec<u8>, bool)> {
    let index = usize::try_from(index).ok()?;

    DB.with(|d| {
        let d = d.borrow();
        let name = d.table_order.get(index)?;
        let table = d.tables.get(name)?;
        Some((name.clone(), table.status))
    })
}

/// DBGetActive：返回当前活动表名。
pub fn active_table_name() -> Option<Vec<u8>> {
    DB.with(|d| d.borrow().active.clone())
}

/// DBRecordCount：指定表或活动表的记录数；表不存在返回 -1。
pub fn db_record_count(name: Option<&[u8]>) -> i64 {
    DB.with(|d| {
        let d = d.borrow();
        let key = name.or(d.active.as_deref());
        key.and_then(|key| d.tables.get(key))
            .and_then(|table| i64::try_from(table.record_count()).ok())
            .unwrap_or(-1)
    })
}

/// DBGetRecNo：指定表或活动表的当前记录号；表不存在返回 -1。
pub fn db_get_rec_no(name: Option<&[u8]>) -> i64 {
    DB.with(|d| {
        let d = d.borrow();
        let key = name.or(d.active.as_deref());
        key.and_then(|key| d.tables.get(key))
            .map(|table| table.rec_no)
            .unwrap_or(-1)
    })
}

/// DBFindFirst/Last/Next/Prior。无活动表是数据库错误；越界只返回 false，
/// 并且绝不修改原记录号。
pub fn db_find_record(function: u8) -> Result<bool, &'static str> {
    DB.with(|d| {
        let mut d = d.borrow_mut();
        let name = d.active.clone().ok_or("DBFind requires an active table")?;
        let table = d
            .tables
            .get_mut(&name)
            .ok_or("active database table does not exist")?;

        let target = match function {
            0x66 => REC_NO_BASE,
            0x67 => i64::try_from(table.record_count())
                .ok()
                .and_then(|count| count.checked_sub(1))
                .and_then(|last| last.checked_add(REC_NO_BASE))
                .unwrap_or(-1),
            0x68 => match table.rec_no.checked_add(1) {
                Some(value) => value,
                None => return Ok(false),
            },
            0x69 => match table.rec_no.checked_sub(1) {
                Some(value) => value,
                None => return Ok(false),
            },
            _ => return Err("unknown DBFind function"),
        };

        let row = target
            .checked_sub(REC_NO_BASE)
            .and_then(|value| usize::try_from(value).ok());

        if row.is_some_and(|index| index < table.record_count()) {
            table.rec_no = target;
            Ok(true)
        } else {
            Ok(false)
        }
    })
}

/// DBClearTable：清除所有表和活动表，不影响宿主注入文件。
pub fn db_clear_table() {
    DB.with(|d| {
        let mut d = d.borrow_mut();
        d.tables.clear();
        d.table_order.clear();
        d.active = None;
    });
}

/// DBClearRecord：清空指定表或活动表的记录，保留字段结构。
pub fn db_clear_record(name: Option<&[u8]>) -> bool {
    DB.with(|d| {
        let mut d = d.borrow_mut();
        let key = name.or(d.active.as_deref()).map(ToOwned::to_owned);
        let Some(key) = key else {
            return false;
        };
        let Some(table) = d.tables.get_mut(&key) else {
            return false;
        };
        table.rows.clear();
        table.rec_no = -1;
        true
    })
}

/// 开关 DB 调用轨迹采集（仅测试/诊断用）。
pub fn set_trace(on: bool) {
    DB.with(|d| {
        d.borrow_mut().trace_enabled = on;
    });
}

/// 取走已记录的 DBLoadTsvFile / DBSetRecNo 调用样本。
pub fn drain_trace() -> DbTrace {
    DB.with(|d| {
        let mut d = d.borrow_mut();
        DbTrace {
            get_int_calls: std::mem::take(&mut d.get_int_log),
            load_tsv_calls: std::mem::take(&mut d.load_tsv_log),
            set_rec_no_calls: std::mem::take(&mut d.set_rec_no_log),
        }
    })
}

/// 捕获 DB 表、枚举顺序和当前活动表。
pub fn snapshot_runtime_state() -> RuntimeDbSnapshot {
    DB.with(|d| {
        let d = d.borrow();
        RuntimeDbSnapshot {
            tables: d.tables.clone(),
            table_order: d.table_order.clone(),
            active: d.active.clone(),
        }
    })
}

/// 恢复 DB 表状态，但保留宿主注入文件、存档标题及显示模式。
pub fn restore_runtime_state(snapshot: RuntimeDbSnapshot) {
    DB.with(|d| {
        let mut d = d.borrow_mut();
        d.tables = snapshot.tables;
        d.table_order = snapshot.table_order;
        d.active = snapshot.active;
    });
}

/// 清空所有表（保留已注入的文件）。
pub fn reset_tables() {
    DB.with(|d| {
        let mut d = d.borrow_mut();
        d.tables.clear();
        d.table_order.clear();
        d.active = None;
        d.load_tsv_log.clear();
        d.set_rec_no_log.clear();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &[u8] = b"0 int\t1 int\r\n 1\t 2\t\r\n 3\t 4\t\r\n";

    #[test]
    fn list_save_captions_is_sorted_and_keeps_empty_caption_slots() {
        clear_save_captions();
        set_save_caption(12, b"twelve");
        set_save_caption(2, b"two");
        set_save_caption(7, b"");

        assert_eq!(
            list_save_captions(),
            vec![
                (2, b"two".to_vec()),
                (7, Vec::new()),
                (12, b"twelve".to_vec()),
            ]
        );
    }

    #[test]
    fn load_and_get_int_with_case_insensitive_path() {
        add_file(b"dir\\File.TXT", SAMPLE);
        delete_table(b"T");
        create_table(b"T");
        assert!(load_tsv(b"DIR/file.txt"));
        assert!(set_active(b"T"));
        assert_eq!(table_shape(b"T"), Some((2, 2)));
        assert!(set_rec_no(1));
        assert_eq!(get_int(b"0"), 3);
        assert_eq!(get_int(b"1"), 4);
        assert_eq!(get_int(b"2"), 0);
        assert_eq!(get_int(b"-1"), 0);
        assert!(!set_rec_no(9));
        assert_eq!(get_int(b"0"), 3);
    }

    #[test]
    fn get_float_reads_trimmed_numeric_cells_and_defaults_to_zero() {
        reset_tables();
        add_file(
            b"float_values.tsv",
            b"integer int\tdecimal float\texponent float\tbad_float float\tnan float\tinf float\r\n12\t 2.5 \t1e3\tnope\tNaN\tinf\r\n",
        );
        create_table(b"FLOATS");
        assert!(load_tsv(b"float_values.tsv"));
        assert!(set_active(b"FLOATS"));
        assert!(set_rec_no(0));

        assert_eq!(get_float(b"integer"), 12.0);
        assert_eq!(get_float(b"decimal"), 2.5);
        assert_eq!(get_float(b"exponent"), 1000.0);
        assert_eq!(get_float(b"bad_float"), 0.0);
        assert!(get_float(b"nan").is_nan());
        assert_eq!(get_float(b"inf"), f64::INFINITY);
        assert_eq!(get_float(b"missing"), 0.0);

        reset_tables();
        assert_eq!(get_float(b"decimal"), 0.0);
    }

    #[test]
    fn deleting_active_table_clears_active_but_preserves_other_tables() {
        reset_tables();

        create_table_with_status(b"A", false);
        create_table_with_status(b"B", true);
        assert!(set_active(b"A"));

        assert!(delete_active_table());
        assert_eq!(table_count(), 1);
        assert_eq!(table_at(0), Some((b"B".to_vec(), true)));

        // 删除活动表后不应继续操作已删除的表。
        assert!(!set_rec_no(0));

        // 删除非活动表不应影响当前活动表。
        assert!(set_active(b"B"));
        create_table_with_status(b"C", false);
        assert!(set_active(b"B"));
        assert!(delete_table(b"C"));
        assert!(!set_rec_no(0)); // B 还没有记录，但仍是活动表。
        reset_tables();
    }

    #[test]
    fn missing_file_and_missing_table_are_quiet() {
        assert!(!delete_table(b"nope"));
        assert!(!set_active(b"nope"));
        assert_eq!(get_int(b"0"), 0);
        create_table(b"X");
        assert!(!load_tsv(b"a/b.txt"));
        assert_eq!(drain_missing_files(), vec![b"a/b.txt".to_vec()]);
        assert!(drain_missing_files().is_empty());
    }

    #[test]
    fn normalize_keeps_cp932_trail_backslash() {
        // 0x95 0x5C 是 "表"，尾字节 0x5C 不能被当成分隔符
        assert_eq!(
            normalize_path(&[0x95, 0x5C, b'\\', b'A']),
            vec![0x95, 0x5C, b'/', b'a']
        );
    }
}

#[cfg(test)]
mod trace_tests {
    use super::*;

    #[test]
    fn get_int_is_traced_only_when_enabled() {
        add_file(b"t.txt", b"0 int\t1 int\r\n 5\t 6\t\r\n");
        create_table(b"T");
        assert!(load_tsv(b"t.txt"));
        set_rec_no(0);
        set_trace(true);
        let _ = drain_trace();
        assert_eq!(get_int(b"1"), 6);
        set_trace(false);
        assert_eq!(get_int(b"0"), 5);
        let tr = drain_trace();
        assert_eq!(tr.get_int_calls, vec![(b"T".to_vec(), 0, 1, 6)]);
    }
}

#[cfg(test)]
mod blank_line_tests {
    use super::*;

    #[test]
    fn crlf_last_column_does_not_retain_carriage_return() {
        let (header, _, _, rows) = parse_tsv(b"id\tname\r\n1\tAlice\r\n");

        assert_eq!(header, vec![b"id".to_vec(), b"name".to_vec()]);
        assert_eq!(rows, vec![vec![b"1".to_vec(), b"Alice".to_vec()]]);
        assert!(!rows[0][1].contains(&b'\r'));
    }

    #[test]
    fn lf_input_remains_unchanged() {
        let (header, _, _, rows) = parse_tsv(b"id\tname\n1\tAlice\n");

        assert_eq!(header, vec![b"id".to_vec(), b"name".to_vec()]);
        assert_eq!(rows, vec![vec![b"1".to_vec(), b"Alice".to_vec()]]);
    }

    #[test]
    fn whitespace_only_line_is_a_record_but_empty_line_is_ignored() {
        let (_, _, _, rows) = parse_tsv(b"id int\tname\n1\tAlice\n\n \n2\tBob");

        assert_eq!(
            rows,
            vec![
                vec![b"1".to_vec(), b"Alice".to_vec()],
                vec![b"2".to_vec(), b"Bob".to_vec()],
            ],
        );
    }

    #[test]
    fn short_rows_are_padded_and_extra_columns_are_preserved() {
        let (_, _, _, rows) = parse_tsv(b"a\tb\n1\n2\t3\t4");

        assert_eq!(
            rows,
            vec![
                vec![b"1".to_vec(), Vec::new()],
                vec![b"2".to_vec(), b"3".to_vec(), b"4".to_vec()],
            ],
        );
    }

    #[test]
    fn lone_carriage_return_without_lf_is_preserved() {
        let (_, _, _, rows) = parse_tsv(b"id\nvalue\r");
        assert_eq!(rows, vec![vec![b"value\r".to_vec()]]);
    }

    #[test]
    fn empty_input_matches_upstream_empty_header_behavior() {
        let (header, types, sizes, rows) = parse_tsv(b"");
        assert_eq!(header, vec![Vec::<u8>::new()]);
        assert_eq!(types, vec![DbFieldType::Str]);
        assert_eq!(sizes, vec![80]);
        assert!(rows.is_empty());
    }

    #[test]
    fn header_types_and_sizes_match_upstream_rules() {
        let (header, types, sizes, _) =
            parse_tsv(b"id int 12\tprice float 24\tactive bool\tname cha 600\n");

        assert_eq!(
            header,
            vec![
                b"id".to_vec(),
                b"price".to_vec(),
                b"active".to_vec(),
                b"name".to_vec(),
            ],
        );
        assert_eq!(
            types,
            vec![
                DbFieldType::Int,
                DbFieldType::Float,
                DbFieldType::Flag,
                DbFieldType::Str,
            ],
        );
        assert_eq!(sizes, vec![12, 24, 80, 600]);
    }

    #[test]
    fn load_tsv_persists_field_metadata() {
        reset_tables();
        add_file(b"metadata.tsv", b"id int 12\tname cha 600\n1\tAlice\n");
        create_table(b"metadata_table");
        assert!(load_tsv(b"metadata.tsv"));

        DB.with(|db| {
            let db = db.borrow();
            let table = db.tables.get(b"metadata_table".as_slice()).unwrap();
            assert_eq!(table.field_type(0), Some(DbFieldType::Int));
            assert_eq!(table.field_type(1), Some(DbFieldType::Str));
            assert_eq!(table.field_size(0), Some(12));
            assert_eq!(table.field_size(1), Some(600));
        });

        reset_tables();
    }
}

#[cfg(test)]
mod enumeration_tests {
    use super::*;

    #[test]
    fn table_enumeration_preserves_creation_order_and_status() {
        reset_tables();

        create_table_with_status(b"ordinary", false);
        create_table_with_status(b"persistent", true);
        create_table_with_status(b"third", false);

        assert_eq!(table_count(), 3);
        assert_eq!(table_at(0), Some((b"ordinary".to_vec(), false)),);
        assert_eq!(table_at(1), Some((b"persistent".to_vec(), true)),);
        assert_eq!(table_at(2), Some((b"third".to_vec(), false)),);

        assert_eq!(table_at(-1), None);
        assert_eq!(table_at(3), None);
    }

    #[test]
    fn deleting_table_removes_its_enumeration_entry() {
        reset_tables();

        create_table_with_status(b"A", false);
        create_table_with_status(b"B", true);
        create_table_with_status(b"C", false);

        assert!(delete_table(b"B"));
        assert_eq!(table_count(), 2);
        assert_eq!(table_at(0), Some((b"A".to_vec(), false)));
        assert_eq!(table_at(1), Some((b"C".to_vec(), false)));
        assert_eq!(table_at(2), None);

        create_table_with_status(b"D", true);
        assert_eq!(table_at(2), Some((b"D".to_vec(), true)));
    }

    #[test]
    fn recreating_table_updates_status_without_duplicate_entry() {
        reset_tables();

        create_table_with_status(b"A", false);
        create_table_with_status(b"B", false);
        create_table_with_status(b"A", true);

        assert_eq!(table_count(), 2);
        assert_eq!(table_at(0), Some((b"B".to_vec(), false)));
        assert_eq!(table_at(1), Some((b"A".to_vec(), true)));
    }
}

/// 宿主注入某个存档槽的标题（GetSaveCaption 读取）。没有注入 = 该槽没有存档。
pub fn set_save_caption(slot: i64, caption: &[u8]) {
    DB.with(|d| {
        d.borrow_mut().save_captions.insert(slot, caption.to_vec());
    });
}

pub fn get_save_caption(slot: i64) -> Option<Vec<u8>> {
    DB.with(|d| d.borrow().save_captions.get(&slot).cloned())
}

/// 列出当前 VM 已登记的存档槽及标题，按槽位号升序返回。
/// GameSave 成功时即使标题为空也会登记一个键，因此这里的键集合等价于可列出的槽位集合。
pub fn list_save_captions() -> Vec<(i64, Vec<u8>)> {
    DB.with(|d| {
        let d = d.borrow();
        let mut slots: Vec<(i64, Vec<u8>)> = d
            .save_captions
            .iter()
            .map(|(&slot, caption)| (slot, caption.clone()))
            .collect();
        slots.sort_unstable_by_key(|(slot, _)| *slot);
        slots
    })
}

/// 新建 VM 时清空旧 VM 的内存存档目录；本地 GameSave 槽位目前不跨 Runtime 持久化。
pub fn clear_save_captions() {
    DB.with(|d| d.borrow_mut().save_captions.clear());
}

/// 宿主注入显示模式表：每项 (宽, 高, 位深, 刷新率)。GetDisplayMode 按下标读取；没注入则为空表。
pub fn set_display_modes(modes: &[(i64, i64, i64, i64)]) {
    DB.with(|d| d.borrow_mut().display_modes = modes.to_vec());
}

/// 宿主注入图片尺寸表：每项 (资源路径, 单帧宽, 单帧高)。VM 没有图像解码，对象的 PR_WIDTH/PR_HEIGHT
/// （属性 5/6，如 0116 用它居中メッセージボックス土台）只能由宿主提供。
pub fn set_image_sizes(sizes: &[(Vec<u8>, i64, i64)]) {
    DB.with(|d| {
        let mut d = d.borrow_mut();
        d.image_sizes.clear();
        for (p, w, h) in sizes {
            d.image_sizes.insert(normalize_path(p), (*w, *h));
        }
    });
}

/// 按对象的 PR_SOURCE 查图片尺寸：先精确匹配，再按路径尾部（以 '/' 分隔）匹配，
/// 因为脚本里的来源路径可能缺少最前面的目录。
pub fn get_image_size(source: &[u8]) -> Option<(i64, i64)> {
    let key = normalize_path(source);
    DB.with(|d| {
        let d = d.borrow();
        if let Some(v) = d.image_sizes.get(&key) {
            return Some(*v);
        }
        let ends = |long: &[u8], short: &[u8]| {
            long.len() > short.len()
                && long.ends_with(short)
                && long[long.len() - short.len() - 1] == b'/'
        };
        d.image_sizes
            .iter()
            .find(|(k, _)| ends(k, &key) || ends(&key, k))
            .map(|(_, v)| *v)
    })
}

pub fn get_display_mode(index: i64) -> Option<(i64, i64, i64, i64)> {
    let i = usize::try_from(index).ok()?;
    DB.with(|d| d.borrow().display_modes.get(i).copied())
}

#[cfg(test)]
mod runtime_snapshot_tests {
    use super::*;

    #[test]
    fn runtime_snapshot_restores_table_rows_record_number_and_active_table() {
        reset_tables();
        add_file(b"snapshot-db.tsv", b"value int\r\n10\r\n20\r\n");
        create_table_with_status(b"snapshot_table", true);
        assert!(load_tsv(b"snapshot-db.tsv"));
        assert!(set_rec_no(0));
        let snapshot = snapshot_runtime_state();

        assert!(set_rec_no(1));
        assert_eq!(get_int(b"value"), 20);

        restore_runtime_state(snapshot);
        assert_eq!(table_at(0), Some((b"snapshot_table".to_vec(), true)));
        assert_eq!(get_int(b"value"), 10);
        reset_tables();
    }
}

#[cfg(test)]
mod crysirror_db_get_int_parse_tests {
    use super::{parse_int, parse_int_trace};

    #[test]
    fn db_get_int_matches_crysirror_integer_and_hex_semantics() {
        let cases: &[(&[u8], i64)] = &[
            (b"42", 42),
            (b" 42 ", 42),
            (b"-42", -42),
            (b"$FF", 255),
            (b"$ffffffff", -1),
            (b"$100000000", 0),
            (b"2147483647", 2147483647),
            (b"2147483648", -2147483648),
            (b"-2147483649", 2147483647),
            (b"12.8", 12),
            (b"-12.8", -12),
            (b"0", 0),
            (b"", 0),
            (b"   ", 0),
            (b"invalid", 0),
            (b"$GG", 0),
            (b"$", 0),
        ];

        for (input, expected) in cases {
            assert_eq!(
                parse_int(input),
                *expected,
                "DBGetInt parse mismatch for {:?}",
                String::from_utf8_lossy(input),
            );
        }
    }

    #[test]
    fn db_get_int_trace_parser_preserves_legacy_numeric_behavior() {
        assert_eq!(parse_int_trace(b"$FF"), 0);
        assert_eq!(parse_int_trace(b"2147483648"), 2147483648);
        assert_eq!(parse_int_trace(b"12.8"), 12);
        assert_eq!(parse_int_trace(b"-12.8"), -12);
    }
}

#[cfg(test)]
mod db_batch1_memory_tests {
    use super::*;

    #[test]
    fn active_count_and_rec_no_queries_match_db_semantics() {
        reset_tables();
        assert_eq!(active_table_name(), None);
        assert_eq!(db_record_count(None), -1);
        assert_eq!(db_get_rec_no(None), -1);

        create_table(b"one");
        add_file(b"batch1.tsv", b"id int\r\n10\r\n20\r\n");
        assert!(load_tsv(b"batch1.tsv"));
        assert_eq!(active_table_name(), Some(b"one".to_vec()));
        assert_eq!(db_record_count(None), 2);
        assert_eq!(db_record_count(Some(b"missing")), -1);
        assert_eq!(db_get_rec_no(None), 0);
        assert_eq!(db_get_rec_no(Some(b"missing")), -1);

        assert!(set_rec_no(1));
        assert_eq!(db_get_rec_no(None), 1);
        assert_eq!(db_get_rec_no(Some(b"one")), 1);
        reset_tables();
    }

    #[test]
    fn find_functions_move_cursor_and_preserve_it_on_failure() {
        reset_tables();
        create_table(b"find");
        add_file(b"find.tsv", b"id int\r\n10\r\n20\r\n");
        assert!(load_tsv(b"find.tsv"));

        assert_eq!(db_find_record(0x66), Ok(true));
        assert_eq!(db_get_rec_no(None), 0);

        assert_eq!(db_find_record(0x69), Ok(false));
        assert_eq!(db_get_rec_no(None), 0);

        assert_eq!(db_find_record(0x68), Ok(true));
        assert_eq!(db_get_rec_no(None), 1);

        assert_eq!(db_find_record(0x68), Ok(false));
        assert_eq!(db_get_rec_no(None), 1);

        assert_eq!(db_find_record(0x67), Ok(true));
        assert_eq!(db_get_rec_no(None), 1);

        assert_eq!(db_find_record(0x68), Ok(false));
        assert_eq!(db_get_rec_no(None), 1);

        assert_eq!(db_find_record(0x69), Ok(true));
        assert_eq!(db_get_rec_no(None), 0);

        reset_tables();
    }

    #[test]
    fn find_last_on_empty_table_fails_without_changing_cursor() {
        reset_tables();
        create_table(b"empty");
        assert_eq!(db_get_rec_no(None), -1);
        assert_eq!(db_find_record(0x67), Ok(false));
        assert_eq!(db_get_rec_no(None), -1);
        reset_tables();
    }

    #[test]
    fn find_requires_an_active_table() {
        reset_tables();
        assert_eq!(db_find_record(0x66), Err("DBFind requires an active table"));
        reset_tables();
    }

    #[test]
    fn clear_record_keeps_schema_and_table_but_resets_cursor() {
        reset_tables();
        create_table(b"clear_record");
        add_file(b"clear-record.tsv", b"id int\tname\r\n10\tAlice\r\n");
        assert!(load_tsv(b"clear-record.tsv"));
        assert!(set_rec_no(0));

        assert!(db_clear_record(None));
        assert_eq!(table_shape(b"clear_record"), Some((2, 0)));
        assert_eq!(db_get_rec_no(None), -1);
        assert_eq!(db_record_count(None), 0);

        assert!(!db_clear_record(Some(b"missing")));
        reset_tables();
    }

    #[test]
    fn clear_table_removes_all_tables_and_active_table_only() {
        reset_tables();
        add_file(b"keep-file.txt", b"host file");
        create_table(b"first");
        create_table(b"second");

        db_clear_table();

        assert_eq!(table_count(), 0);
        assert_eq!(active_table_name(), None);
        assert_eq!(db_record_count(None), -1);
        assert!(file_exists(b"keep-file.txt"));
        reset_tables();
    }
}

#[cfg(test)]
mod file_revision_tests {
    #[test]
    fn add_file_bumps_revision() {
        let before = super::file_revision();
        super::add_file(b"mem:rev_test.gal", b"x");
        assert_eq!(super::file_revision(), before + 1);
    }
}
