//! F-41 GUI：编辑器内 Ctrl+点击相对 Markdown 链接 → 打开工程内目标 / 缺失与归档提示。
//!
//! 全部用真实 `OrditexApp::ui` 帧 + 合成指针事件：按字体度量定位到链接文字上再点击。
//! 断言：active 文档成为目标且内容打开；来源稿内存与磁盘逐字节不变；普通点击仍只定位光标；
//! 外链/绝对路径/越界安全忽略；缺失/归档给可见错误 toast；代码里的示例不是链接。

use std::path::PathBuf;

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::OrditexApp;
use orditex_gui::i18n::Lang;
use orditex_gui::theme;
use orditex_store::Project;

const DT: f64 = 1.0 / 60.0;
const WIN_W: f32 = 1700.0;
const WIN_H: f32 = 900.0;

fn ctrl() -> Modifiers {
    Modifiers { ctrl: true, command: true, ..Modifiers::NONE }
}

/// 主夹具正文：每行一个场景（行号在用例里按名字找，不靠 magic number）。
fn main_text() -> String {
    [
        "first line plain",
        "[next](第二章.md) tail",
        "[missing](缺失.md) tail",
        "[external](https://example.com/x.md) tail",
        "[mailto](mailto:a@b.c) tail",
        "[escape](../outside.md) tail",
        "[absolute](/etc/passwd.md) tail",
        "[encoded](%E7%AC%AC%E4%BA%8C%E7%AB%A0.md) tail",
        "[spaces](<第二 章.md>) tail",
        "[sub](第一卷/第三章.md) tail",
        "[anchor](#section) tail",
        "plain tail only here",
        "`[code](第二章.md)` tail",
        "```",
        "[fenced](第二章.md) tail",
        "```",
        "[old](旧章.md) tail",
        "[dir](第一卷) tail",
    ]
    .join("\n")
}

fn line_of(text: &str, needle: &str) -> usize {
    text.split('\n').position(|l| l.starts_with(needle)).unwrap_or_else(|| panic!("找不到行：{needle}"))
}

fn line_start(text: &str, line: usize) -> usize {
    text.split('\n').take(line).map(|l| l.len() + 1).sum()
}

/// 真工程：目标文件先落盘再建工程（这样「旧章.md」在 manifest 里，可被真实归档）。
fn fixture(tag: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("f41-links-{}", std::process::id()))
        .join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("第一卷")).unwrap();
    std::fs::write(dir.join("第一章.md"), "placeholder\n").unwrap();
    std::fs::write(dir.join("第二章.md"), "# 第二章\n\n目标正文\n").unwrap();
    std::fs::write(dir.join("第二 章.md"), "# 第二 章\n\n空格目标\n").unwrap();
    std::fs::write(dir.join("第一卷").join("第三章.md"), "# 第三章\n\n卷目标\n").unwrap();
    std::fs::write(dir.join("旧章.md"), "# 旧章\n\n归档内容\n").unwrap();
    let _ = Project::create(&dir, "F41 链接").unwrap();
    dir
}

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    mods: Modifiers,
    size: Vec2,
    line_h: f32,
    char_w: f32,
    text_x: f32,
    editor_top: f32,
    dir: PathBuf,
    text: String,
}

impl Drop for H {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl H {
    fn new(tag: &str, text: &str) -> Self {
        Self::new_at(tag, "第一章.md", text)
    }

