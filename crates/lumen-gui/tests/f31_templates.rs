//! F-31：内置新建模板 + 欢迎页稿纸样张的无头验收。
//!
//! 纯函数钉住模板目录与正文；真实 egui 帧（合成 RawInput）钉住欢迎页画了什么、
//! 读屏树里每张样张是 Button 且有名字、真实指针点中样张后模板装进文档；
//! 另带默认窗 820x520 一屏放下五张、小窗 640x420 可滚轮滚到最后一张并点中它。

use egui::accesskit::Role;
use egui::{Event, FullOutput, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect, Vec2};
use lumen_core::{DocBuffer, TextBuffer};
use lumen_gui::app::LumenApp;
use lumen_gui::i18n::Lang;
use lumen_gui::templates::{self, TemplateKind};
use lumen_gui::theme;
use lumen_gui::ui::welcome;

const DT: f64 = 1.0 / 60.0;

// ============================================================ harness

struct H {
    ctx: egui::Context,
    app: LumenApp,
    t: f64,
    size: Vec2,
    mods: Modifiers,
}

impl H {
    /// `text` 为空 = 启动时的空白草稿（`show_welcome` 为真 → 欢迎页）；非空 = 已经在写的文档。
    fn new(width: f32, height: f32, text: &str) -> Self {
        let ctx = egui::Context::default();
        lumen_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = LumenApp::new_for_test();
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

#[test]
fn columns_adapt_to_the_available_width() {
    assert_eq!(welcome::columns_for(1000.0), 5);
    assert_eq!(welcome::columns_for(732.0), 4);
    assert_eq!(welcome::columns_for(532.0), 3);
    assert_eq!(welcome::columns_for(384.0), 2);
    assert_eq!(welcome::columns_for(184.0), 1);
    assert_eq!(welcome::columns_for(0.0), 1, "再窄也不除零、不返回 0 列");
    // 一行几张只减不增：宽度变大，列数不回头
    let mut prev = 0usize;
    for w in (120..1400).step_by(7) {
        let c = welcome::columns_for(w as f32);
        assert!((1..=5).contains(&c));
        assert!(c >= prev, "宽度 {w} 的列数 {c} 比更窄时的 {prev} 还少");
        prev = c;
    }
}

#[test]
fn welcome_copy_is_plain_and_bilingual() {
    let tz = welcome::title_text(true);
    let te = welcome::title_text(false);
    let sz = welcome::subtitle_text(true);
    let se = welcome::subtitle_text(false);
    assert!(!tz.is_empty() && has_cjk(tz) && !te.is_empty() && !has_cjk(te));
    assert!(!sz.is_empty() && has_cjk(sz) && !se.is_empty() && !has_cjk(se));
    assert_ne!(tz, "开始写点什么", "欢迎页大标题要换成有稿纸性格的那一句");
    // 按钮名与结果一致：页脚入口的名字就是它的动作
    assert_eq!(welcome::open_label(true), "打开文件…");
    assert_eq!(welcome::palette_label(true), "命令面板");
    assert!(!has_cjk(welcome::open_label(false)) && !has_cjk(welcome::palette_label(false)));
    assert!(!has_cjk(welcome::recent_label(false)) && has_cjk(welcome::recent_label(true)));
    // 读屏名字 = 模板名 + 说明；英文里不夹中文
    for k in TemplateKind::ALL {
        let nz = welcome::card_a11y_name(k, true);
        assert!(nz.contains(k.name(Lang::Zh)) && nz.contains(zh_blurb(k)), "{nz}");
        let ne = welcome::card_a11y_name(k, false);
        assert!(ne.contains(k.name(Lang::En)) && ne.contains(k.blurb(Lang::En)) && !has_cjk(&ne), "{ne}");
    }
}

// ============================================================ 欢迎帧：画了什么

#[test]
fn welcome_frame_paints_title_subtitle_and_all_five_specimens_zh() {
    let mut h = H::new(1100.0, 800.0, "");
    assert!(h.app.doc().show_welcome, "启动空白草稿默认显示欢迎页");
    let out = h.idle();
    let txt = painted_text(&out);

    assert!(txt.contains(welcome::title_text(true)), "欢迎页大标题没画出来：\n{txt}");
    assert!(txt.contains(welcome::subtitle_text(true)), "欢迎页副标题没画出来");
    for k in TemplateKind::ALL {
        assert!(txt.contains(k.name(Lang::Zh)), "欢迎页缺模板名 {:?}：\n{txt}", k.name(Lang::Zh));
        assert!(txt.contains(k.blurb(Lang::Zh)), "欢迎页缺模板说明 {:?}：\n{txt}", k.blurb(Lang::Zh));
        // 样张里排的是模板的真实文字（H1 + 原文摘录）
        let spec = k.specimen(Lang::Zh);
        if !spec.title.is_empty() {
            assert!(txt.contains(spec.title), "{:?} 样张大标题没排出来：{spec:?}", k.name(Lang::Zh));
        }
        for line in spec.lines.iter().filter(|l| !l.is_empty()) {
            assert!(txt.contains(line), "{:?} 样张小字没排出来：{line:?}", k.name(Lang::Zh));
        }
    }
    // 页脚两条老路还在：打开文件、命令面板（带快捷键提示）
    assert!(txt.contains(welcome::open_label(true)), "页脚缺打开文件入口");
    assert!(txt.contains(welcome::palette_label(true)), "页脚缺命令面板入口");
    assert!(txt.contains("Ctrl+O") && txt.contains("Ctrl+K"), "页脚缺快捷键提示");
    // 还停在欢迎页
    assert!(h.app.doc().show_welcome);
    assert!(h.app.doc().buffer.len_bytes() == 0, "欢迎页只是看，不该往文档里写东西");
}

#[test]
fn welcome_frame_is_english_in_english_ui() {
    let mut h = H::new(1100.0, 800.0, "");
    h.app.lang = Lang::En;
    let out = h.idle();
    let txt = painted_text(&out);
    assert!(txt.contains(welcome::title_text(false)), "英文欢迎页缺大标题：\n{txt}");
    assert!(txt.contains(welcome::subtitle_text(false)));
    for k in TemplateKind::ALL {
        assert!(txt.contains(k.name(Lang::En)), "英文欢迎页缺英文模板名 {:?}", k.name(Lang::En));
        assert!(txt.contains(k.blurb(Lang::En)), "英文欢迎页缺英文说明 {:?}", k.blurb(Lang::En));
        let spec = k.specimen(Lang::En);
        if !spec.title.is_empty() {
            assert!(txt.contains(spec.title), "英文样张缺大标题 {spec:?}");
        }
        assert!(!has_cjk(k.name(Lang::En)) && !has_cjk(k.blurb(Lang::En)));
    }
    assert!(txt.contains(welcome::open_label(false)) && txt.contains(welcome::palette_label(false)));
    // 中文那套不该混进英文欢迎页
    for k in TemplateKind::ALL {
        assert!(!txt.contains(k.name(Lang::Zh)), "英文界面混进了中文模板名 {:?}", k.name(Lang::Zh));
    }
    assert!(!txt.contains(welcome::title_text(true)));
    // 切成英文后真点一张样张 → 装进来的是英文正文
    let p = h.app.welcome.hit(TemplateKind::NovelChapter).expect("英文欢迎页应有小说章节样张").center();
    h.click(p);
    assert_eq!(doc_text(&h), TemplateKind::NovelChapter.body(Lang::En), "英文界面点样张应装英文模板");
    assert!(!h.app.doc().show_welcome);
    assert!(!has_cjk(&doc_text(&h)), "英文模板正文不该夹中文");
}

#[test]
fn welcome_is_not_shown_when_the_document_has_text() {
    let mut h = H::new(1100.0, 800.0, "# 已经有字了\n\n正文。\n");
    let out = h.idle();
    let txt = painted_text(&out);
    assert!(!txt.contains(welcome::title_text(true)), "非空文档不该画欢迎页：\n{txt}");
    assert!(h.app.welcome.template_hits.is_empty());
    assert!(txt.contains("已经有字了"), "非空文档应画正文：\n{txt}");
}

// ============================================================ 无障碍：模板卡是 Button 且有名字

fn button_names(out: &FullOutput) -> Vec<String> {
    let upd = out.platform_output.accesskit_update.clone().expect("已 enable_accesskit，帧输出里应有 accesskit_update");
    upd.nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::Button)
        .filter_map(|(_, n)| n.name().map(|s| s.to_string()))
        .collect()
}

#[test]
fn template_cards_are_buttons_with_name_and_blurb_in_the_accesskit_tree() {
    let mut h = H::new(1100.0, 800.0, "");
    h.idle();
    h.ctx.enable_accesskit();
    h.idle();
    let out = h.idle();
    let names = button_names(&out);
    for k in TemplateKind::ALL {
        let want = welcome::card_a11y_name(k, true);
        assert!(names.iter().any(|n| n == &want), "读屏树里找不到模板卡 Button「{want}」：{names:?}");
    }
    // 页脚两个入口也是有名有姓的 Button
    assert!(names.iter().any(|n| n == welcome::open_label(true)), "读屏树缺打开文件入口：{names:?}");
    assert!(names.iter().any(|n| n == welcome::palette_label(true)), "读屏树缺命令面板入口：{names:?}");

    // 英文界面：同一批卡片的读屏名字换成英文，不夹中文
    h.app.lang = Lang::En;
    h.idle();
    let out = h.idle();
    let names = button_names(&out);
    for k in TemplateKind::ALL {
        let want = welcome::card_a11y_name(k, false);
        assert!(!has_cjk(&want));
        assert!(names.iter().any(|n| n == &want), "英文读屏树里找不到模板卡 Button「{want}」：{names:?}");
    }
}

// ============================================================ 新方法：装模板

#[test]
fn new_doc_from_template_fills_the_welcome_draft_and_hides_the_welcome_page() {
    let mut h = H::new(1100.0, 800.0, "");
    assert!(h.app.doc().show_welcome);
    h.app.new_doc_from_template(TemplateKind::NovelChapter);

    assert_eq!(h.app.docs.len(), 1, "欢迎页那张空白草稿应被直接续用，不多开标签");
    assert_eq!(h.app.active, 0);
    let body = TemplateKind::NovelChapter.body(Lang::Zh);
    {
        let d = h.app.doc();
        assert_eq!(d.buffer.slice(0..d.buffer.len_bytes()), body, "buffer 应换成模板正文");
        assert!(!d.show_welcome, "装好模板后欢迎页应消失");
        assert!(d.path.is_none(), "模板文档还没落盘，不能伪装成某个文件");
        assert_eq!(d.title, "未命名.md", "标签仍是未命名；标题在文档 H1 里");
        assert!(!d.dirty, "刚装入的模板还没有用户改动，不亮脏点");
        assert_eq!(d.serial, h.app.docs[0].serial);
    }
    // 选区落在 H1 的占位词「标题」上
    let (cursor, anchor) = (h.app.doc().cursor, h.app.doc().anchor);
    let anchor = anchor.expect("应选中标题里的占位词");
    assert_eq!(&body[anchor..cursor], "标题");
    assert_eq!(&body[..anchor], "# 第一章 ", "选区前的 # 与章节序号不该被选中");
    assert!(h.app.welcome.template_hits.is_empty(), "离开欢迎页后热区应清空");

    let out = h.idle();
    let txt = painted_text(&out);
    assert!(!txt.contains(welcome::title_text(true)), "下一帧不该再画欢迎页：\n{txt}");
    for k in TemplateKind::ALL {
        assert!(!txt.contains(k.blurb(Lang::Zh)), "下一帧不该再画模板说明 {:?}", k.blurb(Lang::Zh));
    }
    assert!(txt.contains("第一章"), "下一帧应画编辑区里的模板正文：\n{txt}");

    // 占位词是「选中」的：直接打字就把它换成你的题目，并且文档变脏
    h.frame(vec![Event::Text("雪夜".into())]);
    let after = doc_text(&h);
    assert!(after.starts_with("# 第一章 雪夜\n"), "打字应替换选中的占位词，实际开头：{:?}", &after[..after.len().min(30)]);
    assert!(h.app.doc().dirty, "用户改了字，脏点应亮");
}

#[test]
fn typing_on_the_welcome_page_dismisses_it_in_the_same_frame() {
    let mut h = H::new(1100.0, 800.0, "");
    assert!(h.app.doc().show_welcome);
    let out = h.frame(vec![Event::Text("雪".into())]);
    let txt = painted_text(&out);
    assert!(!h.app.doc().show_welcome, "敲字后欢迎页应立刻收起");
    assert_eq!(doc_text(&h), "雪", "这一帧敲的字要落进正文");
    assert!(!txt.contains(welcome::title_text(true)), "这一帧就该画编辑区：\n{txt}");
    assert!(h.app.welcome.template_hits.is_empty());
}

#[test]
fn blank_template_turns_the_welcome_draft_into_an_editable_empty_page() {
    let mut h = H::new(1100.0, 800.0, "");
    h.app.new_doc_from_template(TemplateKind::Blank);
    assert_eq!(h.app.docs.len(), 1, "空白模板续用当前草稿");
    assert_eq!(h.app.active, 0);
    {
        let d = h.app.doc();
        assert_eq!(d.buffer.len_bytes(), 0, "空白模板就是一张白纸");
        assert!(!d.show_welcome, "点空白之后就该能写，不再停在欢迎页");
        assert!(d.path.is_none());
        assert_eq!(d.title, "未命名.md");
        assert!(!d.dirty);
        assert_eq!(d.cursor, 0);
        assert_eq!(d.anchor, None);
    }
    let out = h.idle();
    let txt = painted_text(&out);
    assert!(!txt.contains(welcome::title_text(true)), "空白模板之后画的是编辑区而不是欢迎页：\n{txt}");
    assert!(txt.contains("未命名.md"), "应出现标签栏的未命名标签：\n{txt}");
    h.frame(vec![Event::Text("起".into())]);
    assert_eq!(doc_text(&h), "起");
    assert!(h.app.doc().dirty);
}

#[test]
fn new_doc_from_template_opens_a_new_tab_when_another_document_is_active() {
    let mut h = H::new(1100.0, 800.0, "# 已有稿\n\n别动我。\n");
    let original = doc_text(&h);
    let serial0 = h.app.doc().serial;
    h.idle();

    let cases: [(TemplateKind, &[&str], &str); 3] = [
        (TemplateKind::CharacterCard, &["# 姓名", "## 基本信息", "## 性格", "## 动机", "## 人物关系", "## 小传"], "姓名"),
        (TemplateKind::MeetingNotes, &["# 会议纪要：主题", "## 议题", "## 结论", "## 待办"], "会议纪要"),
        (TemplateKind::WeeklyReport, &["# 周报：本周", "## 本周进展", "## 问题与风险", "## 下周计划"], "周报"),
    ];
    let mut expect_docs = 1usize;
    for (kind, keys, visible) in cases {
        let active_before = h.app.active;
        h.app.new_doc_from_template(kind);
        expect_docs += 1;
        assert_eq!(h.app.docs.len(), expect_docs, "{kind:?} 应新开标签而不是覆盖已有文档");
        assert_eq!(h.app.active, expect_docs - 1, "active 应指向新标签");
        assert_ne!(h.app.active, active_before);
        let body = kind.body(Lang::Zh);
        {
            let d = h.app.doc();
            assert_eq!(d.buffer.slice(0..d.buffer.len_bytes()), body, "{kind:?} buffer 应是模板正文");
            assert!(!d.show_welcome);
            assert!(d.path.is_none());
            assert!(d.title.starts_with("未命名") && d.title.ends_with(".md"), "新标签应沿用 new_doc 的未命名编号：{:?}", d.title);
            assert!(!d.dirty);
            assert_ne!(d.serial, serial0);
            for key in keys {
                assert!(body.contains(key), "{kind:?} 正文缺 {key:?}");
            }
            let anchor = d.anchor.expect("应选中标题占位词");
            assert!(d.cursor > anchor && d.cursor <= body.len());
        }
        // 已开的第一份文档一个字节都没被改
        let first = &h.app.docs[0];
        assert_eq!(first.serial, serial0);
        assert_eq!(first.buffer.slice(0..first.buffer.len_bytes()), original, "已有文档的 buffer 被改了");
        assert_eq!(first.cursor, 0, "已有文档的光标被改了");
        assert!(!first.dirty, "已有文档的脏标记被改了");
        assert_eq!(first.title, "未命名.md");

        let out = h.idle();
        let txt = painted_text(&out);
        assert!(!txt.contains(welcome::title_text(true)), "{kind:?} 装好后不该再画欢迎页");
        assert!(txt.contains(visible), "{kind:?} 下一帧应画出新标签的模板正文，缺 {visible:?}：\n{txt}");
    }
    assert_eq!(h.app.docs.len(), 4, "一份原有稿 + 三份模板稿");

    // 英文界面下新建：装英文正文
    h.app.lang = Lang::En;
    h.app.new_doc_from_template(TemplateKind::NovelChapter);
    assert_eq!(h.app.active, h.app.docs.len() - 1);
    let body_en = TemplateKind::NovelChapter.body(Lang::En);
    assert_eq!(doc_text(&h), body_en);
    assert!(body_en.starts_with("# Chapter 1: Title\n"));
    let next = TemplateKind::WeeklyReport;
    h.app.new_doc_from_template(next);
    assert!(doc_text(&h).starts_with("# Weekly report: This week\n"));
    assert_eq!(h.app.docs.len(), 6);
    assert_eq!(h.app.docs[0].buffer.slice(0..h.app.docs[0].buffer.len_bytes()), original, "开了一串新标签后第一份文档仍未被改");
}

// ============================================================ 真实点击

#[test]
fn clicking_a_template_card_loads_it_and_removes_the_welcome_page() {
    let mut h = H::new(1100.0, 800.0, "");
    h.idle();
    let rect = h.app.welcome.hit(TemplateKind::CharacterCard).expect("欢迎页应画出人物卡样张");
    assert!(rect.width() > 100.0 && rect.height() > 100.0, "样张热区太小：{rect:?}");
    assert!(h.app.doc().show_welcome, "点之前还停在欢迎页");

    let p = rect.center();
    let out = h.click(p);
    // 抬起这一帧结算 clicked → 真实命中区驱动 new_doc_from_template
    assert_eq!(doc_text(&h), TemplateKind::CharacterCard.body(Lang::Zh), "点人物卡样张应装入人物卡正文");
    assert!(!h.app.doc().show_welcome, "点完欢迎页应消失");
    assert_eq!(h.app.docs.len(), 1, "欢迎页那张草稿被续用");
    assert!(h.app.welcome.template_hits.is_empty(), "离开欢迎页后热区清空");
    let _ = out;

    let out2 = h.idle();
    let txt = painted_text(&out2);
    assert!(!txt.contains(welcome::title_text(true)), "点完之后不再画欢迎页：\n{txt}");
    assert!(txt.contains("基本信息"), "应画出人物卡正文（至少能看到基本信息小节）：\n{txt}");

    // 占位词「姓名」被选中：直接打名字就换掉了
    h.frame(vec![Event::Text("沈青禾".into())]);
    assert!(doc_text(&h).starts_with("# 沈青禾\n"), "打字应替换选中占位词：{:?}", doc_text(&h).chars().take(12).collect::<String>());
}

#[test]
fn clicking_the_blank_specimen_opens_an_empty_editable_page() {
    let mut h = H::new(1100.0, 800.0, "");
    h.idle();
    let rect = h.app.welcome.hit(TemplateKind::Blank).expect("欢迎页应有空白样张");
    let out = h.click(rect.center());
    let _ = out;
    assert!(!h.app.doc().show_welcome, "点空白样张后欢迎页应收起");
    assert_eq!(doc_text(&h), "", "空白样张不写任何字");
    assert_eq!(h.app.docs.len(), 1);
    assert!(!h.app.doc().dirty);
    let out2 = h.idle();
    assert!(!painted_text(&out2).contains(welcome::title_text(true)));
    h.frame(vec![Event::Text("第一行".into())]);
    assert_eq!(doc_text(&h), "第一行", "空白页应可直接写");
}

#[test]
fn footer_palette_link_opens_the_command_palette_with_real_click() {
    let mut h = H::new(1100.0, 800.0, "");
    h.idle();
    let rect = h.app.welcome.palette_hit;
    assert!(rect.width() >= 24.0 && rect.height() >= 24.0, "命令面板入口热区应可点：{rect:?}");
    let _ = h.click(rect.center());
    assert!(h.app.palette_open, "点页脚「命令面板」应打开命令面板");
    // 关闭面板（和 Ctrl+K 一样是切换）：空白草稿仍在欢迎页
    h.app.palette_open = false;
    let out = h.idle();
    assert!(painted_text(&out).contains(welcome::title_text(true)), "关掉面板后还应回到欢迎页");
}

// ============================================================ 尺寸：默认窗一屏放下，小窗可滚

#[test]
fn default_820x520_fits_all_five_specimens_without_scrolling() {
    let mut h = H::new(820.0, 520.0, "");
    let out = h.idle();
    let txt = painted_text(&out);
    assert!(txt.contains(welcome::title_text(true)));
    assert!(txt.contains(welcome::subtitle_text(true)));
    let view = h.app.welcome.view;
    assert!(view.width() > 300.0 && view.height() > 150.0, "820x520 的样张区太小：{view:?}（侧栏占 200pt 时版心应仍有 ~532pt）");
    let hits = h.app.welcome.template_hits.clone();
    assert_eq!(hits.len(), 5, "默认窗口应在首屏画出全部五张样张：{hits:?}");
    for (k, r) in &hits {
        assert!(view.expand(0.5).contains_rect(*r), "{k:?} 的样张 {r:?} 超出可视区 {view:?}");
        assert!(r.left() >= 0.0 && r.right() <= 820.0 && r.top() >= 0.0 && r.bottom() <= 520.0, "{k:?} 的样张出了窗口：{r:?}");
        assert!(r.width() >= 150.0 && r.height() >= 120.0, "{k:?} 的样张太小：{r:?}");
        assert!(txt.contains(k.name(Lang::Zh)) && txt.contains(k.blurb(Lang::Zh)), "{k:?} 的名字或说明没画出来");
    }
    // 两行（3+2）或一行（5）都行，但互不重叠
    for i in 0..hits.len() {
        for j in (i + 1)..hits.len() {
            let it = hits[i].1.intersect(hits[j].1);
            assert!(it.width() <= 0.0 || it.height() <= 0.0, "样张热区重叠：{:?} vs {:?}", hits[i], hits[j]);
        }
    }
    assert!(h.app.welcome.content_h <= view.height() + 0.5, "默认窗口五张应一屏放下，不用滚：内容高 {} > 可视高 {}（hits: {:?}）", h.app.welcome.content_h, view.height(), hits.iter().map(|(k, r)| (*k, r.height())).collect::<Vec<_>>());
    assert_eq!(h.app.welcome.scroll, 0.0);
}

#[test]
fn small_window_640x420_scrolls_to_every_template_and_clicks_the_last_one() {
    let mut h = H::new(640.0, 420.0, "");
    let out = h.idle();
    let txt = painted_text(&out);
    assert!(txt.contains(welcome::title_text(true)), "小窗也应画出大标题：\n{txt}");
    let view = h.app.welcome.view;
    assert!(view.width() > 200.0 && view.height() > 80.0, "640x420 的样张区太小：{view:?}");
    assert!(view.top() >= 0.0 && view.bottom() <= 420.0 && view.left() >= 0.0 && view.right() <= 640.0, "样张区应完整落在窗口里：{view:?}");
    assert!(h.app.welcome.content_h > view.height() + 20.0, "小窗里五张样张放不下，应可滚动：content {} view {}", h.app.welcome.content_h, view.height());
    let hits0 = h.app.welcome.template_hits.clone();
    assert!(hits0.len() >= 2, "640x420 首屏至少应看到第一行两张：{hits0:?}");
    for (k, r) in &hits0 {
        assert!(view.expand(0.5).contains_rect(*r), "{k:?} 的热区 {r:?} 超出可视区 {view:?}");
    }
    let first = TemplateKind::Blank;
    assert!(h.app.welcome.hit(first).is_some(), "第一张（空白）应在首屏");
    assert!(h.app.welcome.hit(TemplateKind::WeeklyReport).is_none(), "最后一张（周报）在首屏之外（夹具应真的需要滚动）");
    let top0 = hits0[0].1.top();

    // 滚轮往下：内容上移
    let center = view.center();
    for _ in 0..12 {
        h.wheel(center, -120.0);
    }
    h.idle();
    let s1 = h.app.welcome.scroll;
    assert!(s1 > 20.0, "滚轮应让样张区滚动，实际 scroll={s1}");
    let first_now = h.app.welcome.hit(first);
    assert!(first_now.is_none() || first_now.unwrap().top() < top0 - 10.0, "滚动后第一张应上移或滚出可视区：{first_now:?} vs top0 {top0}");

    // 一直滚到底：最后一张进入可视区，整张都看得见
    for _ in 0..120 {
        h.wheel(center, -240.0);
    }
    h.idle();
    let max_scroll = (h.app.welcome.content_h - view.height()).max(0.0);
    assert!((h.app.welcome.scroll - max_scroll).abs() < 1.0, "应滚到底并夹住：scroll {} max {}", h.app.welcome.scroll, max_scroll);
    let last = h.app.welcome.hit(TemplateKind::WeeklyReport).expect("滚到底后周报样张应可见");
    assert!(view.expand(0.5).contains_rect(last), "滚到底后周报样张应完整落在可视区：{last:?} vs {view:?}");
    // 滚出可视区的卡不再有热区（点不到看不见的东西）
    for (k, r) in &h.app.welcome.template_hits {
        assert!(view.expand(0.5).contains_rect(*r), "{k:?} 热区 {r:?} 应在可视区里");
    }

    // 真点最后一张：周报装进当前草稿
    let _ = h.click(last.center());
    assert_eq!(doc_text(&h), TemplateKind::WeeklyReport.body(Lang::Zh), "滚到底真点周报样张应装周报模板");
    assert!(!h.app.doc().show_welcome);
    assert_eq!(h.app.docs.len(), 1);
    let out = h.idle();
    assert!(!painted_text(&out).contains(welcome::title_text(true)));
}

#[test]
fn very_small_windows_do_not_panic_and_still_offer_the_specimens() {
    // 各种窄 / 矮组合：不 panic，标题和至少一张样张仍在屏内
    for (w, hgt) in [(640.0, 420.0), (480.0, 360.0), (420.0, 300.0), (900.0, 300.0), (360.0, 520.0)] {
        let mut h = H::new(w, hgt, "");
        let out = h.idle();
        let txt = painted_text(&out);
        assert!(h.app.doc().show_welcome);
        let view = h.app.welcome.view;
        if view.height() > 1.0 {
            assert!(view.right() <= w + 0.5 && view.bottom() <= hgt + 0.5, "{w}x{hgt}: 样张区出了窗：{view:?}");
            let hits = &h.app.welcome.template_hits;
            assert!(!hits.is_empty(), "{w}x{hgt}: 样张区 {view:?} 里一张样张都没有");
            for (k, r) in hits {
                assert!(view.expand(0.5).contains_rect(*r), "{w}x{hgt}: {k:?} 热区 {r:?} 超出可视区 {view:?}");
                assert!(r.left() >= -0.5 && r.right() <= w + 0.5 && r.top() >= -0.5 && r.bottom() <= hgt + 0.5, "{w}x{hgt}: {k:?} 热区出了窗：{r:?}");
            }
        } else {
            assert!(txt.contains(welcome::title_text(true)), "{w}x{hgt}: 样张区放不下时至少标题还在");
        }
    }
}

#[test]
fn recent_projects_still_appear_under_the_specimens() {
    let mut h = H::new(1100.0, 800.0, "");
    h.app.recent = vec![
        lumen_gui::session::RecentProject { path: "C:\\lumen-test\\novel".into(), title: "长篇旧稿".into(), opened_at: 2, tabs: 4 },
        lumen_gui::session::RecentProject { path: "C:\\lumen-test\\notes".into(), title: String::new(), opened_at: 1, tabs: 1 },
    ];
    h.idle();
    h.ctx.enable_accesskit();
    h.idle();
    let out = h.idle();
    let txt = painted_text(&out);
    assert!(txt.contains(welcome::recent_label(true)), "有最近工程时应画「最近打开」：\n{txt}");
    assert!(txt.contains("长篇旧稿"), "最近工程的名字应画出来：\n{txt}");
    assert!(txt.contains("C:\\lumen-test\\notes"), "没有显示名的条目应退回路径：\n{txt}");
    // 五张样张仍在前面，最近工程接在它们下面（内容总高把这一块算进去）
    let hits = h.app.welcome.template_hits.clone();
    assert_eq!(hits.len(), 5, "有最近工程时五张样张仍应可见（1100x800 够高）");
    let grid_h = hits.iter().map(|(_, r)| r.bottom()).fold(0.0_f32, f32::max) - h.app.welcome.view.top();
    assert!(h.app.welcome.content_h > grid_h + 20.0, "content_h 应把最近工程算进去：{} vs grid {grid_h}", h.app.welcome.content_h);
    // 读屏器：最近工程条目是有名字的 Button
    let names = button_names(&out);
    assert!(
        names.iter().any(|n| n.starts_with("打开最近工程：") && n.contains("长篇旧稿")),
        "最近工程应是有名字的 Button：{names:?}"
    );
    assert!(names.iter().any(|n| n.contains("C:\\lumen-test\\notes")), "无名条目应按路径命名：{names:?}");
}

// ============================================================ 键盘：焦点环 + 回车激活

#[test]
fn keyboard_focus_can_reach_a_template_card_and_enter_loads_it() {
    let mut h = H::new(1100.0, 800.0, "");
    h.idle();
    let ids: Vec<(TemplateKind, egui::Id)> = TemplateKind::ALL.iter().map(|k| (*k, egui::Id::new(("f31_template", k.id())))).collect();
    let key = |k: Key, pressed: bool| Event::Key { key: k, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    let mut reached: Option<TemplateKind> = None;
    let mut seen: Vec<TemplateKind> = Vec::new();
    for _ in 0..240 {
        h.frame(vec![key(Key::Tab, true)]);
        h.frame(vec![key(Key::Tab, false)]);
        let focused = h.ctx.memory(|m| m.focused());
        if let Some((k, _)) = ids.iter().find(|(_, id)| Some(*id) == focused) {
            if !seen.contains(k) {
                seen.push(*k);
            }
            // 挑一张有内容的：键盘选中「人物卡」再回车
            if *k == TemplateKind::CharacterCard {
                reached = Some(*k);
                break;
            }
        }
    }
    let kind = reached.expect("连按 Tab 应能把焦点走到人物卡样张上（样张是 focusable 的 Button）");
    assert!(seen.len() >= 2, "Tab 应该能在多张样张之间走：{seen:?}");
    // 选中那一帧就已登记了焦点环；这里再画一帧确认它仍是焦点且没被别的控件抢走
    h.idle();
    let focused = h.ctx.memory(|m| m.focused());
    assert_eq!(focused, Some(egui::Id::new(("f31_template", kind.id()))), "焦点应停在 {kind:?} 的样张上");
    // 回车 = 按下默认按钮（egui 对聚焦的 Sense::click 控件合成主键点击）
    h.frame(vec![key(Key::Enter, true)]);
    h.frame(vec![key(Key::Enter, false)]);
    h.idle();
    assert_eq!(doc_text(&h), kind.body(Lang::Zh), "在聚焦的样张上按回车应装入 {kind:?} 模板");
    assert!(!h.app.doc().show_welcome);
}

// ============================================================ 预览出图（仅自查用，默认忽略）
//
// `cargo test -p lumen-gui --test f31_templates -- --ignored --nocapture`
// 把真实帧里的 egui 网格用一个小软件光栅器画成 PNG（work/f31-welcome/），用来人眼对照
// 版式、对比度、溢出。只在显式 --ignored 时跑，不参与常规测试；不改任何产品代码。

#[allow(dead_code)]
type TexMap = std::collections::HashMap<egui::TextureId, (usize, usize, Vec<egui::Color32>)>;

#[allow(dead_code)]
fn tex_apply(tex: &mut TexMap, out: &FullOutput) {
    for (id, delta) in &out.textures_delta.set {
        let size = delta.image.size();
        let (tw, th) = (size[0], size[1]);
        let src: Vec<egui::Color32> = match &delta.image {
            egui::ImageData::Color(c) => c.pixels.clone(),
            egui::ImageData::Font(f) => f.srgba_pixels(None).collect(),
        };
        match delta.pos {
            None => {
                tex.insert(*id, (tw, th, src));
            }
            Some([px, py]) => {
                if let Some((rw, rh, buf)) = tex.get_mut(id) {
                    for y in 0..th {
                        for x in 0..tw {
                            let i = y * tw + x;
                            let j = (py + y) * *rw + (px + x);
                            if j < buf.len() && i < src.len() {
                                buf[j] = src[i];
                            }
                        }
                    }
                    let _ = rh;
                }
            }
        }
    }
}

#[allow(dead_code)]
fn rasterize(ctx: &egui::Context, out: &FullOutput, tex: &TexMap, w: usize, h: usize) -> image::RgbImage {
    let paper = theme::paper();
    let mut fb: Vec<[f32; 4]> = vec![[paper.r() as f32 / 255.0, paper.g() as f32 / 255.0, paper.b() as f32 / 255.0, 1.0]; w * h];
    let ppp = out.pixels_per_point.max(0.1);
    let prims = ctx.tessellate(out.shapes.clone(), ppp);
    for cp in &prims {
        let clip = cp.clip_rect;
        let cx0 = ((clip.min.x * ppp).floor() as i32).clamp(0, w as i32);
        let cx1 = ((clip.max.x * ppp).ceil() as i32).clamp(0, w as i32);
        let cy0 = ((clip.min.y * ppp).floor() as i32).clamp(0, h as i32);
        let cy1 = ((clip.max.y * ppp).ceil() as i32).clamp(0, h as i32);
        if cx1 <= cx0 || cy1 <= cy0 {
            continue;
        }
        let egui::epaint::Primitive::Mesh(mesh) = &cp.primitive else { continue };
        let Some((tw, th, pixels)) = tex.get(&mesh.texture_id) else { continue };
        let (twi, thi) = (*tw, *th);
        let sample = |u: f32, v: f32| -> [f32; 4] {
            let fx = (u * twi as f32 - 0.5).clamp(0.0, (twi as f32 - 1.0).max(0.0));
            let fy = (v * thi as f32 - 0.5).clamp(0.0, (thi as f32 - 1.0).max(0.0));
            let ix = fx.floor() as usize;
            let iy = fy.floor() as usize;
            let ix1 = (ix + 1).min(twi.saturating_sub(1));
            let iy1 = (iy + 1).min(thi.saturating_sub(1));
            let (tx, ty) = (fx - ix as f32, fy - iy as f32);
            let c = |x: usize, y: usize| pixels[y * twi + x].to_array().map(|v| v as f32 / 255.0);
            let (p00, p10, p01, p11) = (c(ix, iy), c(ix1, iy), c(ix, iy1), c(ix1, iy1));
            let mut o = [0.0f32; 4];
            for k in 0..4 {
                o[k] = (p00[k] * (1.0 - tx) + p10[k] * tx) * (1.0 - ty) + (p01[k] * (1.0 - tx) + p11[k] * tx) * ty;
            }
            o
        };
        let idx = &mesh.indices;
        let mut ti = 0usize;
        while ti + 2 < idx.len() {
            let v = [mesh.vertices[idx[ti] as usize], mesh.vertices[idx[ti + 1] as usize], mesh.vertices[idx[ti + 2] as usize]];
            ti += 3;
            let p: Vec<[f32; 2]> = v.iter().map(|v| [v.pos.x * ppp, v.pos.y * ppp]).collect();
            let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
            if area.abs() < 1e-9 {
                continue;
            }
            let minx = p.iter().map(|q| q[0]).fold(f32::INFINITY, f32::min).floor() as i32;
            let maxx = p.iter().map(|q| q[0]).fold(f32::NEG_INFINITY, f32::max).ceil() as i32;
            let miny = p.iter().map(|q| q[1]).fold(f32::INFINITY, f32::min).floor() as i32;
            let maxy = p.iter().map(|q| q[1]).fold(f32::NEG_INFINITY, f32::max).ceil() as i32;
            let bx0 = minx.max(cx0).max(0);
            let bx1 = maxx.min(cx1).min(w as i32);
            let by0 = miny.max(cy0).max(0);
            let by1 = maxy.min(cy1).min(h as i32);
            for py in by0..by1 {
                for px in bx0..bx1 {
                    let (sx, sy) = (px as f32 + 0.5, py as f32 + 0.5);
                    let w0 = ((p[1][0] - sx) * (p[2][1] - sy) - (p[2][0] - sx) * (p[1][1] - sy)) / area;
                    let w1 = ((p[2][0] - sx) * (p[0][1] - sy) - (p[0][0] - sx) * (p[2][1] - sy)) / area;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < -0.002 || w1 < -0.002 || w2 < -0.002 {
                        continue;
                    }
                    let mut col = [0.0f32; 4];
                    let mut uv = [0.0f32; 2];
                    for (k, wk) in [w0, w1, w2].iter().enumerate() {
                        let vc = v[k].color.to_array().map(|c| c as f32 / 255.0);
                        for c in 0..4 {
                            col[c] += wk * vc[c];
                        }
                        uv[0] += wk * v[k].uv.x;
                        uv[1] += wk * v[k].uv.y;
                    }
                    let t = sample(uv[0], uv[1]);
                    let src = [col[0] * t[0], col[1] * t[1], col[2] * t[2], col[3] * t[3]];
                    let d = &mut fb[py as usize * w + px as usize];
                    let inv = 1.0 - src[3];
                    for c in 0..3 {
                        d[c] = src[c] + d[c] * inv;
                    }
                }
            }
        }
    }
    let mut img = image::RgbImage::new(w as u32, h as u32);
    for (i, d) in fb.iter().enumerate() {
        let rgb = [
            (d[0].clamp(0.0, 1.0) * 255.0).round() as u8,
            (d[1].clamp(0.0, 1.0) * 255.0).round() as u8,
            (d[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        ];
        img.put_pixel((i % w) as u32, (i / w) as u32, image::Rgb(rgb));
    }
    img
}

#[allow(dead_code)]
fn render_welcome_shot(name: &str, w: usize, h: usize, lang: Lang, dark: bool, scroll_to_bottom: bool, hover: bool) {
    let out_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("work").join("f31-welcome");
    let _ = std::fs::create_dir_all(&out_dir);
    theme::set_mode(if dark { theme::Mode::Dark } else { theme::Mode::Light });
    let ctx = egui::Context::default();
    lumen_gui::fonts::install(&ctx);
    theme::apply(&ctx);
    let mut app = LumenApp::new_for_test();
    app.lang = lang;
    let mut tex: TexMap = std::collections::HashMap::new();
    let mut t = 0.0_f64;
    let mut last: Option<FullOutput> = None;
    let run = |events: Vec<Event>, ctx: &egui::Context, app: &mut LumenApp, tex: &mut TexMap, t: &mut f64| -> FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(w as f32, h as f32))),
            time: Some(*t),
            predicted_dt: DT as f32,
            modifiers: Modifiers::NONE,
            events,
            focused: true,
            ..Default::default()
        };
        let out = ctx.run(raw, |c| app.ui(c));
        *t += DT;
        tex_apply(tex, &out);
        out
    };
    for _ in 0..3 {
        last = Some(run(vec![], &ctx, &mut app, &mut tex, &mut t));
    }
    if hover {
        if let Some(r) = app.welcome.hit(TemplateKind::NovelChapter) {
            let p = r.center();
            let _ = run(vec![Event::PointerMoved(p)], &ctx, &mut app, &mut tex, &mut t);
            last = Some(run(vec![Event::PointerMoved(p)], &ctx, &mut app, &mut tex, &mut t));
        }
    }
    if scroll_to_bottom {
        let view = app.welcome.view;
        let p = view.center();
        for _ in 0..80 {
            last = Some(run(vec![
                Event::PointerMoved(p),
                Event::MouseWheel { unit: MouseWheelUnit::Point, delta: Vec2::new(0.0, -240.0), modifiers: Modifiers::NONE },
            ], &ctx, &mut app, &mut tex, &mut t));
        }
        for _ in 0..4 {
            last = Some(run(vec![], &ctx, &mut app, &mut tex, &mut t));
        }
    }
    let out = last.expect("at least one frame");
    let img = rasterize(&ctx, &out, &tex, w, h);
    let path = out_dir.join(format!("{name}.png"));
    img.save(&path).expect("save png");
    println!("shot {name}: {}x{} view={:?} content_h={} hits={} -> {}", w, h, app.welcome.view, app.welcome.content_h, app.welcome.template_hits.len(), path.display());
}

