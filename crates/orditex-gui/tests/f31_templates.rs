#![allow(dead_code, unused_imports)]
//! F-31 模板目录/正文纯函数回归（产品批一后欢迎页不再展示模板卡；欢迎页新规格由 product_batch1 覆盖）。
//!
//!
//!
//!

use egui::accesskit::Role;
use egui::{Event, FullOutput, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::OrditexApp;
use orditex_gui::i18n::Lang;
use orditex_gui::templates::{self, TemplateKind};
use orditex_gui::theme;
use orditex_gui::ui::welcome;

const DT: f64 = 1.0 / 60.0;

// ============================================================ harness

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    size: Vec2,
    mods: Modifiers,
}

impl H {
    /// `text` 为空 = 启动时的空白草稿（`show_welcome` 为真 → 欢迎页）；非空 = 已经在写的文档。
    fn new(width: f32, height: f32, text: &str) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().buffer = DocBuffer::from_text(text.to_string());
        let mut h = Self { ctx, app, t: 0.0, size: Vec2::new(width, height), mods: Modifiers::NONE };
        h.idle();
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

    fn pointer(&self, p: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
    }

    /// 真实时序的一击：按下占一帧、抬起占一帧（egui 在抬起那帧结算 clicked）。
    fn click(&mut self, p: Pos2) -> FullOutput {
        self.frame(vec![Event::PointerMoved(p)]);
        self.frame(vec![self.pointer(p, true)]);
        self.frame(vec![self.pointer(p, false)])
    }

    /// 滚轮（单位 Point，和 headless.rs 的滚轮用例一致）；指针要已经在事件流里到过这里才滚得动。
    fn wheel(&mut self, p: Pos2, dy: f32) -> FullOutput {
        self.frame(vec![
            Event::PointerMoved(p),
            Event::MouseWheel { unit: MouseWheelUnit::Point, delta: Vec2::new(0.0, dy), modifiers: Modifiers::NONE },
        ])
    }
}

fn doc_text(h: &H) -> String {
    let d = h.app.doc();
    d.buffer.slice(0..d.buffer.len_bytes()).to_string()
}

fn painted_text(out: &FullOutput) -> String {
    fn walk(shape: &egui::Shape, buf: &mut String) {
        match shape {
            egui::Shape::Text(t) => {
                buf.push_str(t.galley.text());
                buf.push('\n');
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, buf);
                }
            }
            _ => {}
        }
    }
    let mut buf = String::new();
    for cs in &out.shapes {
        walk(&cs.shape, &mut buf);
    }
    buf
}

/// 有没有中日韩文字或全角标点（英文界面 / 英文模板里不该出现）。
fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(c as u32, 0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF)
    })
}

fn zh_blurb(k: TemplateKind) -> &'static str {
    k.blurb(Lang::Zh)
}

// ============================================================ 模板目录：纯函数

#[test]
fn template_catalog_has_five_stable_ids_and_bilingual_names() {
    assert_eq!(TemplateKind::ALL.len(), 5, "空白 + 4 张内容模板");
    let ids: Vec<&str> = TemplateKind::ALL.iter().map(|k| k.id()).collect();
    assert_eq!(ids, ["blank", "novel-chapter", "character-card", "meeting-notes", "weekly-report"], "模板 id 是稳定契约，不能漂");
    for k in TemplateKind::ALL {
        assert_eq!(TemplateKind::from_id(k.id()), Some(k), "id 往返：{}", k.id());
    }
    assert_eq!(TemplateKind::from_id("nope"), None);
    assert_eq!(TemplateKind::from_id(""), None);

    let mut zh_names = Vec::new();
    let mut en_names = Vec::new();
    for k in TemplateKind::ALL {
        let (nz, ne) = (k.name(Lang::Zh), k.name(Lang::En));
        let (bz, be) = (k.blurb(Lang::Zh), k.blurb(Lang::En));
        assert!(!nz.trim().is_empty() && has_cjk(nz), "{} 中文名应为中文：{nz:?}", k.id());
        assert!(!ne.trim().is_empty(), "{} 英文名为空", k.id());
        assert!(!has_cjk(ne), "{} 英文名夹了中文：{ne:?}", k.id());
        assert!(!bz.trim().is_empty() && has_cjk(bz), "{} 中文说明应为中文：{bz:?}", k.id());
        assert!(!be.trim().is_empty(), "{} 英文说明为空", k.id());
        assert!(!has_cjk(be), "{} 英文说明夹了中文：{be:?}", k.id());
        assert!(nz.chars().count() <= 8, "中文名要短到一张样张标题放得下：{nz:?}");
        assert!(ne.chars().count() <= 20, "英文名要短到一张样张标题放得下：{ne:?}");
        zh_names.push(nz.to_string());
        en_names.push(ne.to_string());
    }
    // 两张中文名不应重复；两张英文名也不应重复
    let uniq = |v: &Vec<String>| {
        let mut u = v.clone();
        u.sort();
        u.dedup();
        u.len() == v.len()
    };
    assert!(uniq(&zh_names), "中文模板名有重复：{zh_names:?}");
    assert!(uniq(&en_names), "英文模板名有重复：{en_names:?}");
    // 需求里点名的四张内容模板，中文名要对得上
    assert_eq!(TemplateKind::NovelChapter.name(Lang::Zh), "小说章节");
    assert_eq!(TemplateKind::CharacterCard.name(Lang::Zh), "人物卡");
    assert_eq!(TemplateKind::MeetingNotes.name(Lang::Zh), "会议纪要");
    assert_eq!(TemplateKind::WeeklyReport.name(Lang::Zh), "周报");
}

