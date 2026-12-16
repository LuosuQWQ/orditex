//! 标签右键菜单的**纯逻辑**验收（不启窗口）。
//!
//! 菜单怎么弹、灰掉的观感、点完真的关掉了哪一个——这些要窗口才看得见，在手工清单里；
//! 这里钉住两件最容易出错、又完全可以离线算的事：菜单项的数量与顺序，
//! 以及每种条件下该不该灰。

use orditex_gui::ui::tabs::{menu_entries, menu_items, MenuCmd};

/// 菜单从头到尾应有的顺序（和 MENU_ORDER 是两处独立写法：故意不共用，
/// 顺序被改错时测试才会红）
const ORDER: [MenuCmd; 7] = [
    MenuCmd::Close,
    MenuCmd::CloseOthers,
    MenuCmd::CloseRight,
    MenuCmd::ClearTabs,
    MenuCmd::Detach,
    MenuCmd::CopyPath,
    MenuCmd::Reveal,
];

/// 在条目表里找某一条，找不到就直接失败（而不是 unwrap 到 None 上）
fn entry(len: usize, i: usize, named: bool, zh: bool, cmd: MenuCmd) -> bool {
    menu_entries(len, i, named, zh)
        .into_iter()
        .find(|e| e.cmd == cmd)
        .unwrap_or_else(|| panic!("菜单里没有 {cmd:?}"))
        .enabled
}

#[test]
fn menu_items_has_six_in_expected_order() {
    // 各种标签数下都是这五项、这个顺序：菜单的骨架不随标签数变
    for len in 1..=8 {
        for i in 0..len {
            assert_eq!(menu_items(len, i, true), ORDER.to_vec(), "len={len} i={i}");
        }
    }
    // 语言只影响文案，不影响有哪些项
    assert_eq!(menu_items(3, 1, false), ORDER.to_vec());
    assert_eq!(menu_items(3, 1, true).len(), 7);
}

#[test]
fn close_right_disabled_on_last_tab() {
    // 3 个标签：前面两个右边还有东西，最后一个右边空了
    assert!(entry(3, 0, true, true, MenuCmd::CloseRight));
    assert!(entry(3, 1, true, true, MenuCmd::CloseRight));
    assert!(!entry(3, 2, true, true, MenuCmd::CloseRight));
    // 只剩一个标签时同理
    assert!(!entry(1, 0, true, true, MenuCmd::CloseRight));
    // 纯函数本身也直接说得清
    assert!(!MenuCmd::CloseRight.enabled(4, 3, true));
    assert!(MenuCmd::CloseRight.enabled(4, 2, true));
}

#[test]
fn unnamed_tab_disables_path_items() {
    // 未命名标签没有磁盘路径：复制路径 / 在资源管理器中显示都无从下手
    assert!(!entry(2, 0, false, true, MenuCmd::CopyPath));
    assert!(!entry(2, 0, false, true, MenuCmd::Reveal));
    // 同一位置、只是落了盘 → 立刻可点
    assert!(entry(2, 0, true, true, MenuCmd::CopyPath));
    assert!(entry(2, 0, true, true, MenuCmd::Reveal));
    // 关标签这两项跟有没有路径无关，不受牵连
    assert!(entry(2, 0, false, true, MenuCmd::Close));
    assert!(entry(2, 0, false, true, MenuCmd::CloseOthers));
}

#[test]
fn close_others_disabled_with_single_tab() {
    // 只有一个标签时"关闭其他"什么都没得关
    assert!(!entry(1, 0, true, true, MenuCmd::CloseOthers));
    // 两个标签起就能用，且与点的是第几个无关
    assert!(entry(2, 0, true, true, MenuCmd::CloseOthers));
    assert!(entry(2, 1, true, true, MenuCmd::CloseOthers));
    assert!(entry(9, 5, true, true, MenuCmd::CloseOthers));
    assert!(!MenuCmd::CloseOthers.enabled(1, 0, true));
}

#[test]
fn labels_follow_lang() {
    let zh: Vec<&str> = menu_entries(2, 0, true, true).iter().map(|e| e.label).collect();
    assert_eq!(
        zh,
        vec!["关闭", "关闭其他", "关闭右侧", "清空标签栏", "在新窗口打开", "复制路径", "在资源管理器中显示"]
    );

    let en: Vec<&str> = menu_entries(2, 0, true, false).iter().map(|e| e.label).collect();
    assert_eq!(
        en,
        vec!["Close", "Close others", "Close to the right", "Clear tabs", "Open in new window", "Copy path", "Show in Explorer"]
    );
}

#[test]
fn menu_survives_stale_index() {
    // 菜单每帧重建，下标可能已经跟着拖拽/关闭失效：不许 panic，也不许说"能关"
    let items = menu_entries(0, 7, true, true);
    assert_eq!(items.len(), 7);
    // 一个标签都没有的时候，任何"关"都无从谈起
    assert!(!items.iter().find(|e| e.cmd == MenuCmd::Close).unwrap().enabled);
    assert!(!items.iter().find(|e| e.cmd == MenuCmd::CloseRight).unwrap().enabled);
    assert!(!items.iter().find(|e| e.cmd == MenuCmd::ClearTabs).unwrap().enabled);
    assert!(MenuCmd::ClearTabs.enabled(1, 0, false));

    // i 越界时夹到最后一个：此时"关闭右侧"必然是灰的
    assert!(entry(2, 99, true, true, MenuCmd::Close));
    assert!(!entry(2, 99, true, true, MenuCmd::CloseRight));
    // menu_items 走同一条夹取路径，不会因为越界少给一项
    assert_eq!(menu_items(2, 99, true).len(), 7);
}
