//! G5 单实例的**纯逻辑**验收（不启 GUI、不建窗口）。
//!
//! 真窗口那条路（第二次启动 → 老窗口被提到前台 → 本进程 exit 0）需要两个真实进程，
//! 在手工清单里；这里钉住单测能覆盖的部分：互斥量的取得/释放语义、免单实例开关。

use orditex_gui::single::{allow_multi, allow_multi_from, try_acquire};

/// 每次用不同的名字：cargo test 是同一个进程里并行跑，
/// 而且用户可能正开着真的 orditex，绝不能去碰它的那把锁。
fn name(tag: &str) -> String {
    format!("Local\\orditex-test-{}-{tag}", std::process::id())
}

/// 什么都不设的环境。
fn no_env(_: &str) -> Option<String> {
    None
}

#[test]
fn second_acquire_of_same_name_fails_while_first_alive() {
    let n = name("twice");
    let first = try_acquire(&n).expect("第一次应该拿得到");
    assert!(!first.is_degraded(), "测试机上不该建不出互斥量");
    assert!(try_acquire(&n).is_none(), "同名互斥量已存在时第二次必须失败");
    drop(first);
}

#[test]
fn acquire_succeeds_again_after_guard_dropped() {
    let n = name("again");
    {
        let guard = try_acquire(&n).expect("首次应成功");
        drop(guard);
    }
    let guard = try_acquire(&n).expect("Guard drop 之后应该能重新拿到（名字已被释放）");
    drop(guard);
}

#[test]
fn different_names_do_not_interfere() {
    // 名字不同就该互不影响：限制是"按名字"而不是"每进程只能一个"。
    let a = try_acquire(&name("alpha")).expect("alpha 应成功");
    let b = try_acquire(&name("beta")).expect("beta 即使 alpha 活着也应成功");
    // 两个都还活着时各再抢一次，都必须失败。
    assert!(try_acquire(&name("alpha")).is_none());
    assert!(try_acquire(&name("beta")).is_none());
    drop((a, b));
}

#[test]
fn allow_multi_flag_env_and_screenshot() {
    assert!(!allow_multi_from(&[], no_env), "默认必须走单实例");
    assert!(allow_multi_from(&["--allow-multi".to_string()], no_env), "命令行开关");
    assert!(
        allow_multi_from(&["D:\\a.md".to_string(), "--allow-multi".to_string()], no_env),
        "开关和文件参数混在一起也要认出来"
    );
    assert!(
        allow_multi_from(&[], |k| (k == "ORDITEX_ALLOW_MULTI").then(|| "1".to_string())),
        "ORDITEX_ALLOW_MULTI=1"
    );
    // 空/0 视为关闭：脚本里常见 `$env:ORDITEX_ALLOW_MULTI = $null` 这类写法，
    // 不该因为"值存在"就意外放开多实例。
    assert!(!allow_multi_from(&[], |k| (k == "ORDITEX_ALLOW_MULTI").then(|| "0".to_string())));
    assert!(!allow_multi_from(&[], |k| (k == "ORDITEX_ALLOW_MULTI").then(String::new)));
    // 截图模式自动退化成多实例（scripts\shot.ps1 与 CI 会连开好几次 exe）。
    assert!(
        allow_multi_from(&[], |k| (k == "EFRAME_SCREENSHOT_TO").then(|| "out\\a.png".to_string())),
        "EFRAME_SCREENSHOT_TO 存在时必须放开多实例"
    );
    assert!(!allow_multi_from(&[], |k| (k == "EFRAME_SCREENSHOT_TO").then(String::new)));
}

#[test]
fn allow_multi_reads_real_env() {
    // 环境变量是进程级共享状态：只在当前线程独占的这一小段里改，断言完立刻删掉，
    // 别让并行跑的其他测试看到。
    unsafe { std::env::set_var("ORDITEX_ALLOW_MULTI", "1") };
    let got = allow_multi();
    unsafe { std::env::remove_var("ORDITEX_ALLOW_MULTI") };
    assert!(got, "设了 ORDITEX_ALLOW_MULTI=1 时 allow_multi() 必须是 true");
}