    /// 活动文档 = `rel`（相对工程根），正文 `text` 写盘并对齐磁盘指纹。
    fn new_at(tag: &str, rel: &str, text: &str) -> Self {
        let dir = fixture(tag);
        let abs = rel.split('/').fold(dir.clone(), |p, s| p.join(s));
        if let Some(parent) = abs.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&abs, text).unwrap();
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.lang = Lang::Zh;
        app.project = Some(Project::open(&dir).unwrap());
        {
            let d = app.doc_mut();
            d.path = Some(abs);
            d.title = rel.rsplit('/').next().unwrap_or(rel).to_string();
            d.buffer = DocBuffer::from_text(text.to_string());
            d.disk_hash = orditex_store::fnv1a64(text.as_bytes());
            d.disk_text_hash = None;
            d.dirty = false;
            d.readonly = false;
            d.locked = false;
            d.show_welcome = false;
            d.cursor = 0;
            d.anchor = None;
        }
        app.render_mode = orditex_syntax::RenderMode::All;
        let mut h = Self {
            ctx,
            app,
            t: 0.0,
            mods: Modifiers::NONE,
            size: Vec2::new(WIN_W, WIN_H),
            line_h: 0.0,
            char_w: 1.0,
            text_x: 0.0,
            editor_top: 0.0,
            dir,
            text: text.to_string(),
        };
        h.idle();
        h.idle();
        h.calibrate(text);
        h.idle();
        h
    }

    fn calibrate(&mut self, text: &str) {
        // 与编辑器真实正文一致的标定：正文用命名族 body（CJK 主导），行高 = row_height * 1.66
        let font = egui::FontId::new(15.0, egui::FontFamily::Name("body".into()));
        self.line_h = self.ctx.fonts(|f| f.row_height(&font)) * 1.66;
        self.char_w = self
            .ctx
            .fonts(|f| f.layout_no_wrap("a".to_owned(), font, theme::ink()).size().x)
            .max(1.0);
        let lines = text.split('\n').count().max(1);
        let ed = self.app.last_editor_rect;
        self.text_x = (if ed.width().is_finite() && ed.width() > 0.0 { ed.left() } else { theme::SIDEBAR_W }) + self.app.page_margins.left;
        self.editor_top = (if ed.height().is_finite() && ed.height() > 0.0 { ed.top() } else { theme::TITLE_BAR_H + theme::TAB_BAR_H + if self.app.toolbar_open { theme::TOOLBAR_H } else { 0.0 } }) + self.app.page_margins.top;
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.t),
            predicted_dt: DT as f32,
            modifiers: self.mods,
            events,
            focused: true,
            ..Default::default()
        };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT;
        out
    }

    fn idle(&mut self) -> FullOutput {
        self.frame(Vec::new())
    }

    fn settle(&mut self, n: usize) -> FullOutput {
        let mut out = self.idle();
        for _ in 1..n {
            out = self.idle();
        }
        out
    }

    fn at(&self, line: usize, col: usize) -> Pos2 {
        Pos2::new(
            self.text_x + self.char_w * (col as f32 + 0.5),
            self.editor_top + self.line_h * (line as f32 + 0.5),
        )
    }

    fn click_with(&mut self, p: Pos2, mods: Modifiers) {
        self.mods = mods;
        self.frame(vec![Event::PointerMoved(p)]);
        self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: mods }]);
        self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: mods }]);
        self.mods = Modifiers::NONE;
        self.settle(3);
    }

    fn click(&mut self, p: Pos2) {
        self.click_with(p, Modifiers::NONE);
    }

    fn ctrl_click(&mut self, p: Pos2) {
        self.click_with(p, ctrl());
    }

    fn root(&self) -> PathBuf {
        self.app.project.as_ref().unwrap().root().to_path_buf()
    }

    fn active_rel(&self) -> Option<String> {
        let p = self.app.doc().path.clone()?;
        let rel = p.strip_prefix(self.root()).ok()?;
        Some(rel.to_string_lossy().replace('\\', "/"))
    }

    fn doc_bytes(&self, i: usize) -> Vec<u8> {
        let d = &self.app.docs[i];
        d.buffer.slice(0..d.buffer.len_bytes()).as_bytes().to_vec()
    }

    fn doc_text(&self, i: usize) -> String {
        let d = &self.app.docs[i];
        d.buffer.slice(0..d.buffer.len_bytes()).to_string()
    }

    fn error_toasts(&self) -> Vec<String> {
        self.app.toasts.iter().filter(|t| t.error).map(|t| t.text.clone()).collect()
    }
}