#[test]
fn template_bodies_are_real_markdown_skeletons_in_both_languages() {
    // 空白模板：两种语言都是空串（装进去就是一张白纸）
    for lang in [Lang::Zh, Lang::En] {
        assert_eq!(TemplateKind::Blank.body(lang), "", "空白模板不该带任何正文");
    }

    let expect_zh: [(TemplateKind, &[&str]); 4] = [
        (TemplateKind::NovelChapter, &["# 第一章 标题", "视角：沈青禾", "雪是傍晚开始下的。", "（接着往下写", "## 第二场"]),
        (TemplateKind::CharacterCard, &["# 姓名", "一句话：这个人是谁？", "## 基本信息", "## 性格", "## 动机", "## 人物关系", "## 小传"]),
        (TemplateKind::MeetingNotes, &["# 会议纪要：主题", "时间：", "参会人：", "## 议题", "## 结论", "## 待办", "负责人："]),
        (TemplateKind::WeeklyReport, &["# 周报：本周", "## 本周进展", "## 问题与风险", "## 下周计划", "## 需要支持"]),
    ];
    let expect_en: [(TemplateKind, &[&str]); 4] = [
        (TemplateKind::NovelChapter, &["# Chapter 1: Title", "Point of view: Shen Qinghe", "Snow fell at dusk.", "## Scene two"]),
        (TemplateKind::CharacterCard, &["# Name", "Who is this person?", "## Basics", "## Personality", "## Motivation", "## Relationships", "## Backstory"]),
        (TemplateKind::MeetingNotes, &["# Meeting notes: Topic", "Date:", "Attendees:", "## Agenda", "## Decisions", "## Action items"]),
        (TemplateKind::WeeklyReport, &["# Weekly report: This week", "## Progress this week", "## Problems and risks", "## Plan for next week", "## Support needed"]),
    ];

    for (k, keys) in expect_zh {
        let b = k.body(Lang::Zh);
        assert!(!b.is_empty(), "{k:?} 中文正文为空");
        assert!(has_cjk(b), "{k:?} 中文正文没有中文");
        assert!(b.starts_with("# "), "{k:?} 中文正文应以 H1 开头：{:?}", b.lines().next());
        assert!(b.ends_with('\n') && !b.contains('\r'), "{k:?} 中文正文应是 LF 行尾且以换行结束");
        assert!(!b.contains('\t'), "{k:?} 中文正文不该有制表符");
        assert!(!b.contains("TODO") && !b.contains("lorem") && !b.contains("占位"), "{k:?} 正文不该是占位乱码");
        for key in keys {
            assert!(b.contains(key), "{k:?} 中文正文缺关键内容 {key:?}：\n{b}");
        }
        // 结构像 markdown：每个 # 开头的行都是 "# " / "## " 且后面有字
        for line in b.lines().filter(|l| l.starts_with('#')) {
            let rest = line.trim_start_matches('#');
            assert!(!rest.trim().is_empty(), "{k:?} 有空标题行：{line:?}");
            assert!(!rest.starts_with('#'), "{k:?} 只用到二级标题：{line:?}");
        }
    }
    for (k, keys) in expect_en {
        let b = k.body(Lang::En);
        assert!(!b.is_empty(), "{k:?} 英文正文为空");
        assert!(!has_cjk(b), "{k:?} 英文正文夹了中文：\n{b}");
        assert!(b.starts_with("# "), "{k:?} 英文正文应以 H1 开头");
        assert!(b.ends_with('\n') && !b.contains('\r'), "{k:?} 英文正文应是 LF 行尾且以换行结束");
        for key in keys {
            assert!(b.contains(key), "{k:?} 英文正文缺关键内容 {key:?}：\n{b}");
        }
    }
    // 内容模板不是同一篇换了标题：每篇都不一样，且足够短（骨架，不是写满的小说）
    for lang in [Lang::Zh, Lang::En] {
        let bodies: Vec<&str> = TemplateKind::ALL.iter().map(|k| k.body(lang)).collect();
        for i in 0..bodies.len() {
            for j in (i + 1)..bodies.len() {
                if i == 0 || j == 0 {
                    continue;
                }
                assert_ne!(bodies[i], bodies[j], "两张内容模板正文不该相同");
            }
        }
        for k in [TemplateKind::NovelChapter, TemplateKind::CharacterCard, TemplateKind::MeetingNotes, TemplateKind::WeeklyReport] {
            let n = k.body(lang).lines().count();
            assert!((8..=60).contains(&n), "{k:?} 正文应是一页以内的骨架，实际 {n} 行");
        }
    }
}

