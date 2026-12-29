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
    h.app.config.cjk_letter_spacing = 0.0;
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
    h.app.config.cjk_letter_spacing = 4.0;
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
    h.app.config.cjk_letter_spacing = 1.5;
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
    // Weight is a continuous number like font size: arbitrary values such as 437 / 451 are not snapped
    // to hundreds and produce monotonically different synthetic radii.
    h.app.config.font_weight = 437;
    let out = h.settle(3);
    let w437 = spread(&copies(&out, "普通文字"));
    h.app.config.font_weight = 451;
    let out = h.settle(3);
    let w451 = spread(&copies(&out, "普通文字"));
    h.app.config.font_weight = 600;
    let out = h.settle(3);
    let w600 = spread(&copies(&out, "普通文字"));
    assert!(w437 > 0.02 && w437 < w451, "437 must be lighter than 451: {w437} vs {w451}");
    assert!(w451 < w600 && w600 < spread(&plain9), "continuous order 451 < 600 < 900: {w451}, {w600}, {}", spread(&plain9));
    assert_eq!(h.app.config.font_weight, 600, "arbitrary intermediate weights stay stored as typed, not snapped");
}

#[test]
fn typography_config_sanitizes_hostile_values() {
    let mut c = orditex_gui::config::Config::default();
    c.font_weight = 451;
    c.line_spacing = f32::NAN;
    c.cjk_letter_spacing = 999.0;
    c.latin_letter_spacing = -99.0;
    c.latin_word_spacing = 100.0;
    c.timeline_major_minutes = 0;
    c.timeline_keep_recent = 0;
    c.sanitize();
    assert_eq!(c.font_weight, 451, "measurable weight stays as entered");
    assert!((c.line_spacing - 1.66).abs() < 1e-6, "NaN falls back to default");
    assert_eq!(c.cjk_letter_spacing, 16.0, "absurd CJK spacing clamped");
    assert_eq!(c.latin_letter_spacing, -2.0, "Latin spacing clamped separately");
    assert_eq!(c.latin_word_spacing, 24.0, "word spacing clamped separately");
    assert_eq!(c.timeline_major_minutes, 1);
    assert_eq!(c.timeline_keep_recent, 1);
    c.font_weight = 50;
    c.sanitize();
    assert_eq!(c.font_weight, 400);
    c.font_weight = 999;
    c.sanitize();
    assert_eq!(c.font_weight, 900);
    c.line_spacing = 100.0;
    c.sanitize();
    assert!((c.line_spacing - 3.5).abs() < 1e-6);
    // Old single global letter_spacing key migrates into the CJK tracking field.
    let old: orditex_gui::config::Config = serde_json::from_str(r#"{"letter_spacing":2.5}"#).unwrap();
    assert_eq!(old.cjk_letter_spacing, 2.5);
    assert_eq!(old.latin_letter_spacing, 0.0);
    assert_eq!(old.latin_word_spacing, 0.0);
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

fn section_spacings(p: &PaintedText) -> Vec<(String, f32)> {
    p.galley
        .job
        .sections
        .iter()
        .map(|sec| (p.galley.job.text[sec.byte_range.clone()].to_string(), sec.format.extra_letter_spacing))
        .collect()
}

#[test]
fn cjk_and_latin_tracking_are_independent_and_word_spacing_only_moves_english_spaces() {
    let text = "中文测试 English words here 中文继续\n";
    let mut h = H::new(1100.0, WIN_H, text);
    h.app.wrap = false;
    h.app.config.cjk_letter_spacing = 0.0;
    h.app.config.latin_letter_spacing = 0.0;
    h.app.config.latin_word_spacing = 0.0;
    let out = h.settle(3);
    let rect = h.app.last_editor_rect;
    let row = |out: &FullOutput| -> PaintedText {
        collect_text(out)
            .into_iter()
            .find(|p| p.rect().intersects(rect) && p.text.starts_with("中文测试") && p.font_size > 13.0 && p.font_size < 17.0)
            .expect("mixed body row")
    };
    let base = row(&out);
    assert_eq!(base.text, "中文测试 English words here 中文继续", "default draws the original text with no synthetic glyphs");
    let w0 = base.size.x;

    // 1) Chinese tracking only: only Han/full-width sections receive spacing; English letters and spaces stay 0.
    h.app.config.cjk_letter_spacing = 4.0;
    let out = h.settle(3);
    let cjk = row(&out);
    let wc = cjk.size.x;
    assert!(wc > w0 + 20.0, "CJK tracking widens the Han sections (6 gaps x 4pt): {w0} -> {wc}");
    let secs = section_spacings(&cjk);
    assert!(secs.iter().filter(|(t, _)| t.contains('中') || t.contains('文')).all(|(_, sp)| (*sp - 4.0).abs() < 0.01), "Han runs use CJK tracking: {secs:?}");
    for (t, sp) in &secs {
        if t.chars().any(|c| c.is_ascii_alphanumeric()) {
            assert!(sp.abs() < 0.01, "ASCII letters in {t:?} must NOT be spread by CJK tracking (got {sp})");
        }
        if t.chars().all(|c| c == ' ' || c == '\u{200B}') {
            assert!(sp.abs() < 0.01, "spaces stay untouched by CJK tracking: {secs:?}");
        }
    }
    // English word widths are identical to baseline: measure the painted English run in isolation.
    let mut h_en = H::new(1100.0, WIN_H, "English words here\n");
    h_en.app.config.cjk_letter_spacing = 0.0;
    let out_en0 = h_en.settle(3);
    let rect_en = h_en.app.last_editor_rect;
    let en0 = collect_text(&out_en0).into_iter().find(|p| p.rect().intersects(rect_en) && p.text == "English words here").unwrap().size.x;
    h_en.app.config.cjk_letter_spacing = 8.0;
    let out_en1 = h_en.settle(3);
    let en1 = collect_text(&out_en1).into_iter().find(|p| p.rect().intersects(rect_en) && p.text == "English words here").unwrap().size.x;
    assert!((en1 - en0).abs() < 0.01, "changing Chinese tracking must not change pure-English layout: {en0} -> {en1}");

    // 2) Latin tracking only: English letters inside words spread; Han sections and spaces stay 0.
    h.app.config.cjk_letter_spacing = 0.0;
    h.app.config.latin_letter_spacing = 2.0;
    let out = h.settle(3);
    let lat = row(&out);
    assert!(lat.size.x > w0 + 20.0, "Latin tracking widens English words (13 inner gaps x 2pt): {w0} -> {}", lat.size.x);
    let secs = section_spacings(&lat);
    for (t, sp) in &secs {
        if t.chars().any(|c| c.is_ascii_alphanumeric()) {
            assert!((sp - 2.0).abs() < 0.01, "English word run {t:?} uses Latin tracking, got {sp}");
        } else if t.chars().any(|c| is_cjk_test(c)) {
            assert!(sp.abs() < 0.01, "Han run {t:?} must NOT be spread by Latin tracking (got {sp})");
        }
    }
    // Pure Chinese width unchanged by Latin tracking.
    let mut h_zh = H::new(1100.0, WIN_H, "中文测试继续排版\n");
    let out_z0 = h_zh.settle(3);
    let rect_z = h_zh.app.last_editor_rect;
    let z0 = collect_text(&out_z0).into_iter().find(|p| p.rect().intersects(rect_z) && p.text == "中文测试继续排版").unwrap().size.x;
    h_zh.app.config.latin_letter_spacing = 8.0;
    let out_z1 = h_zh.settle(3);
    let z1 = collect_text(&out_z1).into_iter().find(|p| p.rect().intersects(rect_z) && p.text == "中文测试继续排版").unwrap().size.x;
    assert!((z1 - z0).abs() < 0.01, "changing Latin tracking must not move Chinese text: {z0} -> {z1}");

    // 3) Word spacing only: spaces get a zero-width sentinel + spacing; letters keep ZERO tracking and do not split.
    h.app.config.latin_letter_spacing = 0.0;
    h.app.config.latin_word_spacing = 6.0;
    let out = h.settle(3);
    let word = row(&out);
    let ww = word.size.x;
    assert!(ww > w0 + 20.0, "word spacing widens the four English word gaps: {w0} -> {ww}");
    assert!(ww < w0 + 30.0, "only the 4 spaces grow (4 x 6pt expected): {w0} -> {ww}");
    assert_eq!(word.text.matches('\u{200B}').count(), 4, "one zero-width sentinel per word gap, only when word spacing is non-zero: {:?}", word.text);
    let secs = section_spacings(&word);
    let mut gaps = 0;
    for (t, sp) in &secs {
        if t == " \u{200B}" {
            gaps += 1;
            assert!((sp - 6.0).abs() < 0.01, "word gap uses word spacing only: {sp}");
        } else if t.chars().any(|c| c.is_ascii_alphanumeric()) {
            assert!(sp.abs() < 0.01, "word spacing must not add tracking inside {t:?}: {sp}");
        }
    }
    assert_eq!(gaps, 4, "four word-gap sections");
    // Word-spacing does not touch Chinese-only width either.
    let mut h_z = H::new(1100.0, WIN_H, "中文测试继续排版\n");
    let o0 = h_z.settle(3);
    let w_z0 = collect_text(&o0).into_iter().find(|p| p.rect().intersects(h_z.app.last_editor_rect) && p.text == "中文测试继续排版").unwrap().size.x;
    h_z.app.config.latin_word_spacing = 16.0;
    let o1 = h_z.settle(3);
    let w_z1 = collect_text(&o1).into_iter().find(|p| p.rect().intersects(h_z.app.last_editor_rect) && p.text == "中文测试继续排版").unwrap().size.x;
    assert!((w_z1 - w_z0).abs() < 0.01, "word spacing is an English-only concept: {w_z0} -> {w_z1}");
    // Zero resets to exact original layout/text again.
    h.app.config.latin_word_spacing = 0.0;
    let out = h.settle(3);
    let reset = row(&out);
    assert_eq!(reset.text, base.text);
    assert!((reset.size.x - w0).abs() < 0.01, "zero word spacing restores exact width");
}
fn is_cjk_test(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x9FFF | 0xF900..=0xFAFF)
}

#[test]
fn font_dropdown_filters_by_typed_query_and_enter_selects_the_match() {
    let mut h = H::new(1280.0, 900.0, "正文预览\n");
    h.app.prefs_open = true;
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), 1u8));
    let out = h.settle(8);
    let txt = all_text(&out);
    for want in ["字体与字号", "字体", "正文排版", "中文字体", "英文字体", "正文字号", "基础字重", "行距", "中文字距", "英文字距", "英文词距", "默认"] {
        assert!(txt.contains(want), "typography controls missing {want}:\n{txt}");
    }
    for gone in ["常规", "特粗", "半粗"] { assert!(!txt.contains(gone), "weight should be a numeric slider, not named presets: {gone}"); }
    let anchor = h.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).expect("CJK font control").rect;
    // Single click only opens the list. Typing at this stage must NOT filter (the user asked for double-click to type).
    h.click(anchor.center());
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(txt.contains("双击输入"), "opened dropdown should hint the double-click input affordance:\n{txt}");
    h.frame(vec![Event::Text("zzzz".into())]);
    let out = h.settle(2);
    let txt = all_text(&out);
    assert!(!txt.contains("zzzz"), "single-open list ignores typing until the field is double-clicked:\n{txt}");
    assert!(txt.contains("Arial"), "full list is still shown:\n{txt}");
    drop(h);

    // Fresh session: double-click the field → it becomes a filter input and keeps the dropdown open.
    let mut h = H::new(1280.0, 900.0, "正文预览\n");
    h.app.prefs_open = true;
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), 1u8));
    let _ = h.settle(8);
    let anchor = h.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).expect("CJK font control").rect;
    h.click(anchor.center());
    h.click(anchor.center());
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(txt.contains("输入字体名或拼音"), "double-click should enter filter mode with a visible input placeholder:\n{txt}");
    // Pinyin full spelling WITHOUT tones filters Chinese-named fonts (华文... → huawen...).
    h.frame(vec![Event::Text("huawen".into())]);
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(txt.contains("huawen▏"), "typed pinyin appears in the filter field:\n{txt}");
    assert!(txt.contains("华文中宋") && txt.contains("华文楷体"), "pinyin 'huawen' should surface Chinese-named fonts:\n{txt}");
    assert!(!txt.contains("Arial") && !txt.contains("Bookshelf"), "non-matching rows are hidden:\n{txt}");
    h.tap(Key::Enter);
    let _ = h.settle(3);
    let picked = h.app.config.font_cjk.clone();
    let chosen = orditex_gui::fonts::selectable_font_files().into_iter().find(|(_, p)| p.to_string_lossy() == picked).map(|(n, _)| n).unwrap_or_default();
    assert!(chosen.contains("华文"), "Enter adopts the filtered Chinese-named font, got {chosen:?} ({picked})");
    // Case file name is still available for the Latin role; pinyin filter also works for Latin role via shared library.
    let out = h.settle(2);
    assert!(all_text(&out).contains("华文"), "selected friendly name is shown");
    let _ = std::fs::remove_dir_all(work_root("font-filter"));
    drop(h);
    // Fresh session for pinyin INITIALS: h y q h → 汉仪旗黑; Backspace edits the query; Esc closes only the dropdown.
    let mut h = H::new(1280.0, 900.0, "正文预览\n");
    h.app.prefs_open = true;
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), 1u8));
    let _ = h.settle(8);
    let anchor = h.ctx.read_response(egui::Id::new(("font_select", "font_cjk"))).expect("CJK font control again").rect;
    h.click(anchor.center());
    h.click(anchor.center());
    let _ = h.settle(2);
    h.frame(vec![Event::Text("hyqh".into())]);
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(txt.contains("hyqh▏"), "pinyin initials appear in the filter field:\n{txt}");
    assert!(txt.contains("汉仪旗黑") || txt.contains("HanYiQiHei"), "pinyin initials 'hyqh' should find 汉仪旗黑:\n{txt}");
    assert!(!txt.contains("华文中宋") && !txt.contains("Arial"), "non-matching rows hidden for initials query:\n{txt}");
    // Backspace removes the last initial and still filters (hyq → 汉仪旗黑 remains a prefix match).
    let bs_down = Event::Key { key: Key::Backspace, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    let bs_up = Event::Key { key: Key::Backspace, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE };
    h.frame(vec![bs_down, bs_up]);
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(txt.contains("hyq▏"), "Backspace edits the filter query:\n{txt}");
    h.tap(Key::Escape);
    let _ = h.settle(2);
    assert!(h.app.prefs_open, "Esc closes only the font dropdown, not Preferences");
    let _ = std::fs::remove_dir_all(work_root("font-filter"));
}