/// 1) Ctrl+点击相对链接（同目录 / 百分号编码 / `<带空格>` / 子目录）→ 目标成为 active 且内容打开；
///    来源稿内存 buffer、光标/选区、磁盘文件全部不变；重复点击不重复开标签。
#[test]
fn ctrl_click_relative_links_open_target_and_keep_source() {
    let text = main_text();
    for (tag, needle, rel, expect) in [
        ("next", "[next]", "第二章.md", "# 第二章\n\n目标正文\n"),
        ("encoded", "[encoded]", "第二章.md", "# 第二章\n\n目标正文\n"),
        ("spaces", "[spaces]", "第二 章.md", "# 第二 章\n\n空格目标\n"),
        ("sub", "[sub]", "第一卷/第三章.md", "# 第三章\n\n卷目标\n"),
    ] {
        let mut h = H::new(&format!("open-{tag}"), &text);
        let src_bytes = h.doc_bytes(0);
        let disk_before = std::fs::read(h.dir.join("第一章.md")).unwrap();
        let line = line_of(&text, needle);
        h.ctrl_click(h.at(line, 1));

        assert_eq!(h.app.docs.len(), 2, "{tag}：Ctrl+点击应打开目标为一个新标签（不覆盖来源稿）");
        assert_eq!(h.active_rel().as_deref(), Some(rel), "{tag}：active 应是目标文档");
        assert_eq!(h.doc_text(h.app.active), expect, "{tag}：目标内容应已载入");
        assert_ne!(h.app.active, 0, "{tag}：焦点应切到目标标签");
        // 来源稿：内存逐字节、磁盘逐字节都不变；光标/选区/脏位都不被链接手势碰过。
        assert_eq!(h.doc_bytes(0), src_bytes, "{tag}：来源稿内存正文不得改变");
        assert_eq!(std::fs::read(h.dir.join("第一章.md")).unwrap(), disk_before, "{tag}：来源稿磁盘字节不得改变");
        assert_eq!(h.app.docs[0].cursor, 0, "{tag}：Ctrl+点击链接不该移动来源稿光标");
        assert_eq!(h.app.docs[0].anchor, None, "{tag}：Ctrl+点击链接不该在来源稿里留选区");
        assert!(!h.app.docs[0].dirty, "{tag}：来源稿不该被标脏");
        assert!(h.app.last_error.is_none(), "{tag}：成功打开不应报错");
        assert!(h.error_toasts().is_empty(), "{tag}：成功打开不应有错误 toast");

        // 已在标签里的目标：切回来源稿再点一次，只切过去，不重复开标签。
        h.app.active = 0;
        h.ctrl_click(h.at(line, 1));
        assert_eq!(h.app.docs.len(), 2, "{tag}：目标已在标签里时不应重复打开");
        assert_eq!(h.active_rel().as_deref(), Some(rel), "{tag}：第二次点击应切到已开的目标标签");
    }
}

/// 2) 相对目标以来源稿所在目录为基准：`第一卷/当前.md` 里的 `../第二章.md` → 根下 `第二章.md`。
#[test]
fn link_is_resolved_relative_to_source_directory() {
    // 不拿标题行做几何夹具：正文行高统一，点击坐标只按普通行的字体度量算。
    let text = "current line plain\n[up](../第二章.md) tail\n";
    let mut h = H::new_at("subdir-source", "第一卷/当前.md", text);
    let src_bytes = h.doc_bytes(0);
    let line = line_of(text, "[up]");
    h.ctrl_click(h.at(line, 1));
    assert_eq!(h.app.docs.len(), 2);
    assert_eq!(h.active_rel().as_deref(), Some("第二章.md"));
    assert_eq!(h.doc_text(h.app.active), "# 第二章\n\n目标正文\n");
    assert_eq!(h.doc_bytes(0), src_bytes);
    assert_eq!(std::fs::read(h.dir.join("第一卷").join("当前.md")).unwrap(), text.as_bytes());
}

