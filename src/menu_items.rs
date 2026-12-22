//! 菜单项目的派生视图（不单独存储项目列表）。
//!
//! 证据：
//! - PrevMenuNew 的 PR_SOURCE（id 2）是 .lpm 路径（pylivemaker 参数名 + 语料 9 处调用 + 标题菜单的真实调用）。
//!   .lpm 是 Shift_JIS 的非严格 XML（含空名字闭合标签），项目是 <Item><Name>…</Name><Group>…</Group>，按文档顺序。
//! - Menu 的项目文本来自 PR_TEXT（id 50）。
//! 未确认：Menu 文本的真实分隔规则；IndexOfMenu 找不到项、GetItem 越界、非 0 分组时原引擎的行为
//! （这里都显式报错，不返回默认值）。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuKind {
    /// PrevMenuNew：项目来自 PR_SOURCE 指向的 .lpm。
    Prev,
    /// Menu：项目来自 PR_TEXT。
    Text,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LpmItem {
    pub name: Vec<u8>,
    /// <Group>；没有该标签（或 Menu 文本）时为 None。
    pub group: Option<i64>,
}

/// 按文档顺序取 .lpm 里每个 <Item> 的 <Name>（原始 CP932 字节）和 <Group>。
/// '<' 不会作为 CP932 的尾字节出现，所以按字节扫描标签是安全的。
pub fn parse_lpm_entries(data: &[u8]) -> Result<Vec<LpmItem>, &'static str> {
    const ITEM_OPEN: &[u8] = b"<Item>";
    const ITEM_CLOSE: &[u8] = b"</Item>";
    const NAME_OPEN: &[u8] = b"<Name>";
    const NAME_CLOSE: &[u8] = b"</Name>";
    const GROUP_OPEN: &[u8] = b"<Group>";
    const GROUP_CLOSE: &[u8] = b"</Group>";

    let mut items = Vec::new();
    let mut pos = 0;
    while let Some(start) = find(data, ITEM_OPEN, pos) {
        let body_start = start + ITEM_OPEN.len();
        let end = find(data, ITEM_CLOSE, body_start).ok_or("unterminated <Item>")?;
        let body = &data[body_start..end];
        let name_start = find(body, NAME_OPEN, 0).ok_or("<Item> without <Name>")? + NAME_OPEN.len();
        let name_end = find(body, NAME_CLOSE, name_start).ok_or("unterminated <Name>")?;

        let group = match find(body, GROUP_OPEN, 0) {
            None => None,
            Some(g) => {
                let g_start = g + GROUP_OPEN.len();
                let g_end = find(body, GROUP_CLOSE, g_start).ok_or("unterminated <Group>")?;
                let text =
                    std::str::from_utf8(&body[g_start..g_end]).map_err(|_| "invalid <Group>")?;
                Some(text.trim().parse::<i64>().map_err(|_| "invalid <Group>")?)
            }
        };

        items.push(LpmItem {
            name: body[name_start..name_end].to_vec(),
            group,
        });
        pos = end + ITEM_CLOSE.len();
    }
    Ok(items)
}

/// 只要名字（文档顺序）。
pub fn parse_lpm_items(data: &[u8]) -> Result<Vec<Vec<u8>>, &'static str> {
    Ok(parse_lpm_entries(data)?
        .into_iter()
        .map(|i| i.name)
        .collect())
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from > haystack.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}
