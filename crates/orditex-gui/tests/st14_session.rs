//! ST-14：同一个工程开两个窗口，各自写自己的会话，不能互相覆盖。
#![cfg(windows)]

use orditex_gui::session::{load, path_for, save, Session, TabSnapshot};

fn tab(path: &str, draft: &str) -> TabSnapshot {
    TabSnapshot {
        path: path.to_string(),
        title: path.rsplit('/').next().unwrap_or(path).to_string(),
        cursor: 0,
        scroll: 0.0,
        dirty: true,
        draft: Some(draft.to_string()),
        base_hash: None,
    }
}

#[test]
fn st14_two_windows_keep_their_own_drafts() {
    let root = std::env::temp_dir().join(format!("orditex-st14-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);

    // 两个窗口各写一份（pid 不同）
    let a = Session { tabs: vec![tab("a.md", "甲的草稿")], active: 0, detached_geom: None, version: 1, ..Default::default() };
    let b = Session { tabs: vec![tab("b.md", "乙的草稿")], active: 0, detached_geom: None, version: 1, ..Default::default() };
    save(&root, 111, &a, true).unwrap();
    save(&root, 222, &b, true).unwrap();

    assert!(path_for(&root, 111).exists(), "每个窗口一份文件");
    assert!(path_for(&root, 222).exists());
    assert_ne!(path_for(&root, 111), path_for(&root, 222));

    // 下一次启动（pid 随便）应当把两边的草稿都拿回来
    let merged = load(&root, 999).expect("应当读得到会话");
    let paths: Vec<&str> = merged.tabs.iter().map(|t| t.path.as_str()).collect();
    assert!(paths.contains(&"a.md"), "甲的草稿丢了：{paths:?}");
    assert!(paths.contains(&"b.md"), "乙的草稿丢了：{paths:?}");
    let a_tab = merged.tabs.iter().find(|t| t.path == "a.md").unwrap();
    assert_eq!(a_tab.draft.as_deref(), Some("甲的草稿"));

    let _ = std::fs::remove_dir_all(&root);
}