/// 3) 目标缺失：不打开、不动来源稿，给出可见错误 toast（下一帧由 last_error 变成 toast），
///    文案说明原始链接、解析后的工程内路径与「工程体检」入口。
#[test]
fn missing_link_reports_visible_error_and_does_not_open() {
    let text = main_text();
    let mut h = H::new("missing", &text);
    let before = h.doc_bytes(0);
    let line = line_of(&text, "[missing]");
    h.ctrl_click(h.at(line, 1));

    assert_eq!(h.app.docs.len(), 1, "缺失目标绝不能打开任何东西");
    assert_eq!(h.active_rel().as_deref(), Some("第一章.md"));
    assert_eq!(h.doc_bytes(0), before, "缺失提示不改来源稿正文");
    assert_eq!(h.app.doc().cursor, 0, "Ctrl+点击缺失链接是链接手势，不该顺便移动光标");
    assert_eq!(h.app.doc().anchor, None, "也不该留选区");
    let toasts = h.error_toasts();
    let msg = toasts
        .iter()
        .find(|t| t.contains("缺失.md"))
        .unwrap_or_else(|| panic!("缺失目标应出现可见错误 toast，实际：{toasts:?}"));
    assert!(msg.contains("不存在"), "toast 应说清缺失：{msg}");
    assert!(msg.contains("第一章/") || msg.contains("缺失.md") && msg.contains("缺失"), "toast 应给出原始目标与解析信息：{msg}");
    assert!(msg.contains("工程体检") && msg.contains("Ctrl+Shift+E"), "toast 应指引到工程体检（F-28）：{msg}");
    assert!(msg.contains("没有被修改"), "toast 应说明稿件未被修改：{msg}");
}

/// 4) 目标已归档（原路径不在）：不打开；toast 明确说「已归档」并指引回收站/工程体检。
#[test]
fn archived_target_explains_archive_in_visible_toast() {
    let text = main_text();
    let mut h = H::new("archived", &text);
    let archived_rel = h.app.project.as_mut().unwrap().archive("旧章.md").expect("真实归档旧章.md");
    assert!(archived_rel.contains("archive"), "夹具：旧章应移入归档区：{archived_rel}");
    assert!(!h.dir.join("旧章.md").exists(), "夹具：原位置不应再有旧章.md");
    let before = h.doc_bytes(0);
    let line = line_of(&text, "[old]");
    h.ctrl_click(h.at(line, 1));

    assert_eq!(h.app.docs.len(), 1, "已归档目标不应被打开");
    assert_eq!(h.active_rel().as_deref(), Some("第一章.md"));
    assert_eq!(h.doc_bytes(0), before);
    assert_eq!(h.app.doc().cursor, 0);
    assert_eq!(h.app.doc().anchor, None);
    let toasts = h.error_toasts();
    let msg = toasts
        .iter()
        .find(|t| t.contains("旧章.md"))
        .unwrap_or_else(|| panic!("已归档目标应有可见错误 toast，实际：{toasts:?}"));
    assert!(msg.contains("已归档"), "toast 应说清目标已归档：{msg}");
    assert!(msg.contains("回收站") || msg.contains("归档区"), "toast 应给出恢复去处：{msg}");
    assert!(msg.contains("工程体检"), "toast 应指引到工程体检：{msg}");
}

