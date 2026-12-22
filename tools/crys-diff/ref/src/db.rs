// SPDX-License-Identifier: MPL-2.0
//! LiveMaker table functions (`DB*`, OpeFuncType 0x57..0x7C, 0x9F, 0xA0).
//!
//! Tables are text cells loaded from TSV files whose first line names the
//! fields (`name [type size]`, e.g. `内容 cha 600`): `int`, `float` and
//! `bool` select those types, anything else a string whose stored size is
//! the third token or 80 (0x10FF7D, `StrToIntDef(size, 80)`). One table is active and has
//! a record cursor. Signatures follow chart use in 102 Processing and
//! 死月妖花 (`DBDirectGetStr(table, keyField, key, ignoreCase, partial,
//! field, default)`, `DBGetTable(i, name, keep)`); cursor rules (FindFirst
//! = record 0, FindNext/FindPrior step while in range) are inferred.
use crate::expr::Func;
use crate::value::{Value, VarType};
use anyhow::{Context, Result, bail};

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Table {
    pub name: String,
    pub keep: bool,
    pub fields: Vec<String>,
    #[serde(default)]
    pub(crate) field_types: Vec<VarType>,
    /// Declared string field sizes (bytes without the terminator).
    #[serde(default)]
    pub(crate) field_sizes: Vec<u32>,
    pub rows: Vec<Vec<String>>,
    pub rec: i32,
}
impl Table {
    pub(crate) fn field_type(&self, i: usize) -> VarType {
        self.field_types.get(i).copied().unwrap_or(VarType::Str)
    }
    /// Declared string size of field `i` (80 when undeclared).
    pub(crate) fn field_size(&self, i: usize) -> u32 {
        self.field_sizes.get(i).copied().unwrap_or(80)
    }
    fn field(&self, name: &str) -> Result<usize> {
        self.fields.iter().position(|f| f == name).with_context(|| format!("table '{}' has no field '{name}'", self.name))
    }
    fn cell(&self, field: &str) -> Result<String> {
        let f = self.field(field)?;
        Ok(usize::try_from(self.rec).ok().and_then(|r| self.rows.get(r)).and_then(|row| row.get(f)).cloned().unwrap_or_default())
    }
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Db {
    pub tables: Vec<Table>,
    pub active: Option<usize>,
}

pub fn handles(f: Func) -> bool {
    use Func::*;
    matches!(
        f,
        DBCreateTable | DBSetActive | DBGetActive | DBAddField | DBSetRecNo | DBGetRecNo | DBInsert | DBDelete | DBGetInt | DBSetInt
            | DBGetFloat | DBSetFloat | DBGetBool | DBSetBool | DBGetStr | DBSetStr | DBRecordCount | DBFindFirst | DBFindLast
            | DBFindNext | DBFindPrior | DBSort | DBLocate | DBLoadTsvFile | DBDirectGetInt | DBDirectGetFloat | DBDirectGetBool
            | DBDirectGetStr | DBDirectSetInt | DBDirectSetFloat | DBDirectSetStr | DBDirectSetBool
            | DBCopyTable | DBInsertTable | DBCopy | DBDeleteTable | DBClearTable | DBGetTableCount | DBGetTable | DBClearRecord
    )
}

/// The optional filter is a field/value pair or two equally sized arrays.
fn matching_rows(table: &Table, args: &[Value]) -> Result<Vec<usize>> {
    if args.is_empty() { return Ok((0..table.rows.len()).collect()); }
    let names = args[0].as_array();
    let values = args.get(1).context("missing record criterion")?.as_array();
    anyhow::ensure!(names.len() == values.len(), "record criteria have different lengths");
    let nocase = args.get(2).is_some_and(Value::truthy);
    let partial = args.get(3).is_some_and(Value::truthy);
    let folded = |s: String| if nocase { s.to_lowercase() } else { s };
    let keys = names.iter().zip(values).map(|(name, value)| Ok((table.field(&name.as_str())?, folded(value.as_str())))).collect::<Result<Vec<_>>>()?;
    Ok(table.rows.iter().enumerate().filter(|(_, row)| keys.iter().all(|(field, key)| {
        let cell = folded(row.get(*field).cloned().unwrap_or_default());
        if partial { cell.starts_with(key) } else { cell == *key }
    })).map(|(i, _)| i).collect())
}

type Tsv = (Vec<String>, Vec<VarType>, Vec<u32>, Vec<Vec<String>>);
fn parse_tsv(text: &str) -> Tsv {
    let mut lines = text.lines();
    let mut fields = Vec::new();
    let mut types = Vec::new();
    let mut sizes = Vec::new();
    for header in lines.next().unwrap_or_default().split('\t') {
        let mut words = header.split_ascii_whitespace();
        fields.push(words.next().unwrap_or_default().to_owned());
        types.push(match words.next() {
            Some("int") => VarType::Int, Some("float") => VarType::Float,
            Some("bool") => VarType::Flag, _ => VarType::Str,
        });
        sizes.push(words.next().and_then(|w| w.parse().ok()).unwrap_or(80));
    }
    let width = fields.len();
    let rows = lines
        .filter(|l| !l.is_empty())
        .map(|l| {
            let mut row: Vec<String> = l.split('\t').map(str::to_owned).collect();
            row.resize(width.max(row.len()), String::new());
            row
        })
        .collect();
    (fields, types, sizes, rows)
}

impl Db {
    fn table(&self, name: &str) -> Option<usize> {
        self.tables.iter().position(|t| t.name == name)
    }
    fn active(&mut self) -> Result<&mut Table> {
        let i = self.active.context("no active table")?;
        Ok(&mut self.tables[i])
    }
    fn direct_cell(&self, args: &[Value]) -> Result<Option<(usize, usize, usize)>> {
        let Some(table) = args.first().and_then(|a| self.table(&a.as_str())) else { return Ok(None) };
        let t = &self.tables[table];
        let rows = matching_rows(t, &args[1..])?;
        let field = t.field(&args.get(5).context("missing result field")?.as_str())?;
        Ok(rows.first().map(|r| (table, *r, field)))
    }

