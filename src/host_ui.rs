// SPDX-License-Identifier: GPL-3.0-or-later
//! UI 宿主函数的纯逻辑状态：菜单项 Enabled/Visible/Selected/Checked、消息历史上限与条数。
//! 无头 VM 不渲染菜单，只记录状态，供后续 L4/宿主读取。字符串均为 CP932 原始字节。

use std::cell::RefCell;
use std::collections::HashMap;

type ItemKey = (Vec<u8>, Vec<u8>);

#[derive(Default)]
struct Ui {
    enabled: HashMap<ItemKey, bool>,
    visible: HashMap<ItemKey, bool>,
    selected: HashMap<ItemKey, bool>,
    checked: HashMap<ItemKey, bool>,
    history_max: HashMap<Vec<u8>, i64>,
    history_len: HashMap<Vec<u8>, i64>,
}

thread_local! {
    static UI: RefCell<Ui> = RefCell::new(Ui::default());
}

fn key(menu: &[u8], item: &[u8]) -> ItemKey {
    (menu.to_vec(), item.to_vec())
}

/// FUNC 0x84 SetEnabled(menu, item, on)
pub fn set_enabled(menu: &[u8], item: &[u8], on: bool) {
    UI.with(|u| {
        u.borrow_mut().enabled.insert(key(menu, item), on);
    });
}

/// FUNC 0x93 SetSelected(menu, item, on)
pub fn set_selected(menu: &[u8], item: &[u8], on: bool) {
    UI.with(|u| {
        u.borrow_mut().selected.insert(key(menu, item), on);
    });
}

pub fn is_enabled(menu: &[u8], item: &[u8]) -> Option<bool> {
    UI.with(|u| u.borrow().enabled.get(&key(menu, item)).copied())
}

/// FUNC 0x8D SetVisible(menu, item, on)
pub fn set_visible(menu: &[u8], item: &[u8], on: bool) {
    UI.with(|u| {
        u.borrow_mut().visible.insert(key(menu, item), on);
    });
}

pub fn is_visible(menu: &[u8], item: &[u8]) -> Option<bool> {
    UI.with(|u| u.borrow().visible.get(&key(menu, item)).copied())
}

pub fn is_selected(menu: &[u8], item: &[u8]) -> Option<bool> {
    UI.with(|u| u.borrow().selected.get(&key(menu, item)).copied())
}

/// FUNC 0x19 SetCheck(menu, item, on)
pub fn set_check(menu: &[u8], item: &[u8], on: bool) {
    UI.with(|u| {
        u.borrow_mut().checked.insert(key(menu, item), on);
    });
}

/// FUNC 0x18 GetCheck(menu, item)
pub fn is_checked(menu: &[u8], item: &[u8]) -> Option<bool> {
    UI.with(|u| u.borrow().checked.get(&key(menu, item)).copied())
}

/// FUNC 0x90 SetHistoryMaxCount(style, n)：负数按 0；已有条数超过上限时截断。
pub fn set_history_max(style: &[u8], n: i64) {
    let n = n.max(0);
    UI.with(|u| {
        let mut u = u.borrow_mut();
        u.history_max.insert(style.to_vec(), n);
        if let Some(len) = u.history_len.get_mut(style) {
            if *len > n {
                *len = n;
            }
        }
    });
}

pub fn history_max(style: &[u8]) -> Option<i64> {
    UI.with(|u| u.borrow().history_max.get(style).copied())
}

/// FUNC 0x8E GetHistoryCount(style)：当前历史条数（未写入过则为 0）。
pub fn history_count(style: &[u8]) -> i64 {
    UI.with(|u| u.borrow().history_len.get(style).copied().unwrap_or(0))
}

/// 预留给将来的 FormatHist / 消息结束：追加一条历史，受上限约束。
pub fn push_history(style: &[u8]) {
    UI.with(|u| {
        let mut u = u.borrow_mut();
        let max = u.history_max.get(style).copied();
        let len = u.history_len.entry(style.to_vec()).or_insert(0);
        *len += 1;
        if let Some(m) = max {
            if *len > m {
                *len = m;
            }
        }
    });
}

/// 新会话开始时清空。
pub fn reset() {
    UI.with(|u| *u.borrow_mut() = Ui::default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enabled_and_selected_are_independent() {
        reset();
        assert_eq!(is_enabled(b"m", b"i"), None);
        set_enabled(b"m", b"i", false);
        set_visible(b"m", b"i", false);
        set_selected(b"m", b"i", true);
        assert_eq!(is_enabled(b"m", b"i"), Some(false));
        assert_eq!(is_visible(b"m", b"i"), Some(false));
        assert_eq!(is_selected(b"m", b"i"), Some(true));
        set_enabled(b"m", b"i", true);
        assert_eq!(is_enabled(b"m", b"i"), Some(true));
        assert_eq!(is_enabled(b"m", b"other"), None);
    }

    #[test]
    fn checked_and_selected_are_independent() {
        reset();
        assert_eq!(is_checked(b"m", b"i"), None);
        set_check(b"m", b"i", true);
        assert_eq!(is_checked(b"m", b"i"), Some(true));
        assert_eq!(is_selected(b"m", b"i"), None);

        set_selected(b"m", b"i", false);
        assert_eq!(is_selected(b"m", b"i"), Some(false));
        assert_eq!(is_checked(b"m", b"i"), Some(true));

        set_check(b"m", b"i", false);
        assert_eq!(is_checked(b"m", b"i"), Some(false));
        reset();
    }

    #[test]
    fn history_count_respects_max() {
        reset();
        assert_eq!(history_count(b"s"), 0);
        set_history_max(b"s", 2);
        for _ in 0..5 {
            push_history(b"s");
        }
        assert_eq!(history_count(b"s"), 2);
        set_history_max(b"s", 1);
        assert_eq!(history_count(b"s"), 1);
        set_history_max(b"s", -7);
        assert_eq!(history_max(b"s"), Some(0));
        assert_eq!(history_count(b"s"), 0);
    }
}