#[allow(dead_code)]
fn render_opened_template_shot(name: &str, kind: TemplateKind) {
    let (w, h) = (1100usize, 800usize);
    let out_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("work").join("f31-welcome");
    let _ = std::fs::create_dir_all(&out_dir);
    theme::set_mode(theme::Mode::Light);
    let ctx = egui::Context::default();
    lumen_gui::fonts::install(&ctx);
    theme::apply(&ctx);
    let mut app = LumenApp::new_for_test();
    let mut tex: TexMap = std::collections::HashMap::new();
    let mut t = 0.0_f64;
    let run = |events: Vec<Event>, ctx: &egui::Context, app: &mut LumenApp, tex: &mut TexMap, t: &mut f64| -> FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(w as f32, h as f32))),
            time: Some(*t),
            predicted_dt: DT as f32,
            modifiers: Modifiers::NONE,
            events,
            focused: true,
            ..Default::default()
        };
        let out = ctx.run(raw, |c| app.ui(c));
        *t += DT;
        tex_apply(tex, &out);
        out
    };
    for _ in 0..3 {
        let _ = run(vec![], &ctx, &mut app, &mut tex, &mut t);
    }
    let p = app.welcome.hit(kind).expect("样张应可见").center();
    let _ = run(vec![Event::PointerMoved(p)], &ctx, &mut app, &mut tex, &mut t);
    let _ = run(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }], &ctx, &mut app, &mut tex, &mut t);
    let _ = run(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }], &ctx, &mut app, &mut tex, &mut t);
    let mut out = None;
    for _ in 0..4 {
        out = Some(run(vec![], &ctx, &mut app, &mut tex, &mut t));
    }
    let out = out.unwrap();
    assert_eq!(
        app.doc().buffer.slice(0..app.doc().buffer.len_bytes()),
        kind.body(Lang::Zh),
        "real click should load the template"
    );
    let img = rasterize(&ctx, &out, &tex, w, h);
    let path = out_dir.join(format!("{name}.png"));
    img.save(&path).expect("save png");
    println!("shot {name} -> {}", path.display());
}

