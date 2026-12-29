//! Regression coverage for editor typography controls and the unified project timeline UI.
#![cfg(windows)]

use std::path::{Path, PathBuf};

use egui::{Event, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::OrditexApp;
use orditex_gui::theme;
use orditex_store::{HistoryStore, Project};

const DT: f64 = 1.0 / 60.0;
const WIN_H: f32 = 800.0;

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    size: Vec2,
    mods: Modifiers,
}

impl H {
    fn new(width: f32, height: f32, text: &str) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().buffer = DocBuffer::from_text(text.to_string());
        app.doc_mut().show_welcome = false;
        let mut h = Self {
            ctx,
            app,
            t: 0.0,
            size: Vec2::new(width, height),
            mods: Modifiers::NONE,
        };
        h.idle();
        h.idle();
        h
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
        let mut out = self.frame(vec![]);
        for _ in 1..n {
            out = self.frame(vec![]);
        }
        out
    }
    fn tap(&mut self, key: Key) {
        let mods = Modifiers::NONE;
        let down = Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: mods,
        };
        self.frame(vec![down]);
        let up = Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: mods,
        };
        self.frame(vec![up]);
        self.idle();
    }
    fn key_chord(&mut self, mods: Modifiers, key: Key) {
        self.mods = mods;
        let down = Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: mods,
        };
        self.frame(vec![down]);
        let up = Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: mods,
        };
        self.frame(vec![up]);
        self.mods = Modifiers::NONE;
        self.idle();
    }
    fn click(&mut self, p: Pos2) {
        let down = Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![down]);
        let up = Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![up]);
        self.idle();
    }
    fn doc_text(&self) -> String {
        let d = self.app.doc();
        d.buffer.slice(0..d.buffer.len_bytes()).to_string()
    }
}

#[derive(Clone, Debug)]
struct PaintedText {
    text: String,
    pos: Pos2,
    size: Vec2,
    font_size: f32,
    family: String,
    spacing: f32,
    baseline: f32,
    galley: std::sync::Arc<egui::Galley>,
}
impl PaintedText {
    fn rect(&self) -> Rect {
        Rect::from_min_size(self.pos, self.size)
    }
}

fn collect_text(out: &FullOutput) -> Vec<PaintedText> {
    fn walk(s: &egui::Shape, acc: &mut Vec<PaintedText>) {
        match s {
            egui::Shape::Text(t) => {
                let g = &t.galley;
                let fmt = g
                    .job
                    .sections
                    .first()
                    .map(|s| s.format.clone())
                    .unwrap_or_default();
                let family = match &fmt.font_id.family {
                    egui::FontFamily::Name(n) => n.to_string(),
                    egui::FontFamily::Proportional => "proportional".into(),
                    egui::FontFamily::Monospace => "monospace".into(),
                };
                let baseline = g
                    .rows
                    .first()
                    .and_then(|r| r.glyphs.first())
                    .map(|gl| gl.pos.y)
                    .unwrap_or(g.size().y * 0.8);
                acc.push(PaintedText {
                    text: g.text().to_string(),
                    pos: t.pos,
                    size: g.size(),
                    font_size: fmt.font_id.size,
                    family,
                    spacing: fmt.extra_letter_spacing,
                    baseline,
                    galley: g.clone(),
                });
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, acc);
                }
            }
            _ => {}
        }
    }
    let mut acc = Vec::new();
    for c in &out.shapes {
        walk(&c.shape, &mut acc);
    }
    acc
}

fn text_rect(out: &FullOutput, label: &str) -> Option<Rect> {
    collect_text(out)
        .into_iter()
        .find(|p| p.text == label)
        .map(|p| p.rect())
}

fn all_text(out: &FullOutput) -> String {
    collect_text(out)
        .into_iter()
        .map(|p| p.text)
        .collect::<Vec<_>>()
        .join("\n")
}

