//! 两条真机反馈的回归用例（粗体渲染 / 样式下拉标签）。
#![cfg(windows)]

/// 反馈 1：小窗（Compact）下 `**粗体**` 看起来和正文一模一样。
/// 根因：小窗不装粗体字体，退化的「描边」只加了 0.35pt 字距。
/// 现在粗体一律装（文件页，不是私有内存），所以 `has_bold()` 必须为真。
#[test]
fn compact_shell_still_has_a_bold_font() {
    let ctx = eframe::egui::Context::default();
    orditex_gui::fonts::install_tuned(&ctx, None, None, false);
    assert!(
        orditex_gui::fonts::has_bold(),
        "小窗也必须装粗体：否则 **粗体** 渲染成正文（用户反馈）"
    );
}

/// 反馈 2：选了「标题 1」之后下拉框还写着「正文」，用户以为整个命令没用。
#[test]
fn style_label_follows_the_current_line() {
    use orditex_gui::ui::toolbar::style_label_for;
    assert_eq!(style_label_for("# 一级标题", true), "标题 1");
    assert_eq!(style_label_for("### 三级", true), "标题 3");
    assert_eq!(style_label_for("> 引用", true), "引用");
    assert_eq!(style_label_for("- 列表", true), "无序列表");
    assert_eq!(style_label_for("1. 列表", true), "有序列表");
    assert_eq!(style_label_for("普通一行", true), "正文");
    assert_eq!(style_label_for("# heading", false), "Heading 1");
}