    /// Returns the function value and any by-reference outputs
    /// (argument index, value). `text` is the TSV for `DBLoadTsvFile`.
    pub fn call(&mut self, f: Func, args: &[Value], text: Option<String>) -> Result<(Value, Vec<(usize, Value)>)> {
        let s = |i: usize| args.get(i).map(Value::as_str).unwrap_or_default();
        let n = |i: usize| args.get(i).map_or(0, Value::as_int);
        use Func::*;
        let v = match f {
            DBCreateTable => {
                let name = s(0);
                if let Some(i) = self.table(&name) {
                    self.tables.remove(i);
                }
                self.tables.push(Table { name, keep: args.get(1).is_some_and(Value::truthy), rec: -1, ..Table::default() });
                self.active = Some(self.tables.len() - 1);
                Value::Flag(true)
            }
            DBSetActive => {
                let found = self.table(&s(0));
                if found.is_some() {
                    self.active = found;
                }
                Value::Flag(found.is_some())
            }
            DBGetActive => Value::Str(self.active.map(|i| self.tables[i].name.clone()).unwrap_or_default()),
            DBDeleteTable => {
                let found = if args.is_empty() { self.active } else { self.table(&s(0)) };
                if let Some(i) = found {
                    self.tables.remove(i);
                    self.active = match self.active {
                        Some(a) if a == i => None,
                        Some(a) if a > i => Some(a - 1),
                        other => other,
                    };
                }
                Value::Flag(found.is_some())
            }
            DBGetTableCount => Value::Int(self.tables.len() as i32),
            DBGetTable => {
                let Some(t) = usize::try_from(n(0)).ok().and_then(|i| self.tables.get(i)) else { return Ok((Value::Flag(false), Vec::new())) };
                return Ok((Value::Flag(true), vec![(1, Value::Str(t.name.clone())), (2, Value::Flag(t.keep))]));
            }
            DBLoadTsvFile => {
                let (fields, types, sizes, rows) = parse_tsv(&text.context("TSV text")?);
                let t = self.active()?;
                t.fields = fields;
                t.field_types = types;
                t.field_sizes = sizes;
                t.rec = if rows.is_empty() { -1 } else { 0 };
                t.rows = rows;
                Value::Flag(true)
            }
            DBAddField => {
                let name = s(0);
                let ty = VarType::from_param(u8::try_from(n(1))?)?;
                let t = self.active()?;
                if t.fields.contains(&name) { return Ok((Value::Flag(false), vec![])); }
                t.field_types.resize(t.fields.len(), VarType::Str);
                t.field_types.push(ty);
                // Size argument as in the TSV header (default 80, inferred).
                t.field_sizes.resize(t.fields.len(), 80);
                t.field_sizes.push(args.get(2).map_or(80, |v| v.as_int().clamp(0, 1 << 20) as u32));
                t.fields.push(name);
                for row in &mut t.rows { row.push(ty.default_value().as_str()); }
                Value::Flag(true)
            }
            DBClearTable => {
                self.tables.clear();
                self.active = None;
                Value::Flag(true)
            }
            DBRecordCount => {
                let table = if args.is_empty() { self.active } else { self.table(&s(0)) };
                Value::Int(table.map_or(-1, |i| self.tables[i].rows.len() as i32))
            }
            DBGetRecNo => {
                let table = if args.is_empty() { self.active } else { self.table(&s(0)) };
                Value::Int(table.map_or(-1, |i| self.tables[i].rec))
            }
            DBSetRecNo => {
                let r = n(0);
                let t = self.active()?;
                let ok = r >= 0 && (r as usize) < t.rows.len();
                if ok {
                    t.rec = r;
                }
                Value::Flag(ok)
            }
            DBFindFirst | DBFindLast | DBFindNext | DBFindPrior => {
                let t = self.active()?;
                let count = t.rows.len() as i32;
                let target = match f {
                    DBFindFirst => 0,
                    DBFindLast => count - 1,
                    DBFindNext => t.rec + 1,
                    _ => t.rec - 1,
                };
                let ok = (0..count).contains(&target);
                if ok {
                    t.rec = target;
                }
                Value::Flag(ok)
            }
            DBLocate => {
                let t = self.active()?;
                match matching_rows(t, args)?.into_iter().next() {
                    Some(r) => {
                        t.rec = r as i32;
                        Value::Flag(true)
                    }
                    None => Value::Flag(false),
                }
            }
            DBSort => {
                let table = self.active()?;
                let names = args.first().context("missing sort key")?.as_array();
                let reverse = args.get(1).map(Value::as_array).unwrap_or_default();
                let mut keys = Vec::new();
                for (i, name) in names.iter().enumerate() {
                    let field = table.field(&name.as_str())?;
                    keys.push((field, table.field_types.get(field).copied().unwrap_or(VarType::Str),
                        reverse.get(i).is_some_and(Value::truthy)));
                }
                table.rows.sort_by(|a,b| {
                    for &(f, ty, rev) in &keys {
                        let (x,y) = (&a[f], &b[f]);
                        let cmp = match ty {
                            VarType::Int => crate::value::parse_int(x).cmp(&crate::value::parse_int(y)),
                            VarType::Float => x.parse::<f64>().unwrap_or_default().total_cmp(&y.parse().unwrap_or_default()),
                            VarType::Flag => Value::Str(x.clone()).truthy().cmp(&Value::Str(y.clone()).truthy()),
                            VarType::Str => encoding_rs::SHIFT_JIS.encode(x).0.cmp(&encoding_rs::SHIFT_JIS.encode(y).0),
                        };
                        if !cmp.is_eq() { return if rev { cmp.reverse() } else { cmp }; }
                    }
                    std::cmp::Ordering::Equal
                });
                Value::Flag(true)
            }
            DBGetStr => Value::Str(self.active()?.cell(&s(0))?),
            DBGetInt => Value::Int(crate::value::parse_int(&self.active()?.cell(&s(0))?).unwrap_or(0)),
            DBGetFloat => Value::Float(self.active()?.cell(&s(0))?.trim().parse().unwrap_or(0.0)),
            DBGetBool => Value::Flag(Value::Str(self.active()?.cell(&s(0))?).truthy()),
            DBSetStr | DBSetInt | DBSetFloat | DBSetBool => {
                let (field, value) = (s(0), s(1));
                let t = self.active()?;
                let f = t.field(&field)?;
                let row = usize::try_from(t.rec).ok().and_then(|r| t.rows.get_mut(r)).context("no current record")?;
                row[f] = value;
                Value::Flag(true)
            }
            DBInsert => {
                let t = self.active()?;
                let row = (0..t.fields.len()).map(|i| {
                    let ty = t.field_types.get(i).copied().unwrap_or(VarType::Str);
                    args.get(i).map_or_else(|| ty.default_value(), |v| v.clone().coerce(ty)).as_str()
                }).collect();
                t.rows.push(row);
                t.rec = t.rows.len() as i32 - 1;
                Value::Flag(true)
            }
            DBDelete => {
                let t = self.active()?;
                let r = usize::try_from(t.rec).ok().filter(|r| *r < t.rows.len()).context("no current record")?;
                t.rows.remove(r);
                if t.rec as usize >= t.rows.len() {
                    t.rec = t.rows.len() as i32 - 1;
                }
                Value::Flag(true)
            }
            DBClearRecord => {
                let table = if args.is_empty() { self.active } else { self.table(&s(0)) };
                let Some(i) = table else { return Ok((Value::Flag(false), vec![])) };
                self.tables[i].rows.clear();
                self.tables[i].rec = -1;
                Value::Flag(true)
            }
            DBDirectGetStr | DBDirectGetInt | DBDirectGetFloat | DBDirectGetBool => {
                let cell = self.direct_cell(args)?.map(|(t, r, c)| Value::Str(self.tables[t].rows[r][c].clone()))
                    .or_else(|| args.get(6).cloned()).unwrap_or(Value::Str(String::new()));
                match f {
                    DBDirectGetInt => Value::Int(cell.as_int()),
                    DBDirectGetFloat => Value::Float(cell.as_float()),
                    DBDirectGetBool => Value::Flag(cell.truthy()),
                    _ => Value::Str(cell.as_str()),
                }
            }
            DBDirectSetStr | DBDirectSetInt | DBDirectSetFloat | DBDirectSetBool => {
                let Some((t, r, c)) = self.direct_cell(args)? else { return Ok((Value::Flag(false), vec![])) };
                let v = args.get(6).context("missing new field value")?;
                self.tables[t].rows[r][c] = match f {
                    DBDirectSetInt => Value::Int(v.as_int()), DBDirectSetFloat => Value::Float(v.as_float()),
                    DBDirectSetBool => Value::Flag(v.truthy()), _ => v.clone(),
                }.as_str();
                Value::Flag(true)
            }
            DBCopyTable | DBInsertTable | DBCopy => {
                let Some(active) = self.active else { return Ok((Value::Flag(false), vec![])) };
                let Some(named) = self.table(&s(0)) else { return Ok((Value::Flag(false), vec![])) };
                let (src, dst) = if f == DBInsertTable { (named, active) } else { (active, named) };
                let source = &self.tables[src];
                let indices = if f == DBCopy {
                    let Some(r) = usize::try_from(source.rec).ok().filter(|r| *r < source.rows.len()) else { return Ok((Value::Flag(false), vec![])) };
                    vec![r]
                } else { matching_rows(source, &args[1..])? };
                let fields = source.fields.clone();
                let types = source.field_types.clone();
                let sizes = source.field_sizes.clone();
                let rows: Vec<_> = indices.into_iter().map(|i| source.rows[i].clone()).collect();
                let table = &mut self.tables[dst];
                if f == DBCopyTable {
                    table.fields = fields;
                    table.field_types = types;
                    table.field_sizes = sizes;
                    table.rows = rows;
                    table.rec = if table.rows.is_empty() { -1 } else { 0 };
                } else {
                    if table.fields.is_empty() { table.fields = fields.clone(); table.field_types = types; table.field_sizes = sizes; }
                    if table.fields != fields { return Ok((Value::Flag(false), vec![])); }
                    table.rows.extend(rows);
                    if table.rec < 0 && !table.rows.is_empty() { table.rec = 0; }
                }
                Value::Flag(true)
            }
            other => bail!("table function {} is not implemented", other.name()),
        };
        Ok((v, Vec::new()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multi_field_filter_and_direct_update_leave_source_cursor_alone() -> Result<()> {
        let mut db = Db::default();
        let text = |s: &str| Value::Str(s.into());
        for name in ["dst", "src"] { db.call(Func::DBCreateTable, &[text(name)], None)?; }
        db.call(Func::DBLoadTsvFile, &[text("rows")], Some("id\tgroup\tvalue\n1\tEast\told\n2\tEast\told\n3\tWest\told".into()))?;
        let criteria = [Value::Array(vec![text("group"),text("id")]), Value::Array(vec![text("eas"),text("2")]), Value::Flag(true), Value::Flag(true)];
        let mut args = vec![text("src")]; args.extend(criteria.clone());
        args.extend([text("value"),Value::Int(42)]);
        assert_eq!(db.call(Func::DBDirectSetInt,&args,None)?.0,Value::Flag(true));
        let mut copy = vec![text("dst")]; copy.extend(criteria);
        db.call(Func::DBCopyTable,&copy,None)?;
        assert_eq!(db.call(Func::DBGetRecNo,&[],None)?.0,Value::Int(0));
        db.call(Func::DBSetActive,&[text("dst")],None)?;
        assert_eq!(db.call(Func::DBRecordCount,&[],None)?.0,Value::Int(1));
        assert_eq!(db.call(Func::DBGetInt,&[text("value")],None)?.0,Value::Int(42));
        Ok(())
    }

    #[test]
    fn sort_compound_typed_keys_and_clear_databases() -> Result<()> {
        let mut db = Db::default();
        let text = |s: &str| Value::Str(s.into());
        for name in ["spare", "scores"] { db.call(Func::DBCreateTable, &[text(name)], None)?; }
        db.call(Func::DBLoadTsvFile, &[], Some("hp int\tmp float\n10\t2.5\n2\t1.25\n2\t3.5".into()))?;
        db.call(Func::DBSort, &[Value::Array(vec![text("hp"),text("mp")]), Value::Array(vec![Value::Flag(false),Value::Flag(true)])],None)?;
        assert_eq!(db.call(Func::DBGetFloat,&[text("mp")],None)?.0,Value::Float(3.5));
        db.call(Func::DBClearRecord,&[text("scores")],None)?;
        db.call(Func::DBInsert,&[Value::Int(27),Value::Float(3.75)],None)?;
        assert_eq!(db.call(Func::DBGetInt,&[text("hp")],None)?.0, Value::Int(27));
        assert_eq!(db.call(Func::DBRecordCount,&[text("spare")],None)?.0, Value::Int(0));
        db.call(Func::DBDeleteTable,&[],None)?;
        db.call(Func::DBClearTable,&[],None)?;
        assert_eq!(db.call(Func::DBGetTableCount,&[],None)?.0,Value::Int(0));
        assert_eq!(db.call(Func::DBGetRecNo,&[],None)?.0,Value::Int(-1));
        Ok(())
    }

    #[test]
    fn tsv_tables_locate_and_direct_lookup() {
        let mut db = Db::default();
        db.call(Func::DBCreateTable, &[Value::Str("t".into()), Value::Flag(false)], None).unwrap();
        db.call(Func::DBLoadTsvFile, &[Value::Str("x.tsv".into())], Some("ID\t名前 cha 20\r\n1\tあ\r\n2\tい\r\n".into())).unwrap();
        assert_eq!(db.call(Func::DBRecordCount, &[], None).unwrap().0, Value::Int(2));
        assert_eq!(db.call(Func::DBLocate, &[Value::Str("ID".into()), Value::Int(2)], None).unwrap().0, Value::Flag(true));
        assert_eq!(db.call(Func::DBGetStr, &[Value::Str("名前".into())], None).unwrap().0, Value::Str("い".into()));
        let direct = [Value::Str("t".into()), Value::Str("名前".into()), Value::Str("あ".into()), Value::Flag(false), Value::Flag(false), Value::Str("ID".into()), Value::Int(-1)];
        assert_eq!(db.call(Func::DBDirectGetInt, &direct, None).unwrap().0, Value::Int(1));
        assert_eq!(db.call(Func::DBFindNext, &[], None).unwrap().0, Value::Flag(false));
    }
}