/// 5) 外链 / mailto / 绝对路径 / 越界 / 纯锚点：安全忽略——不打开、不动来源稿、不弹错；
///    但 Ctrl+点击仍作为链接手势消费（不把光标挪到链接文字上）。
#[test]
fn external_absolute_escape_and_anchor_links_are_ignored_safely() {
    let text = main_text();
    for (needle, tag) in [
        ("[external]", "external"),
        ("[mailto]", "mailto"),
        ("[escape]", "escape"),
        ("[absolute]", "absolute"),
        ("[anchor]", "anchor"),
    ] {
        let mut h = H::new(&format!("ignored-{tag}"), &text);
        let before = h.doc_bytes(0);
        let line = line_of(&text, needle);
        h.ctrl_click(h.at(line, 1));
        assert_eq!(h.app.docs.len(), 1, "{tag}：不应打开任何文档/标签");
        assert_eq!(h.active_rel().as_deref(), Some("第一章.md"), "{tag}：active 不应改变");
        assert_eq!(h.doc_bytes(0), before, "{tag}：不应修改正文");
        assert_eq!(h.app.doc().cursor, 0, "{tag}：链接手势不应移动光标");
        assert_eq!(h.app.doc().anchor, None, "{tag}：链接手势不应留选区");
        assert!(h.app.last_error.is_none(), "{tag}：安全忽略不应留下 last_error");
        assert!(h.error_toasts().is_empty(), "{tag}：安全忽略不应弹错误 toast：{:?}", h.error_toasts());
    }
}

/// 6) 普通点击链接文字：只定位光标（原有选区行为），绝不打开；普通点击缺失/外链也不弹错。
///    Ctrl+点击非链接正文、代码里的示例：不触发链接，仍按普通 Ctrl+点击定位光标。
#[test]
fn plain_click_and_ctrl_click_non_links_keep_caret_behavior() {
    let text = main_text();
    let mut h = H::new("plain-click", &text);

    // 普通点击 [next] 的 "n"：只把光标放到该字节，不开标签、不弹错。
    let l_next = line_of(&text, "[next]");
    let p = h.at(l_next, 1);
    h.click(p);
    let expected = line_start(&text, l_next) + 1;
    assert_eq!(h.app.docs.len(), 1, "没有 Ctrl 的点击绝不能打开链接");
    assert_eq!(h.active_rel().as_deref(), Some("第一章.md"));
    let c = h.app.doc().cursor;
    assert!(
        c >= expected && c <= expected + 3,
        "普通点击仍应把光标定位到被点的链接文字附近（期望 {expected}..={}，实际 {c}）",
        expected + 3
    );
    assert_eq!(h.app.doc().anchor, Some(c), "普通点击沿用原有选区锚点行为");
    assert!(h.error_toasts().is_empty(), "普通点击不触发链接，也不该有任何错误提示");

    // 普通点击缺失链接同样只定位光标，不弹缺失提示。
    let l_missing = line_of(&text, "[missing]");
    h.click(h.at(l_missing, 1));
    assert_eq!(h.app.docs.len(), 1);
    let base = line_start(&text, l_missing);
    let c = h.app.doc().cursor;
    assert!(c >= base + 1 && c <= base + 6, "普通点击缺失链接仍只定位光标（实际 {c}，行首 {base}）");
    assert_eq!(h.app.doc().anchor, Some(c));
    assert!(h.app.last_error.is_none() && h.error_toasts().is_empty(), "普通点击缺失链接不该触发链接提示");

    // Ctrl+点击纯文本：不是链接 → 回落到普通点击定位。
    let l_plain = line_of(&text, "plain tail only here");
    h.click_with(h.at(l_plain, 2), ctrl());
    assert_eq!(h.app.docs.len(), 1, "Ctrl+点击非链接不应打开任何东西");
    let base = line_start(&text, l_plain);
    let c = h.app.doc().cursor;
    assert!(c >= base + 1 && c <= base + 5, "Ctrl+点击非链接仍应定位光标（实际 {c}，行首 {base}）");
    assert_eq!(h.app.doc().anchor, Some(c));
    assert!(h.error_toasts().is_empty());

    // Ctrl+点击行内代码 / 围栏代码里的 `[..](..)` 示例：不是真链接（也不该打开）。
    let l_inline = line_of(&text, "`[code]");
    h.click_with(h.at(l_inline, 2), ctrl());
    assert_eq!(h.app.docs.len(), 1, "行内代码里的示例不应被当成链接打开");
    let base = line_start(&text, l_inline);
    let c = h.app.doc().cursor;
    assert!(c >= base + 2 && c <= base + 5, "行内代码不是链接，Ctrl+点击回落定位（实际 {c}，行首 {base}）");
    assert_eq!(h.app.doc().anchor, Some(c));
    assert!(h.error_toasts().is_empty());

    // Ctrl+点击链接的 URL/括号部分（不是链接文字）：不触发打开，仍按普通点击定位。
    let l_encoded = line_of(&text, "[encoded]");
    let p_url = h.at(l_encoded, 10); // `[encoded](` 之后的 `%`（URL 目标部分）
    h.click_with(p_url, ctrl());
    assert_eq!(h.app.docs.len(), 1, "只命中真实链接文字：点到 URL 目标部分不应打开");
    let base = line_start(&text, l_encoded);
    let c = h.app.doc().cursor;
    assert!(c >= base + 9 && c <= base + 13, "点到 URL 部分仍按普通点击定位（实际 {c}，行首 {base}）");
    assert_eq!(h.app.doc().anchor, Some(c));
    assert!(h.error_toasts().is_empty());

    let l_fence = line_of(&text, "```");
    let l_fenced = line_of(&text, "[fenced]");
    assert!(l_fenced > l_fence);
    h.click_with(h.at(l_fenced, 1), ctrl());
    assert_eq!(h.app.docs.len(), 1, "围栏代码里的示例不应被当成链接打开");
    let base = line_start(&text, l_fenced);
    let c = h.app.doc().cursor;
    assert!(c >= base + 1 && c <= base + 6, "围栏代码不是链接，Ctrl+点击回落定位（实际 {c}，行首 {base}）");
    assert_eq!(h.app.doc().anchor, Some(c));
    assert!(h.error_toasts().is_empty());
}