#[test]
fn specimen_previews_are_taken_from_the_template_text() {
    for lang in [Lang::Zh, Lang::En] {
        let blank = TemplateKind::Blank.specimen(lang);
        assert!(blank.title.is_empty() && blank.lines.iter().all(|l| l.is_empty()), "空白样张应是只有横格的白纸");

        for k in TemplateKind::ALL {
            let body = k.body(lang);
            let spec = k.specimen(lang);
            if k == TemplateKind::Blank {
                continue;
            }
            assert_eq!(body.lines().next(), Some(format!("# {}", spec.title).as_str()), "{k:?} 样张大标题应就是正文的 H1");
            assert!(!spec.title.is_empty());
            assert!(spec.lines.iter().any(|l| !l.is_empty()), "{k:?} 样张除标题外至少要有一行真文字");
            for line in spec.lines.iter().filter(|l| !l.is_empty()) {
                assert!(body.contains(line), "{k:?} 样张小字应是正文里的原文：{line:?} 不在正文里");
            }
            // 样张小字不该带 markdown 标记（它就是读者看到的字）
            for line in spec.lines.iter() {
                assert!(!line.starts_with('#') && !line.starts_with("> ") && !line.starts_with("- "), "{k:?} 样张小字不该带 md 标记：{line:?}");
            }
        }
    }
    // 每张内容样张各有各的样子（不是同一张图）
    let titles: Vec<&str> = TemplateKind::ALL.iter().skip(1).map(|k| k.specimen(Lang::Zh).title).collect();
    let mut u = titles.clone();
    u.sort();
    u.dedup();
    assert_eq!(u.len(), 4, "四张内容样张标题应各不相同：{titles:?}");
}

#[test]
fn caret_lands_on_the_title_placeholder() {
    let cases_zh = [
        (TemplateKind::NovelChapter, "标题"),
        (TemplateKind::CharacterCard, "姓名"),
        (TemplateKind::MeetingNotes, "主题"),
        (TemplateKind::WeeklyReport, "本周"),
    ];
    for (k, want) in cases_zh {
        let body = k.body(Lang::Zh);
        let (cursor, anchor) = k.caret(Lang::Zh);
        let anchor = anchor.expect("内容模板应选中标题占位词");
        assert_eq!(&body[anchor..cursor], want, "{k:?} 中文应选中占位词 {want:?}");
        assert!(body.is_char_boundary(anchor) && body.is_char_boundary(cursor));
        // 选区只在第一行 H1 里
        assert!(!body[anchor..cursor].contains('\n'));
        assert!(anchor >= 2, "占位词不该把 # 也选进去");
    }
    let cases_en = [
        (TemplateKind::NovelChapter, "Title"),
        (TemplateKind::CharacterCard, "Name"),
        (TemplateKind::MeetingNotes, "Topic"),
        (TemplateKind::WeeklyReport, "This week"),
    ];
    for (k, want) in cases_en {
        let body = k.body(Lang::En);
        let (cursor, anchor) = k.caret(Lang::En);
        let anchor = anchor.expect("英文内容模板应选中标题占位词");
        assert_eq!(&body[anchor..cursor], want, "{k:?} 英文应选中占位词 {want:?}");
    }
    for lang in [Lang::Zh, Lang::En] {
        assert_eq!(TemplateKind::Blank.caret(lang), (0, None), "空白模板光标在开头、没有选区");
    }
    // 不是模板的文本：没有 H1 就没有选区
    assert_eq!(templates::caret_for(""), (0, None));
    assert_eq!(templates::caret_for("正文第一行\n# 后面的标题"), (0, None));
    assert_eq!(templates::title_span("# \n"), None);
    // 规则：冒号之后优先，其次最后一个空格之后，再次整个标题
    assert_eq!(&"# 甲：乙 丙"[templates::title_span("# 甲：乙 丙").unwrap().0..templates::title_span("# 甲：乙 丙").unwrap().1], "乙 丙");
    assert_eq!(&"# Alpha beta"[templates::title_span("# Alpha beta").unwrap().0..templates::title_span("# Alpha beta").unwrap().1], "beta");
}