fn work_root(tag: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../work/verify/f51-tests")
        .join(format!("{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn attach(h: &mut H, dir: &Path, rel: &str, text: &str) {
    h.app.project = Some(Project::open(dir).unwrap());
    let d = h.app.doc_mut();
    d.path = Some(dir.join(rel));
    d.title = rel.rsplit('/').next().unwrap_or(rel).to_string();
    d.buffer = DocBuffer::from_text(text.to_string());
    d.disk_hash = orditex_store::fnv1a64(text.as_bytes());
    d.disk_text_hash = None;
    d.dirty = false;
    d.readonly = false;
    d.locked = false;
    d.show_welcome = false;
    h.idle();
}

// ============================================================ typography

#[test]
fn line_spacing_reflows_every_row_and_line_numbers_share_the_body_baseline() {
    let mut h = H::new(1000.0, WIN_H, "第一行正文\n第二行正文\n第三行正文\n");
    h.app.config.line_spacing = 1.66;
    let out = h.settle(3);
    let rect = h.app.last_editor_rect;
    let body = |out: &FullOutput| -> Vec<PaintedText> {
        collect_text(out)
            .into_iter()
            .filter(|p| {
                p.rect().intersects(rect)
                    && ["第一行正文", "第二行正文", "第三行正文"].contains(&p.text.as_str())
            })
            .collect()
    };
    let rows = body(&out);
    assert_eq!(
        rows.len(),
        3,
        "three body rows painted: {:?}",
        rows.iter().map(|p| &p.text).collect::<Vec<_>>()
    );
    let default_step = rows[1].pos.y - rows[0].pos.y;
    assert!(
        default_step > rows[0].size.y,
        "default 1.66 spacing gives leading: step={default_step} glyph_row={}",
        rows[0].size.y
    );
    assert!((rows[1].pos.y - rows[0].pos.y - (rows[2].pos.y - rows[1].pos.y)).abs() < 0.05);
    // Line numbers: same baseline as the actual body glyph of their row (not centred independently).
    for (i, row) in rows.iter().enumerate() {
        let num_text = format!("{}", i + 1);
        let nums: Vec<PaintedText> = collect_text(&out)
            .into_iter()
            .filter(|p| p.text == num_text && p.rect().intersects(rect) && p.font_size < 13.0)
            .collect();
        assert_eq!(nums.len(), 1, "one gutter number {num_text}: {nums:?}");
        let body_baseline = row.pos.y + row.baseline;
        let num_baseline = nums[0].pos.y + nums[0].baseline;
        assert!(
            (body_baseline - num_baseline).abs() < 0.51,
            "row {} number baseline {num_baseline} vs body {body_baseline}",
            i + 1
        );
    }
    // Change the live preference: heights, ys prefix sums, paint and gutter must all follow.
    h.app.config.line_spacing = 2.4;
    let out = h.settle(3);
    let rows2 = body(&out);
    assert_eq!(rows2.len(), 3);
    let wide_step = rows2[1].pos.y - rows2[0].pos.y;
    assert!(
        wide_step > default_step * 1.3,
        "2.4 spacing must be visibly taller than 1.66: {default_step} -> {wide_step}"
    );
    assert!(
        (wide_step / default_step - 2.4 / 1.66).abs() < 0.08,
        "ratio follows configured spacing: {wide_step}/{default_step}"
    );
    for (i, row) in rows2.iter().enumerate() {
        let num = collect_text(&out)
            .into_iter()
            .find(|p| {
                p.text == format!("{}", i + 1) && p.rect().intersects(rect) && p.font_size < 13.0
            })
            .unwrap();
        assert!(
            ((row.pos.y + row.baseline) - (num.pos.y + num.baseline)).abs() < 0.51,
            "gutter baseline drifted after spacing change"
        );
    }
}

#[test]
fn letter_spacing_is_applied_to_drawn_runs_and_to_wrapping() {
    let text = "甲乙丙丁戊己庚辛壬癸".repeat(18); // 180 CJK glyphs, one long logical line
    let mut h = H::new(900.0, 720.0, &text);
    h.app.wrap = true;
    h.app.config.letter_spacing = 0.0;
    let out = h.settle(3);
    let rect = h.app.last_editor_rect;
    let rows = |out: &FullOutput| -> Vec<PaintedText> {
        collect_text(out)
            .into_iter()
            .filter(|p| {
                p.rect().intersects(rect)
                    && p.font_size > 13.0
                    && p.font_size < 17.0
                    && p.text.chars().all(|c| "甲乙丙丁戊己庚辛壬癸".contains(c))
            })
            .collect()
    };
    let narrow = rows(&out);
    assert!(
        narrow.len() >= 2,
        "long CJK line must soft-wrap into several rows: {}",
        narrow.len()
    );
    assert!(
        narrow.iter().all(|p| p.spacing.abs() < 0.01),
        "default letter spacing is zero"
    );
    h.app.config.letter_spacing = 4.0;
    let out = h.settle(3);
    let wide = rows(&out);
    assert!(
        wide.len() > narrow.len(),
        "wider tracking must reduce glyphs per row: {} -> {} rows",
        narrow.len(),
        wide.len()
    );
    assert!(
        wide.iter().all(|p| (p.spacing - 4.0).abs() < 0.01),
        "every painted run carries the configured spacing: {:?}",
        wide.iter().map(|p| p.spacing).collect::<Vec<_>>()
    );
    let chars_per_row = |rs: &[PaintedText]| rs[0].text.chars().count();
    assert!(
        chars_per_row(&wide) < chars_per_row(&narrow),
        "first wrapped row holds fewer glyphs with +4pt tracking: {} -> {}",
        chars_per_row(&narrow),
        chars_per_row(&wide)
    );
    assert_eq!(
        wide.iter().map(|p| p.text.chars().count()).sum::<usize>(),
        text.chars().count(),
        "no text lost or duplicated across wrapped rows"
    );
    // Fixed (unwrapped) mode keeps one row but still draws with the tracking.
    h.app.config.letter_spacing = 1.5;
    h.app.wrap = false;
    let out = h.settle(3);
    let one = rows(&out);
    assert_eq!(one.len(), 1);
    assert!((one[0].spacing - 1.5).abs() < 0.01);
    assert_eq!(one[0].text, text);
}

#[test]
fn base_weight_and_markdown_bold_stack_as_synthetic_passes() {
    use orditex_syntax::RenderMode;
    let mut h = H::new(1000.0, WIN_H, "普通文字\n**强调文字**\n");
    h.app.render_mode = RenderMode::Hidden;
    h.app.config.font_weight = 400;
    let out = h.settle(3);
    let rect = h.app.last_editor_rect;
    let copies = |out: &FullOutput, needle: &str| -> Vec<PaintedText> {
        collect_text(out)
            .into_iter()
            .filter(|p| {
                p.rect().intersects(rect)
                    && p.text == needle
                    && p.font_size > 13.0
                    && p.font_size < 17.0
            })
            .collect()
    };
    let plain = copies(&out, "普通文字");
    let strong = copies(&out, "强调文字");
    assert_eq!(plain.len(), 1, "regular weight paints one crisp pass");
    assert!(
        strong.len() >= 4,
        "Markdown bold paints base + offset passes even at regular base weight: {}",
        strong.len()
    );
    let spread = |v: &[PaintedText]| -> f32 {
        let min = v.iter().map(|p| p.pos.x).fold(f32::INFINITY, f32::min);
        let max = v.iter().map(|p| p.pos.x).fold(f32::NEG_INFINITY, f32::max);
        max - min
    };
    assert!(
        spread(&strong) > 0.2,
        "strong run is visibly thickened: spread={}",
        spread(&strong)
    );
    // Raise the independent base weight to the heaviest level: plain text now thickens too, and
    // Markdown strong on top is still heavier than plain at the same base weight.
    h.app.config.font_weight = 900;
    let out = h.settle(3);
    let plain9 = copies(&out, "普通文字");
    let strong9 = copies(&out, "强调文字");
    assert!(
        plain9.len() >= 4,
        "heavy base weight thickens all body text: {}",
        plain9.len()
    );
    assert!(
        spread(&plain9) > 0.6,
        "heavy base spread={}",
        spread(&plain9)
    );
    assert!(
        spread(&strong9) > spread(&plain9) + 0.15,
        "Markdown bold stacks above base weight: plain={} strong={}",
        spread(&plain9),
        spread(&strong9)
    );
    // Mid weight sits strictly between regular and heaviest: real intermediate levels, not a boolean.
    h.app.config.font_weight = 600;
    let out = h.settle(2);
    let mid = copies(&out, "普通文字");
    assert!(
        spread(&mid) > 0.05 && spread(&mid) < spread(&plain9),
        "weight 600 between 400 and 900: {}",
        spread(&mid)
    );
}

#[test]
fn typography_config_sanitizes_hostile_values() {
    let mut c = orditex_gui::config::Config::default();
    c.font_weight = 451;
    c.line_spacing = f32::NAN;
    c.letter_spacing = 999.0;
    c.timeline_major_minutes = 0;
    c.timeline_keep_recent = 0;
    c.sanitize();
    assert_eq!(c.font_weight, 500, "rounded to a supported hundred");
    assert!(
        (c.line_spacing - 1.66).abs() < 1e-6,
        "NaN falls back to default"
    );
    assert_eq!(c.letter_spacing, 16.0, "absurd spacing clamped");
    assert_eq!(c.timeline_major_minutes, 1);
    assert_eq!(c.timeline_keep_recent, 1);
    c.font_weight = 50;
    c.sanitize();
    assert_eq!(c.font_weight, 400);
    c.line_spacing = 100.0;
    c.sanitize();
    assert!((c.line_spacing - 3.5).abs() < 1e-6);
}

// ============================================================ timeline UI

#[test]
fn timeline_window_shows_three_panes_diff_and_confirms_overwrite_restore_delete() {
    let root = work_root("timeline-ui");
    let old = "第一行正文\n旧句子需要保留\n";
    let new = "第一行正文\n新句子已经写下\n";
    std::fs::write(root.join("甲.md"), old).unwrap();
    std::fs::write(root.join("乙.md"), "乙文档正文\n").unwrap();
    Project::create(&root, "时间轴验收").unwrap();
    let store = HistoryStore::new(&root);
    let manual = store.create_major(Some("手动".into())).unwrap();
    std::fs::write(root.join("甲.md"), new).unwrap();
    let auto = store.capture_doc_with("甲.md", 300).unwrap().unwrap();
    assert!(manual.major && manual.manual && !auto.major && !auto.manual);

    let mut h = H::new(1320.0, 860.0, new);
    attach(&mut h, &root, "甲.md", new);
    h.app.timeline_open = true;
    let out = h.settle(10);
    let txt = all_text(&out);
    for want in [
        "快照时间轴",
        "工程级内容寻址历史",
        "甲.md",
        "乙.md",
        "修订点",
        "手动快照",
        "与当前稿一致",
    ] {
        assert!(txt.contains(want), "timeline missing {want:?}:\n{txt}");
    }
    // Select the older manual version by clicking its title in the list.
    let row_title = collect_text(&out)
        .into_iter()
        .find(|p| {
            p.text.starts_with("手动快照")
                && p.rect()
                    .intersects(Rect::from_min_size(Pos2::ZERO, Vec2::new(700.0, 860.0)))
        })
        .expect("manual row text");
    h.click(row_title.rect().center());
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(
        txt.contains("旧句子需要保留") && txt.contains("新句子已经写下"),
        "diff should show old and new lines:\n{txt}"
    );
    assert!(
        txt.contains("- 旧句子需要保留") && txt.contains("+ 新句子已经写下"),
        "diff prefixes carry add/delete semantics:\n{txt}"
    );

    // Right-click a version row opens the context menu (preview / restore / overwrite / delete).
    let row = collect_text(&out)
        .into_iter()
        .find(|p| {
            p.text.starts_with("修订点")
                && p.rect()
                    .intersects(Rect::from_min_size(Pos2::ZERO, Vec2::new(700.0, 860.0)))
        })
        .expect("auto row text")
        .rect()
        .center();
    h.frame(vec![Event::PointerMoved(row)]);
    let down = Event::PointerButton {
        pos: row,
        button: PointerButton::Secondary,
        pressed: true,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![down]);
    let up = Event::PointerButton {
        pos: row,
        button: PointerButton::Secondary,
        pressed: false,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![up]);
    let out = h.settle(3);
    let menu_txt = all_text(&out);
    for want in ["打开预览", "还原到工程…", "覆盖当前稿…", "删除此版本…"] {
        assert!(
            menu_txt.contains(want),
            "context menu missing {want}:\n{menu_txt}"
        );
    }
    h.tap(Key::Escape);
    // Re-select manual version (right click moved selection to the auto revision).
    let out = h.settle(3);
    let manual_title = collect_text(&out)
        .into_iter()
        .find(|p| p.text.starts_with("手动快照") && p.pos.x > 180.0 && p.pos.x < 620.0)
        .expect("manual row after menu")
        .rect()
        .center();
    h.click(manual_title);
    let out = h.settle(3);
    assert!(all_text(&out).contains("旧句子需要保留"));

    // ---- overwrite current draft: first click only asks; second confirmation applies.
    let btn = text_rect(&out, "覆盖当前稿…").expect("overwrite button");
    h.click(btn.center());
    let out = h.settle(4);
    assert!(
        all_text(&out).contains("确认覆盖当前稿"),
        "{}",
        all_text(&out)
    );
    assert_eq!(
        h.doc_text(),
        new,
        "opening confirmation must not change the draft"
    );
    assert_eq!(std::fs::read_to_string(root.join("甲.md")).unwrap(), new);
    let confirm = collect_text(&out)
        .into_iter()
        .filter(|p| p.text == "确认覆盖当前稿")
        .max_by(|a, b| a.pos.y.partial_cmp(&b.pos.y).unwrap())
        .expect("confirm overwrite button");
    h.click(confirm.rect().center());
    let out = h.settle(4);
    assert_eq!(
        h.doc_text(),
        old,
        "confirmed overwrite replaces in-memory text"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("甲.md")).unwrap(),
        new,
        "disk is untouched until save"
    );
    assert!(h.app.doc().dirty, "draft is dirty after overwrite");
    assert!(
        all_text(&out).contains("Ctrl+Z"),
        "status explains undo/save:\n{}",
        all_text(&out)
    );
    // Ctrl+Z really undoes the overwrite.
    h.key_chord(
        Modifiers {
            ctrl: true,
            command: true,
            ..Modifiers::NONE
        },
        Key::Z,
    );
    h.settle(2);
    assert_eq!(h.doc_text(), new, "Ctrl+Z restores the pre-overwrite draft");

    // ---- restore project: unsaved edits block; then a clean restore succeeds after confirmation.
    h.app.doc_mut().dirty = true;
    let out = h.settle(2);
    let btn = text_rect(&out, "还原到工程…").expect("restore button");
    h.click(btn.center());
    let out = h.settle(4);
    assert!(all_text(&out).contains("确认还原到工程"));
    let confirm = collect_text(&out)
        .into_iter()
        .find(|p| p.text == "确认还原")
        .expect("confirm restore button");
    h.click(confirm.rect().center());
    let out = h.settle(6);
    let status = all_text(&out);
    assert!(
        status.contains("没有还原") && status.contains("未保存"),
        "dirty draft must block project restore:\n{status}"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("甲.md")).unwrap(),
        new,
        "disk untouched by blocked restore"
    );
    assert_eq!(
        store.list().unwrap().len(),
        2,
        "blocked restore creates no version"
    );
    // Make the draft clean again (content already equals disk) and retry.
    h.app.doc_mut().dirty = false;
    let out = h.settle(2);
    let btn = text_rect(&out, "还原到工程…").expect("restore button again");
    h.click(btn.center());
    let out = h.settle(3);
    let confirm = collect_text(&out)
        .into_iter()
        .find(|p| p.text == "确认还原")
        .expect("confirm restore button again");
    h.click(confirm.rect().center());
    let out = h.settle(8);
    let status = all_text(&out);
    assert!(
        status.contains("已还原到版本") && status.contains(&manual.id),
        "restore success status:\n{status}"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("甲.md")).unwrap(),
        old,
        "disk restored to manual snapshot"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("乙.md")).unwrap(),
        "乙文档正文\n",
        "other docs in target kept"
    );
    assert_eq!(
        h.doc_text(),
        old,
        "clean open tab reloaded from restored disk"
    );
    assert!(!h.app.doc().dirty, "reloaded tab is clean");
    let list = store.list().unwrap();
    assert_eq!(list.len(), 3, "restore adds a protective safety version");
    let safety = list.last().unwrap();
    assert_eq!(safety.label.as_deref(), Some("恢复前自动"));
    assert!(safety.manual && safety.major, "safety point is protected");
    assert_eq!(
        String::from_utf8(store.read_doc(&safety.id, "甲.md").unwrap().unwrap()).unwrap(),
        new,
        "safety keeps pre-restore disk text"
    );

    // ---- delete version requires confirmation; cancel keeps it, confirm removes it.
    let out = h.settle(2);
    let btn = text_rect(&out, "删除版本…").expect("delete button");
    h.click(btn.center());
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(txt.contains("确认删除版本") && txt.contains("不可撤销"));
    assert_eq!(
        store.list().unwrap().len(),
        3,
        "delete dialog alone removes nothing"
    );
    // Cancel first.
    let cancel = collect_text(&out)
        .into_iter()
        .find(|p| p.text == "取消")
        .expect("cancel button");
    h.click(cancel.rect().center());
    let out = h.settle(3);
    assert_eq!(store.list().unwrap().len(), 3, "cancel keeps the version");
    let btn = text_rect(&out, "删除版本…").expect("delete button again");
    h.click(btn.center());
    let out = h.settle(3);
    // The confirm button label is exactly "删除" (the title is "确认删除版本").
    let del = collect_text(&out)
        .into_iter()
        .find(|p| p.text == "删除")
        .expect("confirm delete button");
    let selected_before = store.list().unwrap();
    assert_eq!(selected_before.len(), 3);
    h.click(del.rect().center());
    let out = h.settle(6);
    let after = store.list().unwrap();
    assert_eq!(
        after.len(),
        2,
        "confirmed delete removes exactly one version"
    );
    assert!(all_text(&out).contains("已删除版本"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn font_dropdown_filters_by_typed_query_and_enter_selects_the_match() {
    let mut h = H::new(1280.0, 900.0, "正文预览\n");
    h.app.prefs_open = true;
    h.ctx
        .data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), 1u8));
    let out = h.settle(8);
    let txt = all_text(&out);
    assert!(
        txt.contains("字体与字号")
            && txt.contains("基础字重")
            && txt.contains("行距")
            && txt.contains("字距"),
        "typography controls not rendered:\n{txt}"
    );
    for label in ["常规", "中等", "半粗", "粗", "很粗", "特粗"] {
        assert!(txt.contains(label), "weight label {label} missing");
    }
    let anchor = h
        .ctx
        .read_response(egui::Id::new(("font_select", "font_cjk")))
        .expect("CJK font control")
        .rect;
    h.click(anchor.center());
    assert!(
        h.ctx
            .data(|d| d.get_temp::<String>(egui::Id::new("orditex_timeline_ui_v2")))
            .is_none(),
        "sanity: timeline state separate"
    );
    h.frame(vec![Event::Text("hanyi".into())]);
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(
        txt.contains("hanyi▏") || txt.contains("hanyi"),
        "typed filter query should be visible in the control:\n{txt}"
    );
    assert!(
        txt.contains("HanYiQiHei") || txt.contains("汉仪旗黑"),
        "filtered rows should contain the Hanyi family:\n{txt}"
    );
    assert!(
        !txt.contains("Bahnhof") && !txt.contains("Bookshelf"),
        "non-matching fonts hidden while filtering"
    );
    h.tap(Key::Enter);
    let _ = h.settle(3);
    let picked = h.app.config.font_cjk.to_lowercase();
    assert!(
        picked.contains("hanyi") || picked.contains("qihei"),
        "Enter chooses the filtered Hanyi option, got {picked}"
    );
    // Live typography controls update config + real editor rows (weight button, line-spacing slider keys).
    let out = h.settle(2);
    let heavy = text_rect(&out, "特粗").expect("heavy weight button");
    h.click(heavy.center());
    let _ = h.settle(2);
    assert_eq!(h.app.config.font_weight, 900);
    let _ = std::fs::remove_dir_all(work_root("font-filter"));
}