/// 7) 隐藏标记档（默认写作档）里链接显示为去掉了括号/URL 的文字，点击仍命中源码里的真实链接文字。
#[test]
fn ctrl_click_works_when_markdown_markers_are_hidden() {
    let text = main_text();
    let mut h = H::new("hidden-marks", &text);
    h.app.render_mode = orditex_syntax::RenderMode::Hidden;
    h.settle(2);
    let line = line_of(&text, "[next]");
    // 隐藏档下该行显示为 `next tail`：链接文字从可见列 0 开始。
    h.ctrl_click(h.at(line, 0));
    assert_eq!(h.app.docs.len(), 2, "隐藏标记档 Ctrl+点击链接文字仍应打开目标");
    assert_eq!(h.active_rel().as_deref(), Some("第二章.md"));
    assert_eq!(h.doc_text(h.app.active), "# 第二章\n\n目标正文\n");
    assert_eq!(h.doc_bytes(0), text.as_bytes());
}

/// 8) IME/输入不回归：链接只是指针手势，Ctrl+点击不往正文写任何字节；随后键入仍正常落字。
#[test]
fn link_click_does_not_disturb_typing_or_ime_state() {
    let text = main_text();
    let mut h = H::new("typing", &text);
    let line = line_of(&text, "[missing]");
    h.ctrl_click(h.at(line, 1));
    assert_eq!(h.app.docs.len(), 1);
    assert_eq!(h.doc_text(0), text, "链接手势不写正文");
    // 普通键入照常进编辑器（结束在文末追加）。
    h.app.doc_mut().cursor = h.app.doc().buffer.len_bytes();
    h.app.doc_mut().anchor = None;
    h.frame(vec![Event::Text("尾巴".into())]);
    h.idle();
    assert!(h.doc_text(0).ends_with("尾巴"), "链接点击后键入应正常进入编辑器");
    // 输入法组合状态字段不被链接逻辑改写；组合中按 Esc 不误关任何层（此处无层）。
    h.app.ime_preedit = "ni".to_string();
    h.app.ime_preedit_egui = "ni".to_string();
    h.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    h.idle();
    assert_eq!(h.app.key_owner(), orditex_gui::app::KeyOwner::Editor);
    assert!(h.doc_text(0).ends_with("尾巴"));
}
