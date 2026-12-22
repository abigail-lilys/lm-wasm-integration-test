use lm_wasm_probe::memory_db;
use lm_wasm_probe::menu_items::{parse_lpm_items, MenuKind};
use lm_wasm_probe::vm_eval::{EvalContext, EvalError, EvalValue};

const PR_SOURCE: u8 = 2;
const PR_TEXT: u8 = 50;

// CP932: 閉じる / 表（尾字节 0x5C）
const CLOSE: &[u8] = b"\x95\xc2\x82\xb6\x82\xe9";
const HYO: &[u8] = b"\x95\x5c";

fn lpm(names: &[&[u8]]) -> Vec<u8> {
    let mut out = b"<?xml version=\"1.0\" encoding=\"Shift_JIS\" ?>\r\n<PrevMenu>\r\n  <Version>200</Version>\r\n  <Button>\r\n".to_vec();
    for name in names {
        out.extend_from_slice(b"    <Item>\r\n      <Left>0</Left>\r\n      <Name>");
        out.extend_from_slice(name);
        out.extend_from_slice(b"</Name>\r\n      <Group>0</Group>\r\n    </Item>\r\n");
    }
    out.extend_from_slice(b"  </Button>\r\n</PrevMenu>\r\n");
    out
}

fn prev_menu(ctx: &mut EvalContext, name: &[u8], source: Option<&[u8]>) {
    ctx.register_object(name);
    ctx.set_menu_kind(name, Some(MenuKind::Prev));
    if let Some(source) = source {
        ctx.set_object_property(name, PR_SOURCE, EvalValue::String(source.to_vec()));
    }
}

fn text_menu(ctx: &mut EvalContext, name: &[u8], text: &[u8]) {
    ctx.register_object(name);
    ctx.set_menu_kind(name, Some(MenuKind::Text));
    ctx.set_object_property(name, PR_TEXT, EvalValue::String(text.to_vec()));
}

#[test]
fn parse_keeps_document_order_and_raw_bytes() {
    let data = lpm(&[b"A", CLOSE, HYO]);
    assert_eq!(
        parse_lpm_items(&data).unwrap(),
        vec![b"A".to_vec(), CLOSE.to_vec(), HYO.to_vec()]
    );
}

#[test]
fn parse_rejects_item_without_name() {
    assert!(parse_lpm_items(b"<Button><Item><Group>0</Group></Item></Button>").is_err());
    assert!(parse_lpm_items(b"<Button><Item><Name>x</Name>").is_err());
}

#[test]
fn parse_without_items_is_empty() {
    assert_eq!(
        parse_lpm_items(b"<PrevMenu></PrevMenu>").unwrap(),
        Vec::<Vec<u8>>::new()
    );
}

#[test]
fn prev_menu_items_follow_injected_lpm() {
    memory_db::add_file(b"menu\\control.lpm", &lpm(&[b"A", CLOSE, HYO]));
    let mut ctx = EvalContext::new();
    prev_menu(&mut ctx, b"ctl", Some(b"menu\\control.lpm"));

    assert_eq!(ctx.menu_items(b"ctl").unwrap().len(), 3);
    assert_eq!(ctx.menu_item_name(b"ctl", 0).unwrap(), b"A".to_vec());
    assert_eq!(ctx.menu_item_name(b"ctl", 1).unwrap(), CLOSE.to_vec());
    assert_eq!(ctx.menu_item_index(b"ctl", HYO).unwrap(), 2);
}

#[test]
fn prev_menu_without_source_has_no_items() {
    let mut ctx = EvalContext::new();
    prev_menu(&mut ctx, b"a", None);
    prev_menu(&mut ctx, b"b", Some(b""));
    assert_eq!(ctx.menu_items(b"a").unwrap().len(), 0);
    assert_eq!(ctx.menu_items(b"b").unwrap().len(), 0);
}

#[test]
fn prev_menu_missing_file_is_an_error_and_reported() {
    let mut ctx = EvalContext::new();
    prev_menu(&mut ctx, b"m", Some(b"menu\\absent.lpm"));
    assert!(matches!(
        ctx.menu_items(b"m"),
        Err(EvalError::MenuSourceUnavailable(_))
    ));
    assert!(!memory_db::drain_missing_files().is_empty());
}

#[test]
fn invalid_lpm_is_an_error() {
    memory_db::add_file(b"menu\\bad.lpm", b"<Item></Item>");
    let mut ctx = EvalContext::new();
    prev_menu(&mut ctx, b"m", Some(b"menu\\bad.lpm"));
    assert!(matches!(
        ctx.menu_items(b"m"),
        Err(EvalError::InvalidMenuSource(_))
    ));
}

#[test]
fn text_menu_splits_pr_text_like_string_to_array() {
    let mut ctx = EvalContext::new();
    text_menu(&mut ctx, b"lf", b"a\nb\nc");
    text_menu(&mut ctx, b"crlf", b"a\r\nb\r\nc");
    text_menu(&mut ctx, b"trail", b"a\nb\n");
    text_menu(&mut ctx, b"empty", b"");
    assert_eq!(ctx.menu_items(b"lf").unwrap().len(), 3);
    assert_eq!(ctx.menu_items(b"crlf").unwrap().len(), 3);
    assert_eq!(ctx.menu_items(b"trail").unwrap().len(), 2);
    assert_eq!(ctx.menu_items(b"empty").unwrap().len(), 0);
}

#[test]
fn lookup_errors_are_explicit() {
    let mut ctx = EvalContext::new();
    text_menu(&mut ctx, b"m", b"x\ny\nz");

    assert_eq!(
        ctx.menu_item_name(b"m", 3),
        Err(EvalError::IndexOutOfRange { index: 3, len: 3 })
    );
    assert_eq!(
        ctx.menu_item_name(b"m", -1),
        Err(EvalError::InvalidArrayIndex(-1))
    );
    assert_eq!(
        ctx.menu_item_index(b"m", b"nope"),
        Err(EvalError::MenuItemNotFound {
            menu: b"m".to_vec(),
            item: b"nope".to_vec()
        })
    );

    ctx.register_object(b"plain".to_vec());
    assert_eq!(
        ctx.menu_items(b"plain"),
        Err(EvalError::NotAMenu(b"plain".to_vec()))
    );
    assert_eq!(
        ctx.menu_items(b"ghost"),
        Err(EvalError::UnknownObject(b"ghost".to_vec()))
    );
}

#[test]
fn delete_object_clears_menu_kind() {
    let mut ctx = EvalContext::new();
    text_menu(&mut ctx, b"m", b"x");
    assert!(ctx.menu_kind(b"m").is_some());
    assert!(ctx.delete_object(b"m"));
    assert!(ctx.menu_kind(b"m").is_none());
}

#[test]
fn parse_entries_reads_group() {
    let data = b"<Button><Item><Name>a</Name><Group>0</Group></Item><Item><Name>b</Name></Item><Item><Name>c</Name><Group>2</Group></Item></Button>";
    let entries = lm_wasm_probe::menu_items::parse_lpm_entries(data).unwrap();
    assert_eq!(
        entries.iter().map(|e| e.group).collect::<Vec<_>>(),
        vec![Some(0), None, Some(2)]
    );
    assert!(lm_wasm_probe::menu_items::parse_lpm_entries(
        b"<Item><Name>a</Name><Group>x</Group></Item>"
    )
    .is_err());
}