// ============================================================ preferences: blocks, scoped defaults, help bubbles

fn open_prefs_at(h: &mut H, page: u8) -> FullOutput {
    h.app.prefs_open = true;
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::new("f43_prefs_page"), page));
    h.settle(10)
}

#[test]
fn block_defaults_restore_only_their_block_or_current_page() {
    let mut h = H::new(1280.0, 950.0, "正文预览\n");
    let valid_font = orditex_gui::fonts::selectable_font_files().into_iter().next().map(|(_, p)| p.to_string_lossy().into_owned()).unwrap_or_default();
    {
        let c = &mut h.app.config;
        c.font_cjk = valid_font.clone();
        c.font_latin = valid_font.clone();
        c.zoom = 1.4; c.font_weight = 650; c.line_spacing = 2.06;
        c.cjk_letter_spacing = 2.0; c.latin_letter_spacing = 1.5; c.latin_word_spacing = 4.0;
        c.timeline_major_minutes = 42; c.theme_preset = "qingci".into();
    }
    h.app.zoom = 1.4;
    let out = open_prefs_at(&mut h, 1);
    let txt = all_text(&out);
    for want in ["字体", "正文排版", "默认"] { assert!(txt.contains(want), "fonts page blocks missing {want}:\n{txt}"); }
    // --- block: fonts-family → only font choices reset
    let r = h.ctx.read_response(egui::Id::new(("prefs_block_default", "fonts-family"))).expect("fonts-family default button").rect;
    h.click(r.center());
    let _ = h.settle(3);
    let c = &h.app.config;
    assert!(c.font_cjk.is_empty() && c.font_latin.is_empty(), "font block default returns both roles to Auto");
    assert_eq!((c.zoom, c.font_weight, c.line_spacing, c.cjk_letter_spacing, c.latin_letter_spacing, c.latin_word_spacing), (1.4, 650, 2.06, 2.0, 1.5, 4.0), "font-family default must not touch typography");
    assert_eq!((c.timeline_major_minutes, c.theme_preset.as_str()), (42, "qingci"), "nor other pages");
    // --- block: fonts-typography → only typography reset; font family untouched
    h.app.config.font_cjk = valid_font.clone();
    let _ = h.settle(2);
    let r = h.ctx.read_response(egui::Id::new(("prefs_block_default", "fonts-typography"))).expect("typography default button").rect;
    h.click(r.center());
    let _ = h.settle(3);
    let c = &h.app.config;
    assert_eq!((c.zoom, c.font_weight, c.line_spacing, c.cjk_letter_spacing, c.latin_letter_spacing, c.latin_word_spacing), (1.0, 400, 1.66, 0.0, 0.0, 0.0), "typography block default resets size/weight/spacings");
    assert!((h.app.zoom - 1.0).abs() < 1e-6, "runtime zoom follows");
    assert_eq!(c.font_cjk, valid_font, "typography default leaves chosen font family alone");
    assert_eq!(c.timeline_major_minutes, 42);
    // --- page default (footer) → all fonts-page parameters reset; unrelated pages untouched
    {
        let c = &mut h.app.config;
        c.font_cjk = valid_font.clone(); c.font_latin = valid_font.clone(); c.zoom = 1.7; c.font_weight = 777; c.line_spacing = 2.3; c.cjk_letter_spacing = 3.0; c.latin_letter_spacing = 2.0; c.latin_word_spacing = 5.0;
    }
    h.app.zoom = 1.7;
    let out = h.settle(3);
    let reset = text_rect(&out, "恢复本页默认").expect("page default in footer");
    h.click(reset.center());
    let _ = h.settle(4);
    let c = &h.app.config;
    assert!(c.font_cjk.is_empty() && c.font_latin.is_empty());
    assert_eq!((c.zoom, c.font_weight, c.line_spacing, c.cjk_letter_spacing, c.latin_letter_spacing, c.latin_word_spacing), (1.0, 400, 1.66, 0.0, 0.0, 0.0));
    assert_eq!((c.timeline_major_minutes, c.theme_preset.as_str()), (42, "qingci"), "page default only resets the current page");
    drop(h);

    // ---- Saving & recovery page: session block / timeline block / whole page
    let mut h = H::new(1280.0, 950.0, "正文预览\n");
    {
        let c = &mut h.app.config;
        c.hot_exit = orditex_gui::config::HotExit::Off; c.autosave_secs = 120;
        c.timeline_enabled = false; c.timeline_max_mb = 64; c.timeline_keep_days = 7; c.timeline_keep_recent = 8; c.timeline_major_minutes = 42;
        c.font_weight = 777; c.cjk_letter_spacing = 3.0;
    }
    h.app.hot_exit = false;
    let out = open_prefs_at(&mut h, 3);
    let txt = all_text(&out);
    for want in ["会话与自动保存", "快照时间轴 · 仅工程", "恢复本页默认", "默认", "关闭时", "自动保存"] { assert!(txt.contains(want), "save page missing {want}:\n{txt}"); }
    for gone in ["期间的每次实际保存记为内部修订点", "手动快照永久保护，不参与自动清理", "恢复入口：编辑 → 建立快照"] { assert!(!txt.contains(gone), "long timeline explanation should live in the help bubble, not on the page: {gone}"); }
    // timeline block default
    let r = h.ctx.read_response(egui::Id::new(("prefs_block_default", "save-timeline"))).expect("timeline default button").rect;
    h.click(r.center());
    let _ = h.settle(3);
    let c = &h.app.config;
    assert!(c.timeline_enabled && c.timeline_max_mb == 256 && c.timeline_keep_days == 30 && c.timeline_keep_recent == 24 && c.timeline_major_minutes == 5, "timeline block defaults restored: {c:?}");
    assert!(c.hot_exit == orditex_gui::config::HotExit::Off && c.autosave_secs == 120 && !h.app.hot_exit, "session block untouched by timeline default");
    assert_eq!((c.font_weight, c.cjk_letter_spacing), (777, 3.0), "other pages untouched");
    // session block default
    {
        let c = &mut h.app.config; c.timeline_max_mb = 128; c.timeline_major_minutes = 17;
    }
    let _ = h.settle(2);
    let r = h.ctx.read_response(egui::Id::new(("prefs_block_default", "save-session"))).expect("session default button").rect;
    h.click(r.center());
    let _ = h.settle(3);
    let c = &h.app.config;
    assert!(c.hot_exit == orditex_gui::config::HotExit::OnExit && c.autosave_secs == 0 && h.app.hot_exit, "session block default restored + runtime hot_exit on");
    assert_eq!((c.timeline_max_mb, c.timeline_major_minutes), (128, 17), "timeline custom values survive session default");
    // page default resets both blocks only
    {
        let c = &mut h.app.config; c.hot_exit = orditex_gui::config::HotExit::Off; c.autosave_secs = 45; c.timeline_enabled = false; c.timeline_max_mb = 96; c.timeline_keep_days = 9; c.timeline_keep_recent = 6; c.timeline_major_minutes = 33;
    }
    h.app.hot_exit = false;
    let out = h.settle(3);
    let reset = text_rect(&out, "恢复本页默认").expect("save page default");
    h.click(reset.center());
    let _ = h.settle(4);
    let c = &h.app.config;
    assert!(c.hot_exit == orditex_gui::config::HotExit::OnExit && c.autosave_secs == 0 && h.app.hot_exit);
    assert!(c.timeline_enabled && c.timeline_max_mb == 256 && c.timeline_keep_days == 30 && c.timeline_keep_recent == 24 && c.timeline_major_minutes == 5);
    assert_eq!((c.font_weight, c.cjk_letter_spacing), (777, 3.0), "saving page default must not reset typography or other pages");
}