#[test]
#[ignore]
fn f31_render_opened_template_previews_for_review() {
    render_opened_template_shot("zh-1100x800-open-novel", TemplateKind::NovelChapter);
    render_opened_template_shot("zh-1100x800-open-character", TemplateKind::CharacterCard);
    render_opened_template_shot("zh-1100x800-open-meeting", TemplateKind::MeetingNotes);
}

#[test]
#[ignore]
fn f31_render_welcome_previews_for_review() {
    render_welcome_shot("zh-820x520-light", 820, 520, Lang::Zh, false, false, false);
    render_welcome_shot("zh-820x520-light-hover", 820, 520, Lang::Zh, false, false, true);
    render_welcome_shot("zh-1280x800-light", 1280, 800, Lang::Zh, false, false, false);
    render_welcome_shot("zh-640x420-light-top", 640, 420, Lang::Zh, false, false, false);
    render_welcome_shot("zh-640x420-light-bottom", 640, 420, Lang::Zh, false, true, false);
    render_welcome_shot("en-820x520-light", 820, 520, Lang::En, false, false, false);
    render_welcome_shot("en-1280x800-light", 1280, 800, Lang::En, false, false, false);
    render_welcome_shot("zh-1280x800-dark", 1280, 800, Lang::Zh, true, false, false);
    render_welcome_shot("en-820x520-dark", 820, 520, Lang::En, true, false, false);
    theme::set_mode(theme::Mode::Light);
}