#[test]
fn help_bubbles_open_at_feature_tail_and_close_on_outside_click_or_escape() {
    let mut h = H::new(1280.0, 950.0, "正文预览\n");
    let _ = open_prefs_at(&mut h, 1);
    // Circle question buttons exist for the software-specific typography features.
    for key in ["prefs_weight_help", "prefs_latin_tracking_help", "prefs_word_spacing_help"] {
        assert!(h.ctx.read_response(egui::Id::new(("orditex_help_button", key))).is_some(), "missing help button {key}");
    }
    let r = h.ctx.read_response(egui::Id::new(("orditex_help_button", "prefs_weight_help"))).unwrap().rect;
    assert!((r.width() - 22.0).abs() < 0.6 && (r.height() - 22.0).abs() < 0.6);
    h.click(r.center());
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(txt.contains("合成描边模拟连续字重") && txt.contains("与 Markdown 粗体叠加"), "weight help bubble should explain only the non-obvious mechanism:\n{txt}");
    let bubble = h.ctx.memory(|m| m.area_rect(egui::Id::new(("orditex_help_bubble", "prefs_weight_help")))).expect("help bubble Area");
    assert!(bubble.width() >= 250.0 && bubble.height() > 24.0, "bubble has wrapped readable size: {bubble:?}");
    // Click outside closes the bubble without closing Preferences or changing any setting.
    h.click(Pos2::new(8.0, 8.0));
    let out = h.settle(3);
    let txt = all_text(&out);
    assert!(!txt.contains("合成描边模拟连续字重"), "outside click closes bubble:\n{txt}");
    assert!(h.app.prefs_open, "Preferences stays open");
    // Esc closes bubble first, second Esc closes Preferences.
    h.click(r.center());
    let out = h.settle(3);
    assert!(all_text(&out).contains("合成描边模拟连续字重"));
    h.tap(Key::Escape);
    let out = h.settle(3);
    assert!(!all_text(&out).contains("合成描边模拟连续字重") && h.app.prefs_open, "first Esc closes only the help bubble");
    h.tap(Key::Escape);
    let _ = h.settle(2);
    assert!(!h.app.prefs_open, "second Esc closes Preferences");
    // Timeline block: the long unique explanation lives behind its trailing question mark.
    let _ = open_prefs_at(&mut h, 3);
    let r = h.ctx.read_response(egui::Id::new(("orditex_help_button", "prefs_timeline_help"))).expect("timeline help button").rect;
    h.click(r.center());
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(txt.contains("仅工程模式") && txt.contains("手动快照") && txt.contains("快照时间轴"), "timeline help bubble text:\n{txt}");
    // English UI renders the English explanation (no leaked Chinese).
    h.tap(Key::Escape);
    h.app.lang = orditex_gui::i18n::Lang::En;
    let out = h.settle(6);
    let r = h.ctx.read_response(egui::Id::new(("orditex_help_button", "prefs_timeline_help"))).expect("timeline help EN").rect;
    h.click(r.center());
    let out = h.settle(4);
    let txt = all_text(&out);
    assert!(txt.contains("Projects only") && txt.contains("restore safety points are kept"), "English bubble:\n{txt}");
    let bubble_start = txt.find("Projects only").unwrap_or(0);
    let segment = &txt[bubble_start..(bubble_start + 260).min(txt.len())];
    assert!(!segment.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)), "English help bubble leaked Chinese: {segment}");
}
