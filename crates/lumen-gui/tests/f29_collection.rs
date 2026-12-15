//! F-29：合集连续预览（只读）的无头验收。
//!
//! 真造工程 + 真写正文，把合成事件喂给 `LumenApp::ui`：选章 / 取消勾选 / 全选 / 清空 /
//! 章分隔 / 原文视图 / 只读保证 / 按需载入（开卷只读前两章，按钮与滚到底再读下一批）/
//! 缺失与空章 / 中英双语 / 菜单、命令面板、快捷键三条入口。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use egui::{Event, FullOutput, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect, Vec2};
use lumen_core::{DocBuffer, TextBuffer};
use lumen_gui::app::LumenApp;
use lumen_gui::i18n::Lang;
use lumen_gui::theme;
use lumen_store::{count_words, fnv1a64, Project};

const DT: f64 = 1.0 / 60.0;
const WIN_H: f32 = 800.0;

// ============================================================ harness

struct H {
    ctx: egui::Context,
    app: LumenApp,
    t: f64,
    size: Vec2,
    mods: Modifiers,
}

fn ctrl_shift() -> Modifiers {
    Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE }
}

impl H {
    fn new(width: f32, height: f32, text: &str) -> Self {
        let ctx = egui::Context::default();
        lumen_gui::fonts::install(&ctx);
        theme::apply(&ctx);
        let mut app = LumenApp::new_for_test();
        app.doc_mut().buffer = DocBuffer::from_text(text.to_string());
        app.doc_mut().show_welcome = false;
        app.doc_mut().title = "draft.md".to_string();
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

    fn settle(&mut self, n: usize) -> FullOutput {
        let mut out = self.frame(Vec::new());
        for _ in 1..n {
            out = self.frame(Vec::new());
        }
        out
    }

    fn key_ev(&self, key: Key, pressed: bool, mods: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: mods }
    }

    fn tap(&mut self, key: Key) {
        let down = self.key_ev(key, true, Modifiers::NONE);
        let up = self.key_ev(key, false, Modifiers::NONE);
        self.frame(vec![down, up]);
        self.idle();
    }

    fn key_chord(&mut self, mods: Modifiers, key: Key) {
        self.mods = mods;
        let down = self.key_ev(key, true, mods);
        self.frame(vec![down]);
        let up = self.key_ev(key, false, mods);
        self.frame(vec![up]);
        self.mods = Modifiers::NONE;
        self.idle();
    }

    /// 真实时序的一击：移过去、按下占一帧、抬起占一帧（egui 在抬起那帧结算 clicked）。
    fn click(&mut self, p: Pos2) {
        self.frame(vec![Event::PointerMoved(p)]);
        let down = Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
        self.frame(vec![down]);
        let up = Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
        self.frame(vec![up]);
        self.idle();
    }

    fn area(&self, id: &str) -> Option<Rect> {
        self.ctx.memory(|m| m.area_rect(egui::Id::new(id)))
    }
}

fn walk_text<F: FnMut(&str)>(shape: &egui::Shape, f: &mut F) {
    match shape {
        egui::Shape::Text(t) => f(t.galley.text()),
        egui::Shape::Vec(v) => {
            for s in v {
                walk_text(s, f);
            }
        }
        _ => {}
    }
}

fn painted_text(out: &FullOutput) -> String {
    let mut buf = String::new();
    for cs in &out.shapes {
        walk_text(&cs.shape, &mut |s| {
            buf.push_str(s);
            buf.push('\n');
        });
    }
    buf
}

/// 只取落在 `area` 里的文字（检查英文面板里有没有夹中文）。
fn texts_in(out: &FullOutput, area: Rect) -> Vec<String> {
    fn walk(shape: &egui::Shape, area: Rect, buf: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => {
                let r = Rect::from_min_size(t.pos, t.galley.size());
                if r.intersects(area) {
                    buf.push(t.galley.text().to_string());
                }
            }
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, area, buf);
                }
            }
            _ => {}
        }
    }
    let mut buf = Vec::new();
    for cs in &out.shapes {
        walk(&cs.shape, area, &mut buf);
    }
    buf
}

fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(c as u32, 0x2E80..=0x303F | 0x3040..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF)
    })
}

fn painted_circles(out: &FullOutput) -> Vec<egui::epaint::CircleShape> {
    fn walk(shape: &egui::Shape, acc: &mut Vec<egui::epaint::CircleShape>) {
        match shape {
            egui::Shape::Circle(c) => acc.push(c.clone()),
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, acc);
                }
            }
            _ => {}
        }
    }
    let mut acc = Vec::new();
    for cs in &out.shapes {
        walk(&cs.shape, &mut acc);
    }
    acc
}

fn painted_rects(out: &FullOutput) -> Vec<egui::epaint::RectShape> {
    fn walk(shape: &egui::Shape, acc: &mut Vec<egui::epaint::RectShape>) {
        match shape {
            egui::Shape::Rect(r) => acc.push(*r),
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, acc);
                }
            }
            _ => {}
        }
    }
    let mut acc = Vec::new();
    for cs in &out.shapes {
        walk(&cs.shape, &mut acc);
    }
    acc
}

/// 和 about/prefs/history/trash 同一套卡片：surface 底 + RADIUS_CARD，矩形与 Area 重合。
fn card_is(out: &FullOutput, area: Rect, fill: egui::Color32) -> bool {
    painted_rects(out).iter().any(|r| {
        r.fill == fill
            && r.rounding == egui::Rounding::same(theme::RADIUS_CARD)
            && (r.rect.min - area.min).length() < 2.0
            && (r.rect.max - area.max).length() < 2.0
    })
}

// ============================================================ 夹具

fn tmp_root(tag: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("f29-collection-{}", std::process::id()))
        .join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 写一批文档再建真工程（`Project::create` 会扫描、记字数、落盘）。
fn make_project(tag: &str, docs: &[(&str, &str)]) -> PathBuf {
    let dir = tmp_root(tag);
    for (rel, text) in docs {
        let p = dir.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&p, text).unwrap();
    }
    let _project = Project::create(&dir, "F29 测试").unwrap();
    dir
}

/// 打开工程并把当前标签挂到工程里某一篇上（正文由调用方给，可以和磁盘不同 = 未保存改动）。
fn attach(h: &mut H, dir: &Path, rel: &str, buffer_text: &str) {
    h.app.project = Some(Project::open(dir).unwrap());
    let d = h.app.doc_mut();
    d.path = Some(dir.join(rel));
    d.title = rel.rsplit('/').next().unwrap_or(rel).to_string();
    d.buffer = DocBuffer::from_text(buffer_text.to_string());
    d.disk_hash = fnv1a64(buffer_text.as_bytes());
    d.disk_text_hash = None;
    d.dirty = false;
    d.readonly = false;
    d.locked = false;
    d.show_welcome = false;
    h.idle();
    h.idle();
}

/// 工程目录下所有文件的 (相对路径, 内容哈希)：用来钉「只读」——前后必须一模一样。
fn file_hashes(dir: &Path) -> Vec<(String, u64)> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, u64)>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap()).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            if p.is_dir() {
                walk(base, &p, out);
            } else {
                let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
                out.push((rel, fnv1a64(&std::fs::read(&p).unwrap())));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out
}

/// 当前编辑 buffer 的快照：正文 / 光标 / 选区 / 版本 / 脏标记 / 长度。
#[derive(Debug, PartialEq, Eq)]
struct DocSnap {
    text: String,
    cursor: usize,
    anchor: Option<usize>,
    version: u64,
    dirty: bool,
    len: usize,
}

fn doc_snap(h: &H) -> DocSnap {
    let d = h.app.doc();
    DocSnap {
        text: d.buffer.slice(0..d.buffer.len_bytes()).to_string(),
        cursor: d.cursor,
        anchor: d.anchor,
        version: d.buffer.version(),
        dirty: d.dirty,
        len: d.buffer.len_bytes(),
    }
}

// ============================================================ 通读：顺序 / 章分隔 / 原文 / 切选 / 只读

#[test]
fn collection_reads_selected_chapters_in_order_with_separators_and_stays_read_only() {
    let texts = [
        ("第一卷/第一章.md", "# 第一章\n\n山门初雪落了一夜。\n\n他在门前扫雪。\n"),
        ("第一卷/第二章.md", "# 第二章\n\n第二日天晴，石阶见底。\n"),
        ("第二卷/第三章.md", "# 第三章\n\n风从北面来。\n"),
        ("附录.md", "# 附录\n\n年表草稿。\n"),
    ];
    let dir = make_project("read", &texts);
    let mut h = H::new(1481.0, WIN_H, "现场：还没保存的改动\n");
    attach(&mut h, &dir, "第一卷/第一章.md", "现场：还没保存的改动\n");
    // 编辑区里是未保存的改动，光标与选区都在某个位置
    h.app.doc_mut().dirty = true;
    h.app.doc_mut().cursor = 3;
    h.app.doc_mut().anchor = Some(1);
    h.idle();

    let files_before = file_hashes(&dir);
    let doc_before = doc_snap(&h);
    let manifest_before = h.app.project.as_ref().unwrap().manifest().clone();

    h.app.collection_open_panel();
    let out = h.settle(8);
    let txt = painted_text(&out);

    // ---- 面板本体：surface + RADIUS_CARD，完整落在窗口里
    let area = h.area("f29_collection_panel").expect("合集预览 Area 没建出来");
    assert!(card_is(&out, area, theme::surface()), "面板应是 surface + RADIUS_CARD 的单层卡片：{area:?}");
    let screen = Rect::from_min_size(Pos2::ZERO, h.size);
    assert!(screen.contains_rect(area), "面板应完整落在窗口里：{area:?}");
    assert!((h.app.collection.hits.panel.min - area.min).length() < 1.5, "hits.panel 应与 Area 重合");
    assert!(h.app.collection.hits.panel.contains_rect(h.app.collection.hits.close), "× 应在面板里");
    assert!(txt.contains("连续预览"), "面板标题没画出来：\n{txt}");
    assert!(txt.contains("只读预览"), "副标题应说明只读：\n{txt}");

    // ---- 清单：Binder 顺序、归档不进、默认全选
    let rels: Vec<&str> = h.app.collection.docs.iter().map(|d| d.rel.as_str()).collect();
    assert_eq!(rels, vec!["第一卷/第一章.md", "第一卷/第二章.md", "第二卷/第三章.md", "附录.md"], "按 manifest 顺序列出");
    assert_eq!(h.app.collection.selected, (0..4).collect::<BTreeSet<usize>>(), "第一次打开默认全选");
    assert_eq!(h.app.collection.loaded, vec![0, 1], "开卷只读第一批：两章");
    assert!(!h.app.collection.bodies.contains_key(&2), "后面章节的正文不该已经进内存");
    let total_bytes: usize = texts.iter().map(|(_, t)| t.len()).sum();
    let total_words: usize = texts.iter().map(|(_, t)| count_words(t) as usize).sum();
    assert_eq!(h.app.collection.bytes_loaded, texts[0].1.len() + texts[1].1.len());
    assert!(h.app.collection.bytes_loaded < total_bytes, "开卷不该把整本工程读进来");

    // ---- 画面：标题、统计、目录签、章分隔（出处小字）、原文正文
    for want in [
        "连续预览",
        &format!("已选 4 篇 · 共 {} 字", total_words),
        "# 第一章",
        "山门初雪落了一夜。",
        "他在门前扫雪。",
        "第一卷 / 第一章.md",
        "# 第二章",
        "第二日天晴，石阶见底。",
        "第一卷 / 第二章.md",
        "载入更多（还剩 2 篇）",
    ] {
        assert!(txt.contains(want), "开卷画面缺「{want}」：\n{txt}");
    }
    assert!(txt.contains("第一卷") && txt.contains("第二卷"), "卷名应作分组标题出现");
    assert!(!txt.contains("风从北面来。"), "还没载入的第三章正文不该出现");
    assert!(!txt.contains("第二卷 / 第三章.md"), "还没载入的章连章分隔都不该画");
    assert!(!txt.contains("**"), "夹具正文里没有加粗标记，画面上也不该凭空多出");
    // 记忆点：每章开头的「辑封」——一道 accent 色的空心装订孔，落在版心正中、两章上下排列
    let reader = h.app.collection.hits.reader;
    let rings: Vec<egui::epaint::CircleShape> = painted_circles(&out).into_iter().filter(|c| c.stroke.color == theme::accent() && (c.radius - 3.2).abs() < 0.05 && reader.contains(c.center)).collect();
    assert_eq!(rings.len(), 2, "已载入两章应各画一枚章分隔的装订孔（实际 {}）", rings.len());
    // 阅读区右侧给浮动滚动条留了 12pt，版心在剩下的宽度里居中
    let col_cx = reader.left() + (reader.width() - 12.0) * 0.5;
    assert!((rings[0].center.x - col_cx).abs() < 2.0, "装订孔应在版心正中：{:?} vs {col_cx}", rings[0].center);
    assert!((rings[1].center.x - rings[0].center.x).abs() < 0.5, "两章的装订孔应在同一条中轴上");
    assert!(rings[1].center.y > rings[0].center.y + 80.0, "两章的章分隔应按顺序上下排列");

    // ---- 载入下一批（等价于点「载入更多」按钮：走同一个 App 方法）
    assert_eq!(h.app.collection_load_more(), 2, "下一批再读两章");
    let out = h.settle(5);
    let txt = painted_text(&out);
    assert_eq!(h.app.collection.loaded, vec![0, 1, 2, 3]);
    assert_eq!(h.app.collection.bodies.len(), 4);
    assert_eq!(h.app.collection.bytes_loaded, total_bytes, "全部载入后 bytes_loaded = 四篇原文的 UTF-8 字节和");
    assert!(h.app.collection.bodies[&2].text == texts[2].1, "第三章就是磁盘上的原文（含 Markdown 标记）");
    for want in ["# 第三章", "风从北面来。", "第二卷 / 第三章.md", "# 附录", "年表草稿。", "附录.md", "已到合集末尾，共 4 篇。"] {
        assert!(txt.contains(want), "全载入后缺「{want}」：\n{txt}");
    }
    assert!(!txt.contains("载入更多"), "全载入后不该还有载入更多");
    assert!(h.app.collection.hits.load_more.is_none());
    let summary = format!("已选 4 篇 · 共 {} 字", total_words);
    assert!(txt.contains(&summary), "载入后统计应按实际字数：缺 {summary}");
    assert_eq!(lumen_gui::ui::collection::format_summary(&h.app.collection.summary(), true), summary);
    // 阅读顺序 = 选中顺序（画出来的先后）
    let pos = |needle: &str| txt.find(needle).unwrap_or_else(|| panic!("画面里找不到 {needle}"));
    assert!(pos("山门初雪落了一夜。") < pos("第二日天晴，石阶见底。"));
    assert!(pos("第二日天晴，石阶见底。") < pos("风从北面来。"));
    assert!(pos("风从北面来。") < pos("年表草稿。"));
    assert!(h.app.collection_load_more() == 0, "没有更多时是安全的空操作");

    // ---- 取消勾选第三章（真实点击目录签）：该章正文与章分隔立刻从预览消失
    let chip3 = h.app.collection.hits.chip_of(2).expect("第三章的目录签没有命中区");
    assert!(h.app.collection.hits.panel.contains_rect(chip3), "目录签应在面板里：{chip3:?}");
    h.click(chip3.center());
    let out = h.settle(5);
    let txt = painted_text(&out);
    assert_eq!(h.app.collection.selected, [0usize, 1, 3].into_iter().collect::<BTreeSet<usize>>(), "取消第三章后剩 3 篇");
    assert_eq!(h.app.collection.loaded, vec![0, 1], "选择变了：从头按新顺序重新载入第一批");
    assert!(!h.app.collection.bodies.contains_key(&2), "取消勾选的章正文不该留在内存里");
    assert!(!txt.contains("风从北面来。"), "取消勾选后该章正文不该再出现在预览：\n{txt}");
    assert!(!txt.contains("第二卷 / 第三章.md"), "取消勾选后它的章分隔也不该出现：\n{txt}");
    assert!(txt.contains("山门初雪落了一夜。") && txt.contains("第二日天晴，石阶见底。"));
    assert!(txt.contains("已选 3 篇"), "统计行应变成 3 篇：\n{txt}");
    assert!(h.app.collection.docs.len() == 4, "取消勾选不是删除：清单仍是 4 篇");
    assert!(h.app.collection.hits.chip_of(2).is_some(), "取消勾选后目录签仍在（只是没勾）");
    // 再载入下一批：跳过了第三章，直接是附录
    assert_eq!(h.app.collection_load_more(), 1);
    let out = h.settle(4);
    let txt = painted_text(&out);
    assert_eq!(h.app.collection.loaded, vec![0, 1, 3]);
    assert!(txt.contains("年表草稿。") && txt.contains("附录.md"), "取消第三章后附录应补上：\n{txt}");
    assert!(!txt.contains("风从北面来。"));
    assert!(txt.contains("已到合集末尾，共 3 篇。"));

    // ---- 只读：打开 / 载入 / 切选之后，工程文件、manifest、编辑 buffer 全都没变
    assert_eq!(file_hashes(&dir), files_before, "只读预览不该改动工程目录里的任何文件（含 project.json 与正文）");
    assert_eq!(doc_snap(&h), doc_before, "只读预览不该改编辑 buffer / 光标 / 选区 / 版本 / 脏标记");
    assert_eq!(h.app.project.as_ref().unwrap().manifest(), &manifest_before, "内存里的 manifest 也没变");
    assert!(h.app.doc().dirty, "未保存的改动仍留在编辑区");
    assert_eq!(h.app.docs.len(), 1, "没有多开标签、没有替换当前文档");

    // ---- 点 × 关闭：面板消失、正文缓存清空、选择记忆保留
    let close = h.app.collection.hits.close;
    h.click(close.center());
    let out = h.settle(4);
    assert!(!h.app.collection_open, "点 × 应关闭");
    assert!(!painted_text(&out).contains("连续预览"), "关闭后不该还画着面板");
    assert!(h.app.collection.loaded.is_empty() && h.app.collection.bodies.is_empty());
    assert_eq!(h.app.collection.bytes_loaded, 0, "关闭后正文不再占内存");
    assert!(h.app.collection.hits.chips.is_empty() && h.app.collection.hits.close == Rect::NOTHING, "关闭后清掉热区");
    assert_eq!(file_hashes(&dir), files_before);
    assert_eq!(doc_snap(&h), doc_before);
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 按钮载入 / 空态

#[test]
fn collection_load_more_button_and_empty_states_guide_the_next_step() {
    let owned: Vec<(String, String)> = (0..6)
        .map(|i| {
            let title = ["One", "Two", "Three", "Four", "Five", "Six"][i];
            let marker = ["Alpha", "Bravo", "Charlie", "Delta", "Echo", "Foxtrot"][i];
            (format!("Chapter {:02}.md", i + 1), format!("# {title}\n\n**Marker{marker}** 第{}篇正文。\n", i + 1))
        })
        .collect();
    let docs: Vec<(&str, &str)> = owned.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let dir = make_project("button", &docs);
    // 窗口高一点：四章加页脚仍在一屏里，才能真实点到第二枚「载入更多」按钮
    let mut h = H::new(1280.0, 1000.0, "draft\n");
    attach(&mut h, &dir, "Chapter 01.md", "draft\n");
    let files_before = file_hashes(&dir);
    let doc_before = doc_snap(&h);

    h.app.collection_open_panel();
    let out = h.settle(8);
    let txt = painted_text(&out);
    assert_eq!(h.app.collection.selected.len(), 6, "默认全选 6 篇");
    assert_eq!(h.app.collection.loaded, vec![0, 1], "小工程也按批读：开卷只读两章，不因为文件小就全读");
    assert_eq!(h.app.collection.bytes_loaded, owned[0].1.len() + owned[1].1.len());
    assert!(txt.contains("**MarkerAlpha** 第1篇正文。"), "原文视图保留 Markdown 标记（未被渲染/隐藏）：\n{txt}");
    assert!(txt.contains("MarkerBravo") && !txt.contains("MarkerCharlie"), "只画已载入的两章：\n{txt}");
    assert!(txt.contains("载入更多（还剩 4 篇）"), "{txt}");
    assert!(txt.contains("已选 6 篇 · 共 "), "统计：\n{txt}");
    // 选中的目录签：「不只是颜色」——实心墨块勾选框（13×13）+ accent_sel 底；此时已选 6 枚
    let ink = theme::ink();
    let checked_boxes = painted_rects(&out)
        .into_iter()
        .filter(|r| r.fill == ink && (r.rect.width() - 13.0).abs() < 0.6 && (r.rect.height() - 13.0).abs() < 0.6)
        .count();
    assert_eq!(checked_boxes, 6, "6 枚目录签各应画出一个实心勾选框");
    let sel_bg = painted_rects(&out)
        .into_iter()
        .filter(|r| r.fill == theme::accent_sel() && (r.rect.height() - 28.0).abs() < 0.6 && r.rect.width() > 60.0)
        .count();
    assert!(sel_bg >= 6, "选中的目录签应有 accent_sel 底色（实际 {sel_bg}）");

    // ---- 内容不满一屏时，「载入更多」按钮就在阅读区可视范围内，真实点击它
    let btn = h.app.collection.hits.load_more.expect("载入更多按钮没有命中区");
    let reader = h.app.collection.hits.reader;
    assert!(reader.width() > 300.0 && reader.height() > 120.0, "阅读区应有像样的尺寸：{reader:?}");
    assert!(reader.contains_rect(btn), "内容不满一屏时按钮应在阅读区可视范围内：{btn:?} vs {reader:?}");
    assert!(h.app.collection.hits.panel.contains_rect(btn));
    h.click(btn.center());
    let out = h.settle(5);
    let txt = painted_text(&out);
    assert_eq!(h.app.collection.loaded, vec![0, 1, 2, 3], "点一次「载入更多」再读两章");
    assert_eq!(h.app.collection.bytes_loaded, owned[0..4].iter().map(|(_, t)| t.len()).sum::<usize>());
    assert_eq!(h.app.collection.bodies.len(), 4);
    assert!(txt.contains("MarkerCharlie") && txt.contains("MarkerDelta"), "新载入的两章正文应出现：\n{txt}");
    assert!(!txt.contains("MarkerEcho") && !txt.contains("MarkerFoxtrot"), "还没载入的章正文不该出现");
    assert!(txt.contains("载入更多（还剩 2 篇）"), "{txt}");

    // 第二次点按钮：全部载入，按钮消失，换成「读完了」
    let btn2 = h.app.collection.hits.load_more.expect("第二批后还应有载入更多");
    assert!(h.app.collection.hits.reader.contains_rect(btn2), "两批内容仍不满一屏：{btn2:?} vs {:?}", h.app.collection.hits.reader);
    h.click(btn2.center());
    let out = h.settle(5);
    let txt = painted_text(&out);
    assert_eq!(h.app.collection.loaded, (0..6).collect::<Vec<usize>>());
    assert_eq!(h.app.collection.bodies.len(), 6);
    let total_bytes: usize = owned.iter().map(|(_, t)| t.len()).sum();
    let total_words: usize = owned.iter().map(|(_, t)| count_words(t) as usize).sum();
    assert_eq!(h.app.collection.bytes_loaded, total_bytes);
    assert!(h.app.collection.hits.load_more.is_none(), "全载入后不再有载入更多按钮");
    assert!(txt.contains("MarkerEcho") && txt.contains("MarkerFoxtrot"), "最后两章正文应出现：\n{txt}");
    assert!(txt.contains("已到合集末尾，共 6 篇。"), "应有一句安静的结尾：\n{txt}");
    assert!(!txt.contains("载入更多"), "全部载入后不该还有载入更多");
    for (i, (_, text)) in owned.iter().enumerate() {
        assert_eq!(&h.app.collection.bodies[&i].text, text, "第 {i} 章存的应是磁盘原文");
    }
    let expected_summary = format!("已选 6 篇 · 共 {} 字", total_words);
    assert_eq!(lumen_gui::ui::collection::format_summary(&h.app.collection.summary(), true), expected_summary);
    assert!(txt.contains(&expected_summary), "统计应为 {expected_summary}：\n{txt}");

    // ---- 清空：真实点击「清空」→ 空态引导（说清下一步），正文全部离开内存与画面
    let clear = h.app.collection.hits.clear_all;
    assert!(clear.height() >= 20.0 && clear.width() >= 24.0, "文字热区太小：{clear:?}");
    assert!(h.app.collection.hits.panel.contains_rect(clear));
    h.click(clear.center());
    let out = h.settle(5);
    let txt = painted_text(&out);
    assert!(h.app.collection.selected.is_empty(), "清空后没有选中任何章");
    assert!(h.app.collection.loaded.is_empty() && h.app.collection.bodies.is_empty());
    assert_eq!(h.app.collection.bytes_loaded, 0);
    assert!(h.app.collection.hits.load_more.is_none(), "空选时没有载入更多");
    assert!(h.app.collection.hits.reader == Rect::NOTHING, "空选时没有正文滚动区");
    assert!(txt.contains("还没有选中要读的章节"), "空选应给空态主句：\n{txt}");
    assert!(txt.contains("在上方勾选想读的章节，或点「全选」"), "空态应指出下一步：\n{txt}");
    assert!(txt.contains("已选 0 篇 · 共 0 字"), "统计应归零：\n{txt}");
    assert!(!txt.contains("MarkerAlpha") && !txt.contains("MarkerFoxtrot"), "清空后任何正文都不该出现：\n{txt}");
    // 没选任何章时，再点「清空」/ 调方法：安全的空操作
    assert!(!h.app.collection_clear_selection());
    assert!(!h.app.collection_toggle_doc(99), "越界下标是安全空操作");
    assert_eq!(h.app.collection_load_more(), 0, "空选时载入更多是安全的空操作");

    // ---- 全选：真实点击「全选」→ 回到全选并从第一章重新载入两章
    let all = h.app.collection.hits.select_all;
    assert!(all.height() >= 20.0 && all.width() >= 24.0, "文字热区太小：{all:?}");
    h.click(all.center());
    let out = h.settle(5);
    let txt = painted_text(&out);
    assert_eq!(h.app.collection.selected, (0..6).collect::<BTreeSet<usize>>(), "全选后 6 篇都在");
    assert_eq!(h.app.collection.loaded, vec![0, 1], "全选后从第一批重新开始");
    assert!(txt.contains("MarkerAlpha") && !txt.contains("MarkerCharlie"), "全选后开卷只画前两章：\n{txt}");
    assert!(txt.contains(&expected_summary), "{txt}");
    assert!(!h.app.collection_select_all(), "已经全选时再点全选是空操作（不打断阅读位置）");
    assert_eq!(h.app.collection.loaded, vec![0, 1], "空操作不会重载");

    // 只读：整场操作下来工程文件与编辑 buffer 未变
    assert_eq!(file_hashes(&dir), files_before, "按钮 / 清空 / 全选都不该写任何文件");
    assert_eq!(doc_snap(&h), doc_before, "编辑 buffer 未被改动");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 大工程：按需载入 + 滚到底自动续读

#[test]
fn collection_lazy_loads_big_chapters_and_auto_loads_when_scrolled_to_the_bottom() {
    let mut owned: Vec<(String, String)> = Vec::new();
    for i in 0..6 {
        let mut body = format!("# Chapter {}\n\n", i + 1);
        for line in 0..90 {
            body.push_str(&format!("第{}章的正文第{}行，山色入帘青。\n\n", i + 1, line + 1));
        }
        body.push_str(&format!("ZZMARKER-{}-END\n", i + 1));
        owned.push((format!("Chapter {:02}.md", i + 1), body));
    }
    let docs: Vec<(&str, &str)> = owned.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let dir = make_project("lazy", &docs);
    let mut h = H::new(1280.0, WIN_H, "draft\n");
    attach(&mut h, &dir, "Chapter 01.md", "draft\n");
    let files_before = file_hashes(&dir);
    let doc_before = doc_snap(&h);
    let total_bytes: usize = owned.iter().map(|(_, t)| t.len()).sum();
    let first_two: usize = owned[0..2].iter().map(|(_, t)| t.len()).sum();
    assert!(total_bytes > 20_000, "夹具应是「大工程」：总共 {total_bytes} 字节");

    h.app.collection_open_panel();
    let out = h.settle(8);
    let txt = painted_text(&out);
    assert_eq!(h.app.collection.loaded, vec![0, 1], "开卷只读前两章");
    assert!(h.app.collection.loaded.len() < 6, "打开后已载入章数应小于总数");
    assert_eq!(h.app.collection.bytes_loaded, first_two, "bytes_loaded 只算前两章原文");
    assert!(h.app.collection.bytes_loaded * 2 < total_bytes, "开卷读入的字节应远小于整本（{} / {}）", h.app.collection.bytes_loaded, total_bytes);
    assert_eq!(h.app.collection.bodies.len(), 2, "内存里只有两章正文");
    for i in 2..6 {
        assert!(!h.app.collection.bodies.contains_key(&i), "第 {} 章正文还没进内存", i + 1);
    }
    // 已载入的两章完整排到了章末（含最后一行标记）；没载入的章一个字都不画
    for i in 0..2 {
        assert!(txt.contains(&format!("ZZMARKER-{}-END", i + 1)), "第 {} 章的最后一行应已排出（已载入的章完整可读）", i + 1);
    }
    for i in 2..6 {
        assert!(!txt.contains(&format!("ZZMARKER-{}-END", i + 1)), "第 {} 章还没载入，不该出现在画面里", i + 1);
    }
    assert!(!txt.contains(&format!("Chapter {:02} —", 3)));
    assert!(txt.contains("载入更多（还剩 4 篇）"), "下方应有载入更多：\n{}", &txt[..txt.len().min(400)]);
    let reader = h.app.collection.hits.reader;
    assert!(reader.height() > 200.0 && reader.height() < 800.0, "阅读区应有装得下正文的高度：{reader:?}");
    let panel = h.app.collection.hits.panel;
    assert!(panel.contains_rect(reader), "阅读区应在面板里");
    let btn = h.app.collection.hits.load_more.expect("按钮命中区");
    assert!(!reader.contains_rect(btn), "大工程开卷时按钮在首屏之外（要滚下去才看得到）：{btn:?} vs {reader:?}");

    // ---- 用真滚轮往下读：滚到离底部够近时自动载入下一批
    let at = Pos2::new(reader.center().x, reader.top() + 80.0);
    h.frame(vec![Event::PointerMoved(at)]);
    h.idle();
    let mut grew_at = None;
    for step in 0..120 {
        let _ = h.frame(vec![
            Event::PointerMoved(at),
            Event::MouseWheel { unit: MouseWheelUnit::Point, delta: Vec2::new(0.0, -600.0), modifiers: Modifiers::NONE },
        ]);
        if h.app.collection.loaded.len() > 2 {
            grew_at = Some(step);
            break;
        }
    }
    let grew_at = grew_at.expect("滚到接近底部应自动载入下一批");
    assert!(grew_at > 0, "刚打开（没滚动）不该自动多读");
    let out = h.settle(6);
    let loaded_after_scroll = h.app.collection.loaded.clone();
    assert!(loaded_after_scroll.len() > 2, "滚动后已载入章数应增加：{loaded_after_scroll:?}");
    assert_eq!(&loaded_after_scroll[..2], &[0, 1], "已载入序列是已选序列的前缀，顺序不变");
    let n_after = loaded_after_scroll.len();
    let expect_bytes: usize = loaded_after_scroll.iter().map(|&i| owned[i].1.len()).sum();
    assert_eq!(h.app.collection.bytes_loaded, expect_bytes, "bytes_loaded 随载入同步增长");
    assert!(h.app.collection.bytes_loaded > first_two);
    assert!(h.app.collection.bodies.len() == n_after);
    let txt = painted_text(&out);
    let newest = n_after - 1;
    assert!(txt.contains(&format!("ZZMARKER-{}-END", newest + 1)), "新载入的第 {} 章正文应出现（完整到章末）", newest + 1);
    assert!(txt.contains(&format!("第{}章的正文第1行，山色入帘青。", newest + 1)));
    for i in n_after..6 {
        assert!(!h.app.collection.bodies.contains_key(&i), "第 {} 章仍未载入", i + 1);
        assert!(!txt.contains(&format!("ZZMARKER-{}-END", i + 1)), "第 {} 章正文不该出现", i + 1);
    }

    // 继续滚到底：剩下的章按需补上，直到整本都在内存里
    for _round in 0..4 {
        if h.app.collection.loaded.len() >= 6 {
            break;
        }
        for _ in 0..160 {
            let _ = h.frame(vec![
                Event::PointerMoved(at),
                Event::MouseWheel { unit: MouseWheelUnit::Point, delta: Vec2::new(0.0, -700.0), modifiers: Modifiers::NONE },
            ]);
            if h.app.collection.loaded.len() >= 6 {
                break;
            }
        }
        h.settle(3);
    }
    let out = h.settle(6);
    assert_eq!(h.app.collection.loaded, (0..6).collect::<Vec<usize>>(), "一路滚下去应能连续读到最后一章");
    assert_eq!(h.app.collection.bytes_loaded, total_bytes);
    assert!(h.app.collection.hits.load_more.is_none(), "全部载入后按钮消失");
    let txt = painted_text(&out);
    for i in 1..=6 {
        assert!(txt.contains(&format!("ZZMARKER-{i}-END")), "第 {i} 章的最后一行应在画面里（已全部载入）");
    }
    assert!(txt.contains("已到合集末尾，共 6 篇。"));
    let total_words: usize = owned.iter().map(|(_, t)| count_words(t) as usize).sum();
    assert_eq!(
        h.app.collection.summary(),
        lumen_gui::ui::collection::SelectionSummary { count: 6, words: total_words, pending: 0 },
        "全载入后字数应按六篇实际正文合计"
    );
    let summary = format!("已选 6 篇 · 共 {} 字", lumen_gui::ui::collection::thousands(total_words));
    assert!(txt.contains(&summary), "全载入后统计应为 {summary}");
    assert_eq!(lumen_gui::ui::collection::format_summary(&h.app.collection.summary(), true), summary);

    // 只读：一路滚动、自动载入也没有写任何东西
    assert_eq!(file_hashes(&dir), files_before, "滚动与按需载入不该改动工程文件");
    assert_eq!(doc_snap(&h), doc_before, "编辑 buffer 未被改动");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 记忆选择 / 遮罩不穿透 / Esc

#[test]
fn collection_remembers_selection_between_opens_and_scrim_swallows_clicks() {
    let dir = make_project(
        "remember",
        &[
            ("ch1.md", "# One\n\nAlpha body.\n"),
            ("ch2.md", "# Two\n\nBravo body.\n"),
            ("ch3.md", "# Three\n\nCharlie body.\n"),
            ("ch4.md", "# Four\n\nDelta body.\n"),
        ],
    );
    let mut h = H::new(1481.0, WIN_H, "editor buffer stays\n");
    attach(&mut h, &dir, "ch1.md", "editor buffer stays\n");
    h.app.doc_mut().dirty = true;
    h.app.doc_mut().cursor = 5;
    h.idle();
    let doc_before = doc_snap(&h);
    let files_before = file_hashes(&dir);

    h.app.collection_open_panel();
    h.settle(6);
    assert_eq!(h.app.collection.selected, (0..4).collect::<BTreeSet<usize>>(), "首次打开默认全选");
    assert_eq!(h.app.collection.loaded, vec![0, 1]);

    // 取消勾选第二章（真实点击目录签）：它的正文立刻消失，第三章补上来；清单仍 4 篇
    let chip2 = h.app.collection.hits.chip_of(1).expect("第二章目录签");
    h.click(chip2.center());
    let out = h.settle(5);
    let txt = painted_text(&out);
    assert_eq!(h.app.collection.selected, [0usize, 2, 3].into_iter().collect::<BTreeSet<usize>>());
    assert_eq!(h.app.collection.loaded, vec![0, 2], "按新顺序重新载入前两批：ch1、ch3");
    assert_eq!(h.app.collection.bodies.len(), 2);
    assert!(!h.app.collection.bodies.contains_key(&1), "取消勾选的章正文不留内存");
    assert!(!txt.contains("Bravo body."), "取消勾选后该章正文不该出现：\n{txt}");
    assert!(!txt.contains("ch2.md"), "取消勾选后它的章分隔出处小字也不该出现：\n{txt}");
    assert!(txt.contains("Alpha body.") && txt.contains("Charlie body."), "剩下的章按顺序接上：\n{txt}");
    assert!(txt.contains("已选 3 篇"), "统计应变成 3 篇：\n{txt}");
    assert!(h.app.collection.docs.len() == 4, "取消勾选不是删除");
    assert!(h.app.collection.hits.chip_of(1).is_some(), "目录签还在，只是没勾");
    assert_eq!(doc_snap(&h), doc_before, "切选不该动编辑 buffer");
    assert_eq!(file_hashes(&dir), files_before, "切选不该改任何文件");

    // 点面板内空白处（右侧留白）：不关
    let panel = h.app.collection.hits.panel;
    let inside = Pos2::new(panel.right() - 70.0, panel.top() + 300.0);
    assert!(panel.contains(inside));
    h.click(inside);
    h.settle(2);
    assert!(h.app.collection_open, "点面板内部不该关闭");
    assert_eq!(h.app.collection.selected.len(), 3, "点空白处也不改选择");

    // × 关闭：忘掉正文、保留选择记忆
    let close = h.app.collection.hits.close;
    h.click(close.center());
    let out = h.settle(4);
    assert!(!h.app.collection_open, "点 × 应关闭");
    assert!(!painted_text(&out).contains("连续预览"));
    assert!(h.app.collection.loaded.is_empty() && h.app.collection.bodies.is_empty() && h.app.collection.bytes_loaded == 0);
    assert_eq!(h.app.collection.selected.len(), 3, "收起面板保留选择记忆");
    assert!(h.app.collection.touched, "用户改过选择");

    // 再打开：按上次的选择恢复（不是重新全选），正文按需重新读入
    h.app.collection_open_panel();
    let out = h.settle(6);
    assert_eq!(h.app.collection.selected, [0usize, 2, 3].into_iter().collect::<BTreeSet<usize>>());
    assert_eq!(h.app.collection.loaded, vec![0, 2]);
    let txt = painted_text(&out);
    assert!(txt.contains("已选 3 篇"), "{txt}");
    assert!(!txt.contains("Bravo body."));
    assert!(txt.contains("Charlie body."));
    assert_eq!(h.app.collection.bytes_loaded, "Alpha body.".len() + "Charlie body.".len() + 2 * "# Three\n\n".len());

    // 点遮罩（面板外、编辑区里）：关闭，且这一下不穿透到编辑区
    let outside = Pos2::new(230.0, 420.0);
    assert!(!panel.contains(outside), "测试点应在面板外：{outside:?} vs {panel:?}");
    let before = doc_snap(&h);
    h.click(outside);
    h.settle(3);
    assert!(!h.app.collection_open, "点面板外的遮罩应关闭");
    assert_eq!(doc_snap(&h), before, "关面板的这一下不能穿透到编辑区（正文 / 光标 / 选区 / 版本都不变）");
    assert_eq!(file_hashes(&dir), files_before);
    assert!(h.app.doc().dirty, "未保存标记不变");

    // Esc：打开（外部直接置位也行）→ Esc 关闭
    h.app.collection_open = true;
    let out = h.settle(6);
    assert!(h.app.collection_open);
    assert!(painted_text(&out).contains("连续预览"));
    assert_eq!(h.app.collection.selected.len(), 3, "外部置位打开也按记忆恢复选择");
    h.tap(Key::Escape);
    h.settle(2);
    assert!(!h.app.collection_open, "Esc 应关闭合集预览");
    let out = h.settle(3);
    assert!(!painted_text(&out).contains("连续预览"));
    assert_eq!(doc_snap(&h), before, "Esc 关闭不改编辑 buffer");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 缺失 / 空章 / 非工程 / 无文档

#[test]
fn collection_flags_missing_and_empty_chapters_without_failing_the_rest() {
    let dir = make_project(
        "missing",
        &[
            ("a.md", "# A\n\nA-for-alpha 正文。\n"),
            ("b.md", "# B\n\nB-for-bravo 正文。\n"),
            ("c.md", "\n\n"),
            ("d.md", "# D\n\nD-for-delta 正文。\n"),
        ],
    );
    // 建工程之后把 b 删掉：manifest 里还登记着，磁盘上没有了
    std::fs::remove_file(dir.join("b.md")).unwrap();
    let mut h = H::new(1480.0, WIN_H, "draft\n");
    attach(&mut h, &dir, "a.md", "draft\n");
    let doc_before = doc_snap(&h);
    h.app.collection_open_panel();
    let out = h.settle(8);
    let txt = painted_text(&out);

    assert_eq!(h.app.collection.docs.len(), 4, "缺失的文档仍列在清单里（可勾选 / 跳过）");
    assert!(h.app.collection.docs[1].exists == false, "b.md 应标为缺失");
    assert_eq!(h.app.collection.loaded, vec![0, 1], "开卷两章：a 与缺失的 b");
    assert_eq!(h.app.collection.bytes_loaded, "# A\n\nA-for-alpha 正文。\n".len(), "缺失的章计入 loaded，但不计入 bytes_loaded");
    assert!(h.app.collection.bodies[&1].error.is_some(), "b 的失败原因记在 LoadedChapter.error 里");
    assert!(txt.contains("A-for-alpha 正文。"), "其余章节应正常显示：\n{txt}");
    assert!(txt.contains("缺失"), "缺失的章应在目录签上标明：\n{txt}");
    assert!(txt.contains("找不到这一章的文件"), "读不到时说明原因：\n{txt}");
    assert!(txt.contains("b.md"), "缺失原因里点名是哪一篇：\n{txt}");
    assert!(txt.contains("取消勾选可以跳过"), "缺失说明应给下一步：\n{txt}");
    assert!(!txt.contains("D-for-delta"), "d 还没载入");

    // 缺失的章仍可跳过：取消勾选 b → 它不再出现在阅读流里，c 补上来
    let bchip = h.app.collection.hits.chip_of(1).expect("缺失章的目录签仍可点");
    h.click(bchip.center());
    let out = h.settle(5);
    let txt = painted_text(&out);
    assert_eq!(h.app.collection.selected, [0usize, 2, 3].into_iter().collect::<BTreeSet<usize>>());
    assert_eq!(h.app.collection.loaded, vec![0, 2], "跳过 b 后重排：先载入 a 与空章 c");
    assert!(!txt.contains("找不到这一章的文件"), "跳过缺失章后不再显示它的错误：\n{txt}");
    assert!(txt.contains("A-for-alpha 正文。"));
    assert!(txt.contains("这一章还是空的。"), "空章应给一句人话而不是一片空白：\n{txt}");
    assert_eq!(h.app.collection.bytes_loaded, "# A\n\nA-for-alpha 正文。\n".len() + "\n\n".len(), "缺失章不计字节；空章 c 读进来的只是两个换行");
    // 再载入：d 正常读出来
    assert_eq!(h.app.collection_load_more(), 1);
    let txt = painted_text(&h.settle(4));
    assert_eq!(h.app.collection.loaded, vec![0, 2, 3]);
    assert!(txt.contains("D-for-delta 正文。"), "{txt}");
    assert!(txt.contains("已到合集末尾，共 3 篇。"));
    assert_eq!(doc_snap(&h), doc_before, "缺失 / 空章都不影响编辑 buffer");
    let _ = std::fs::remove_dir_all(&dir);

    // ---- 纯 ASCII 的工程 + 英文界面：缺失说明是英文且不夹中文
    let dir_en = make_project("missing-en", &[("alpha.md", "Alpha body.\n"), ("bravo.md", "Bravo body.\n")]);
    std::fs::remove_file(dir_en.join("bravo.md")).unwrap();
    let mut h = H::new(1481.0, WIN_H, "plain draft\n");
    h.app.lang = Lang::En;
    h.app.project = Some(Project::open(&dir_en).unwrap());
    h.idle();
    h.app.collection_open_panel();
    let out = h.settle(8);
    let joined = texts_in(&out, h.app.collection.hits.panel).join("\n");
    assert!(joined.contains("Continuous preview"), "{joined}");
    assert!(joined.contains("missing"), "英文界面应在目录签上标 missing：{joined}");
    assert!(joined.contains("The file for this chapter is missing: bravo.md"), "英文缺失原因：{joined}");
    assert!(joined.contains("Untick it to skip it"), "英文缺失说明应给下一步：{joined}");
    assert!(!has_cjk(&joined), "英文面板夹了中文：{joined}");
    let _ = std::fs::remove_dir_all(&dir_en);
}

#[test]
fn collection_shows_clear_gates_for_no_project_and_empty_project_in_both_languages() {
    // 1) 没有工程：面板照常打开，说清为什么、下一步做什么；不崩
    let mut h = H::new(1481.0, WIN_H, "plain draft\n");
    h.app.collection_open_panel();
    let out = h.settle(6);
    let txt = painted_text(&out);
    assert!(txt.contains("连续预览"), "{txt}");
    assert!(txt.contains("只在工程里可用"), "非工程应看到提示：\n{txt}");
    assert!(txt.contains("先打开或新建一个工程"), "应给出下一步：\n{txt}");
    let area = h.area("f29_collection_panel").expect("没有工程也应画面板（带说明）");
    assert!(card_is(&out, area, theme::surface()), "空态也是同一张 surface 卡片");
    assert!(area.height() > 90.0 && area.height() < WIN_H, "空态面板高度应随内容：{area:?}");
    assert!(Rect::from_min_size(Pos2::ZERO, h.size).contains_rect(area));
    assert!(h.app.collection.hits.panel.contains_rect(h.app.collection.hits.close));
    assert!(h.app.collection.docs.is_empty() && h.app.collection.selected.is_empty() && h.app.collection.loaded.is_empty());
    assert_eq!(h.app.collection_load_more(), 0, "没有工程时载入更多是安全空操作");
    assert!(!h.app.collection_toggle_doc(0));
    assert!(!h.app.collection_select_all());
    assert!(!h.app.collection_clear_selection());

    // 英文：面板里不夹中文
    h.app.lang = Lang::En;
    let out = h.settle(4);
    let joined = texts_in(&out, h.app.collection.hits.panel).join("\n");
    assert!(joined.contains("Continuous preview"), "{joined}");
    assert!(joined.contains("works inside a project"), "{joined}");
    assert!(joined.contains("Open or create a project first"), "{joined}");
    assert!(joined.contains("Read-only"), "副标题应说明只读：{joined}");
    assert!(!has_cjk(&joined), "英文面板夹了中文：{joined}");
    h.tap(Key::Escape);
    assert!(!h.app.collection_open);
    assert!(!painted_text(&h.settle(3)).contains("Continuous preview"));

    // 2) 空工程：没有可预览的文档，说清归档不会出现、下一步做什么
    let dir = tmp_root("empty-project");
    let _project = Project::create(&dir, "Empty").unwrap();
    let mut h = H::new(1481.0, WIN_H, "plain draft\n");
    h.app.project = Some(Project::open(&dir).unwrap());
    h.idle();
    h.app.collection_open_panel();
    let out = h.settle(6);
    let txt = painted_text(&out);
    assert!(txt.contains("连续预览"), "{txt}");
    assert!(txt.contains("还没有可预览的章节"), "空工程应看到提示：\n{txt}");
    assert!(txt.contains("归档的文档不会出现在这里"), "应说明归档为何不在：\n{txt}");
    assert!(txt.contains("先在侧栏新建或导入一份文档"), "应给出下一步：\n{txt}");
    assert!(h.app.collection.docs.is_empty() && h.app.collection.selected.is_empty());
    assert_eq!(h.app.collection_load_more(), 0);
    assert!(h.area("f29_collection_panel").is_some());
    h.app.lang = Lang::En;
    let out = h.settle(4);
    let joined = texts_in(&out, h.app.collection.hits.panel).join("\n");
    assert!(joined.contains("No chapters to preview in this project yet"), "{joined}");
    assert!(joined.contains("Archived documents are left out"), "{joined}");
    assert!(!has_cjk(&joined), "英文面板夹了中文：{joined}");
    h.tap(Key::Escape);
    assert!(!h.app.collection_open);
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 入口：菜单 / 命令面板 / 快捷键

#[test]
fn collection_entry_is_reachable_from_menu_palette_and_shortcut() {
    use lumen_gui::ui::titlebar::{menu_items, MenuAction};
    let mut app = LumenApp::new_for_test();
    let menu_dir = make_project("entry-menu", &[]);
    assert!(!menu_items(&app, 3).iter().any(|(l, _, _, _)| l.contains("连续预览")), "无工程时视图菜单不该有连续预览");
    assert!(menu_items(&app, 4).is_empty());
    assert!(!lumen_gui::ui::palette::visible_items_for_test(&app).iter().any(|(id, ..)| *id == "view.collection"));
    app.project = Some(Project::open(&menu_dir).unwrap());
    let view = menu_items(&app, 4);
    let item = view
        .iter()
        .find(|(l, _, _, _)| l.contains("连续预览"))
        .unwrap_or_else(|| panic!("工程菜单缺连续预览：{:?}", view.iter().map(|i| i.0).collect::<Vec<_>>()));
    assert_eq!(item.0, "连续预览…");
    assert_eq!(item.1, "Ctrl+Shift+P", "菜单右侧应显示真实键位");
    assert!(item.2.is_none());
    assert!(item.3 == MenuAction::ShowCollection, "菜单项应派发 ShowCollection");
    // 插入没挤掉邻居
    assert!(view.iter().any(|(l, _, _, _)| l.contains("版本历史")));
    assert!(view.iter().any(|(l, _, _, _)| l.contains("回收站")));
    app.lang = Lang::En;
    let en_view: Vec<String> = menu_items(&app, 4).into_iter().map(|(l, _, _, _)| l.to_string()).collect();
    assert!(en_view.iter().any(|l| l == "Continuous preview…"), "英文工程菜单缺条目：{en_view:?}");
    assert!(!en_view.iter().any(|l| has_cjk(l)), "英文菜单夹了中文：{en_view:?}");

    let pal = lumen_gui::ui::palette::all_items_for_test();
    let pit = pal.iter().find(|(id, _, _)| *id == "view.collection").expect("命令面板缺 view.collection");
    assert_eq!(pit.1, "连续预览");
    assert_eq!(pit.2, "Continuous preview");
    assert!(!has_cjk(pit.2), "命令面板英文名夹了中文");
    assert!(pal.iter().any(|(id, _, _)| *id == "view.history"), "命令面板原有条目还在");
    assert!(pal.iter().any(|(id, _, _)| *id == "view.trash"), "命令面板原有条目还在");

    let sc = lumen_gui::shortcuts::ALL.iter().find(|s| s.id == "view.collection").expect("shortcuts::ALL 缺 view.collection");
    assert_eq!(sc.keys, "Ctrl+Shift+P");
    assert_eq!(lumen_gui::shortcuts::hint("view.collection"), "Ctrl+Shift+P");
    assert!(!sc.zh.is_empty() && !sc.en.is_empty());
    assert!(!has_cjk(sc.en), "快捷键英文说明夹了中文");
    assert_eq!(lumen_gui::shortcuts::hint("view.history"), "Ctrl+Shift+H", "原有键位没被改");
    assert_eq!(lumen_gui::shortcuts::hint("view.palette"), "Ctrl+K", "原有键位没被改");

    // ---- 快捷键真按：Ctrl+Shift+P 开，再按关（无工程也能开面板看到说明而不是崩）
    let mut h = H::new(1481.0, WIN_H, "plain draft\n");
    h.key_chord(ctrl_shift(), Key::P);
    assert!(h.app.collection_open, "Ctrl+Shift+P 应打开合集预览");
    let txt = painted_text(&h.settle(6));
    assert!(txt.contains("连续预览") && txt.contains("只在工程里可用"), "{txt}");
    assert!(!h.app.palette_open && !h.app.find_open && !h.app.history_open && !h.app.prefs_open, "不该顺带打开别的浮层");
    h.key_chord(ctrl_shift(), Key::P);
    assert!(!h.app.collection_open, "再按一次 Ctrl+Shift+P 应收起");
    let out = h.settle(3);
    assert!(!painted_text(&out).contains("连续预览"));
    // 无工程：命令面板搜「连续预览」搜不到，Enter 不命中（工程专属作用域）。
    h.app.palette_open = true;
    h.app.palette_query = "连续预览".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    h.app.palette_just_opened = false;
    h.app.palette_focus_pending = false;
    h.settle(3);
    h.tap(Key::Enter);
    h.idle();
    assert!(!h.app.collection_open, "无工程时命令面板不该命中连续预览");
    h.tap(Key::Escape);
    h.idle();
    // 打开工程后：命令面板真执行：搜「连续预览」→ Enter → 面板打开，命令面板收起
    h.app.project = Some(Project::open(&menu_dir).unwrap());
    h.app.sidebar.mode = Some(lumen_gui::sidebar::Mode::Binder);
    h.settle(2);
    h.app.palette_open = true;
    h.app.palette_query = "连续预览".into();
    h.app.palette_index = 0;
    h.app.palette_armed = true;
    h.app.palette_just_opened = false;
    h.app.palette_focus_pending = false;
    h.settle(2);
    h.tap(Key::Enter);
    h.idle();
    assert!(h.app.collection_open, "有工程时命令面板里执行连续预览应打开面板");
    assert!(!h.app.palette_open, "执行后命令面板应收起");
    let out = h.settle(5);
    assert!(painted_text(&out).contains("连续预览"), "从命令面板打开后应画出面板");
    // Esc 关闭
    h.tap(Key::Escape);
    assert!(!h.app.collection_open, "Esc 应关闭合集预览");
    let out = h.settle(3);
    assert!(!painted_text(&out).contains("连续预览"), "关闭后不再画面板");
    let _ = std::fs::remove_dir_all(&menu_dir);
}

// ============================================================ 小窗口（640×420）：面板完整落在窗口里

#[test]
fn collection_panel_fits_a_small_window() {
    let dir = make_project(
        "small",
        &[
            ("第一卷/第一章.md", "# 第一章\n\n山门初雪落了一夜。\n"),
            ("第一卷/第二章.md", "# 第二章\n\n第二日天晴。\n"),
            ("第二卷/第三章.md", "# 第三章\n\n风从北面来。\n"),
            ("附录.md", "# 附录\n\n年表草稿。\n"),
        ],
    );
    let mut h = H::new(640.0, 420.0, "draft\n");
    attach(&mut h, &dir, "第一卷/第一章.md", "draft\n");
    h.app.collection_open_panel();
    let out = h.settle(8);
    let hit = h.app.collection.hits.clone();
    let screen = Rect::from_min_size(Pos2::ZERO, h.size);
    assert!(screen.contains_rect(hit.panel), "640×420 下面板跑出窗口：{:?}", hit.panel);
    assert!(hit.panel.width() > 480.0, "小窗面板应吃满可用宽度：{:?}", hit.panel);
    assert!(hit.panel.height() > 240.0, "小窗面板不该被压扁：{:?}", hit.panel);
    assert!(hit.panel.contains_rect(hit.close), "× 应在面板里");
    assert!(hit.panel.contains_rect(hit.select_all) && hit.panel.contains_rect(hit.clear_all), "全选 / 清空 应可见");
    for i in 0..4 {
        let chip = hit.chip_of(i).unwrap_or_else(|| panic!("小窗口下第 {i} 篇的目录签没有画出"));
        assert!(hit.panel.contains_rect(chip), "目录签 {i} 应在面板里：{chip:?} vs {:?}", hit.panel);
        assert!(chip.height() >= 24.0, "目录签命中高度应 >= 24：{chip:?}");
    }
    assert!(hit.reader.height() > 60.0, "阅读区应仍有一块可读的高度：{:?}", hit.reader);
    let txt = painted_text(&out);
    for want in ["连续预览", "已选 4 篇", "第一章", "第一卷 / 第一章.md", "第一卷 / 第二章.md", "山门初雪落了一夜。", "第二日天晴。"] {
        assert!(txt.contains(want), "小窗口面板里缺「{want}」：\n{txt}");
    }
    // 切到英文（长副标题要换行）也不截断、不重叠：面板仍在窗口里，按钮仍在面板里
    h.app.lang = Lang::En;
    let out = h.settle(5);
    let hit2 = h.app.collection.hits.clone();
    assert!(screen.contains_rect(hit2.panel), "英文 640×420 下面板跑出窗口：{:?}", hit2.panel);
    assert!(hit2.panel.contains_rect(hit2.close), "英文下 × 仍在面板里");
    assert!(hit2.panel.contains_rect(hit2.select_all) && hit2.panel.contains_rect(hit2.clear_all), "英文下全选 / 清空仍在面板里");
    assert!(hit2.reader.height() > 40.0, "英文下阅读区不应被挤没：{:?}", hit2.reader);
    assert!(hit2.load_more.is_some(), "英文小窗下还有没载入的章，按钮状态仍在");
    // 小窗里阅读区仍能用滚轮往下读：滚到接近底部自动载入下一批
    let at = Pos2::new(hit2.reader.center().x, hit2.reader.top() + 8.0);
    h.frame(vec![Event::PointerMoved(at)]);
    h.idle();
    let mut grew = false;
    for _ in 0..120 {
        let _ = h.frame(vec![
            Event::PointerMoved(at),
            Event::MouseWheel { unit: MouseWheelUnit::Point, delta: Vec2::new(0.0, -300.0), modifiers: Modifiers::NONE },
        ]);
        if h.app.collection.loaded.len() > 2 {
            grew = true;
            break;
        }
    }
    assert!(grew, "640×420 英文界面下，阅读区滚到底应自动载入下一批（reader={:?}）", h.app.collection.hits.reader);
    let _out2 = h.settle(5);
    assert!(h.app.collection.loaded.len() >= 4, "小窗滚动后已载入章数应增加");
    let joined = texts_in(&out, hit2.panel).join("\n");
    assert!(joined.contains("Select all") && joined.contains("Clear"), "英文按钮文案：{joined}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 无障碍：真实 accesskit 树

#[test]
fn collection_accesskit_tree_exposes_dialog_checkboxes_headings_and_buttons() {
    use egui::accesskit::{Role, Toggled, TreeUpdate};

    let dir = make_project(
        "a11y",
        &[
            ("ch1.md", "# One\n\nAlpha body.\n"),
            ("ch2.md", "# Two\n\nBravo body.\n"),
            ("ch3.md", "# Three\n\nCharlie body.\n"),
            ("ch4.md", "# Four\n\nDelta body.\n"),
        ],
    );
    let mut h = H::new(1481.0, WIN_H, "plain draft\n");
    attach(&mut h, &dir, "ch1.md", "plain draft\n");
    h.ctx.enable_accesskit();
    h.idle();
    h.app.collection_open_panel();
    let _ = h.settle(8);
    let out = h.frame(Vec::new());
    let upd: TreeUpdate = out.platform_output.accesskit_update.clone().expect("打开 accesskit 后帧输出应有 TreeUpdate");
    let named = |upd: &TreeUpdate, role: Role, name: &str| -> usize {
        upd.nodes
            .iter()
            .filter(|(_, n)| n.role() == role && n.name().unwrap_or("") == name)
            .count()
    };
    let toggled_of = |upd: &TreeUpdate, name: &str| -> Option<Toggled> {
        upd.nodes
            .iter()
            .find(|(_, n)| n.role() == Role::CheckBox && n.name().unwrap_or("") == name)
            .and_then(|(_, n)| n.toggled())
    };

    // 对话框：整张面板是一个有名字的 Dialog
    assert_eq!(named(&upd, Role::Dialog, "连续预览"), 1, "面板应是名为「连续预览」的 Dialog");
    // 目录签：每一篇都是一个 CheckBox，名字就是章名，选中态走 toggled（读屏念「已勾选」）
    for name in ["ch1", "ch2", "ch3", "ch4"] {
        assert_eq!(toggled_of(&upd, name), Some(Toggled::True), "默认全选：{name} 应是已勾选状态");
    }
    let checked: Vec<String> = upd
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::CheckBox)
        .map(|(_, n)| format!("{}={:?}", n.name().unwrap_or(""), n.toggled()))
        .collect();
    assert_eq!(checked.len(), 4, "应恰好 4 枚 CheckBox：{checked:?}");
    // 按钮：全选 / 清空 / × / 载入更多，名字就是画面上的字
    let button_names: Vec<String> = upd
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::Button)
        .map(|(_, n)| n.name().unwrap_or("").to_string())
        .collect();
    for name in ["全选", "清空", "关闭连续预览", "载入更多（还剩 2 篇）"] {
        assert!(button_names.iter().any(|n| n == name), "读屏树里缺按钮「{name}」：{button_names:?}");
    }
    // 正文区域：只读文档 + 已载入章的 Heading
    assert_eq!(named(&upd, Role::Document, "合集正文（只读）"), 1, "读屏树里应有正文文档区域");
    assert_eq!(named(&upd, Role::Heading, "ch1"), 1, "已载入的第一章应有 Heading 节点");
    assert_eq!(named(&upd, Role::Heading, "ch2"), 1, "已载入的第二章应有 Heading 节点");
    assert_eq!(named(&upd, Role::Heading, "ch3"), 0, "还没载入的第三章不该有 Heading（还没排进正文）");

    // 取消勾选第二章（真实点击）：它的 CheckBox 变成未勾选，Heading 也随重排消失
    let chip = h.app.collection.hits.chip_of(1).expect("ch2 目录签");
    h.click(chip.center());
    let _ = h.settle(4);
    let out = h.frame(Vec::new());
    let upd: TreeUpdate = out.platform_output.accesskit_update.clone().expect("TreeUpdate");
    assert_eq!(toggled_of(&upd, "ch1"), Some(Toggled::True));
    assert_eq!(toggled_of(&upd, "ch2"), Some(Toggled::False), "取消勾选后读屏应听到未勾选");
    assert_eq!(toggled_of(&upd, "ch3"), Some(Toggled::True));
    assert_eq!(named(&upd, Role::Heading, "ch2"), 0, "取消勾选后 ch2 不再排在正文里（应无 Heading）");
    assert_eq!(named(&upd, Role::Heading, "ch3"), 1, "ch3 补上来后应有 Heading");

    // 清空选择：空态是 Paragraph，主句可读；「全选」「清空」仍是有名字的按钮
    let clear = h.app.collection.hits.clear_all;
    h.click(clear.center());
    let _ = h.settle(4);
    let out = h.frame(Vec::new());
    let upd: TreeUpdate = out.platform_output.accesskit_update.clone().expect("TreeUpdate");
    assert_eq!(named(&upd, Role::Paragraph, "还没有选中要读的章节"), 1, "空态主句应进读屏树");
    assert_eq!(named(&upd, Role::Document, "合集正文（只读）"), 0, "空选时没有正文文档区域");
    assert_eq!(named(&upd, Role::Button, "全选"), 1);
    assert!(
        upd.nodes.iter().filter(|(_, n)| n.role() == Role::CheckBox).all(|(_, n)| n.toggled() == Some(Toggled::False)),
        "清空后所有目录签都是未勾选"
    );

    // 英文界面：Dialog / 按钮 / 目录签的名字跟着变，不夹中文
    h.app.lang = Lang::En;
    let _ = h.settle(4);
    let out = h.frame(Vec::new());
    let upd: TreeUpdate = out.platform_output.accesskit_update.clone().expect("TreeUpdate");
    assert_eq!(named(&upd, Role::Dialog, "Continuous preview"), 1, "英文 Dialog 名");
    for name in ["Select all", "Clear", "Close continuous preview"] {
        assert_eq!(named(&upd, Role::Button, name), 1, "英文读屏树里应有一个按钮「{name}」");
    }
    for name in ["ch1", "ch2", "ch3", "ch4"] {
        assert_eq!(toggled_of(&upd, name), Some(Toggled::False), "英文下目录签 CheckBox 仍在且为未勾选：{name}");
    }
    let dialog_names: Vec<String> = upd
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::Dialog)
        .map(|(_, n)| n.name().unwrap_or("").to_string())
        .collect();
    assert!(dialog_names.iter().any(|n| n == "Continuous preview"));
    let _ = std::fs::remove_dir_all(&dir);
}


// ============================================================ 折行 / 归档不进清单

#[test]
fn collection_wraps_long_lines_to_the_reading_column() {
    let long_line = "山色入帘青，".repeat(48);
    let text = format!("# Long\n\n{long_line}\n\n尾行。\n");
    let dir = make_project("wrap", &[("long.md", text.as_str())]);
    let mut h = H::new(1280.0, WIN_H, "draft\n");
    attach(&mut h, &dir, "long.md", "draft\n");
    h.app.collection_open_panel();
    let out = h.settle(8);
    assert_eq!(h.app.collection.loaded, vec![0], "只有一篇：首批就载入");
    assert_eq!(h.app.collection.bytes_loaded, text.len());
    let txt = painted_text(&out);
    assert!(txt.contains("# Long"), "原文的标题标记照原样显示：\n{txt}");
    assert!(txt.contains("尾行。"), "长行后面的正文照常排出：\n{txt}");
    fn walk(shape: &egui::Shape, acc: &mut Vec<std::sync::Arc<egui::Galley>>) {
        match shape {
            egui::Shape::Text(t) => acc.push(t.galley.clone()),
            egui::Shape::Vec(v) => {
                for s in v {
                    walk(s, acc);
                }
            }
            _ => {}
        }
    }
    let mut galleys = Vec::new();
    for cs in &out.shapes {
        walk(&cs.shape, &mut galleys);
    }
    let body = galleys.iter().find(|g| g.text().starts_with("山色入帘青，")).expect("正文长行的 galley 没画出来");
    assert_eq!(body.text(), long_line, "折行只发生在排版层：正文原文完整保留，一个字不丢");
    assert!(body.rows.len() >= 4, "288 个汉字在 680pt 版心里应折成多行，实际 {} 行", body.rows.len());
    let reader = h.app.collection.hits.reader;
    let col_w = (reader.width() - 12.0).min(680.0);
    assert!(body.size().x <= col_w + 0.6, "折行后不得超出阅读栏宽：{:.1} > {:.1}", body.size().x, col_w);
    assert!(
        (body.size().x - col_w).abs() < 30.0,
        "折行应把版心用到接近栏宽（而不是挤成窄条）：{:.1} / {:.1}",
        body.size().x,
        col_w
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn collection_leaves_archived_documents_out() {
    let dir = make_project(
        "archived",
        &[
            ("a.md", "# A\n\nAlpha body.\n"),
            ("b.md", "# B\n\nBravo archived body.\n"),
            ("c.md", "# C\n\nCharlie body.\n"),
        ],
    );
    // 归档 b：manifest 保留它（回收站/归档区还能看到），但连续预览不该列它、读它
    let mut project = Project::open(&dir).unwrap();
    project.archive("b.md").unwrap();
    project.save().unwrap();
    let mut h = H::new(1280.0, WIN_H, "draft\n");
    h.app.project = Some(Project::open(&dir).unwrap());
    h.idle();
    h.app.collection_open_panel();
    let out = h.settle(8);
    let txt = painted_text(&out);
    let rels: Vec<&str> = h.app.collection.docs.iter().map(|d| d.rel.as_str()).collect();
    assert_eq!(rels, vec!["a.md", "c.md"], "归档的 b.md 不进清单：{rels:?}");
    assert_eq!(h.app.collection.selected.len(), 2);
    assert!(h.app.collection.bodies.len() == 2);
    assert!(txt.contains("Alpha body.") && txt.contains("Charlie body."), "其余两篇照常连读：\n{txt}");
    assert!(!txt.contains("Bravo archived body."), "归档正文不该出现在预览里");
    assert!(!txt.contains("b.md"), "归档的路径也不该出现在目录签或章分隔里");
    assert!(h.app.collection.hits.load_more.is_none(), "选中的两篇都已在首批载入");
    assert!(h.app.collection.hits.chip_of(1).is_some() && h.app.collection.hits.chip_of(2).is_none(), "只有两枚目录签");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ P2 墨色 kit：合集通读旧浮层迁移验收（2026-12-15）

/// 合集连续预览：
/// - × → kit 图标幽灵：hover mix(surface,ink,7%)；
/// - 「全选 / 清空」→ kit Ghost：静止无底；可用项 hover 中性墨 7% / pressed 13%；不可用项不画底、不响应；
/// - 「载入更多」→ kit Secondary：rest surface_2 → hover 中性墨 7% → pressed 13%（不再用 line_soft 描边）；
/// - 目录签：选中仍 accent_sel + 13×13 实心墨勾（旧视觉/旧断言保留），hover 选中项不冲掉；清空后未选项 hover 中性墨 7%、勾选框是 surface_2 实心浅面（不再画描边）。
#[test]
fn kit_states_drive_collection_buttons_and_picker_chips() {
    let owned: Vec<(String, String)> = (0..6)
        .map(|i| {
            let title = format!("Chapter {:02}", i + 1);
            let rel = if i < 3 { format!("第一卷/{title}.md") } else { format!("{title}.md") };
            (rel, format!("# {title}\n\n第{}篇正文。\n", i + 1))
        })
        .collect();
    let refs: Vec<(&str, &str)> = owned.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let dir = make_project("kitstates", &refs);
    let mut h = H::new(1280.0, 1000.0, "draft\n");
    attach(&mut h, &dir, "第一卷/Chapter 01.md", "draft\n");
    h.app.collection_open_panel();
    let _out = h.settle(8);
    let surface = theme::surface();
    let s2 = theme::surface_2();
    let ink = theme::ink();
    let has = |out: &FullOutput, rect: Rect, fill: egui::Color32| painted_rects(out).iter().any(|r| r.rect == rect && r.fill == fill);

    let hits = h.app.collection.hits.clone();
    let close = hits.close;
    let chip0 = hits.chips.iter().find(|(idx, _)| *idx == 0).expect("第 0 章目录签").1;
    let load = hits.load_more.expect("6 篇工程首批只载入 2 篇，应有载入更多");

    // × hover：中性墨 7%
    let _ = h.frame(vec![Event::PointerMoved(close.center())]);
    let out_c = h.idle();
    assert!(has(&out_c, close, theme::mix(surface, ink, 0.07)), "× hover = mix(surface, ink, 7%)");
    assert!(!has(&out_c, close, theme::hover()), "× hover 不再是旧 theme::hover");
    // 目录签：默认全选 → accent_sel 持续；hover 选中项仍是 accent_sel；13×13 实心墨勾仍在
    let _ = h.frame(vec![Event::PointerMoved(chip0.center())]);
    let out_chip = h.idle();
    assert!(has(&out_chip, chip0, theme::accent_sel()), "已选目录签悬停仍是 accent_sel");
    assert!(!has(&out_chip, chip0, theme::mix(surface, ink, 0.07)), "已选目录签涂 hover 中性底");
    let chk = Rect::from_min_size(Pos2::new(chip0.left() + 9.0, chip0.center().y - 6.5), Vec2::splat(13.0));
    let ink_boxes = painted_rects(&out_chip).iter().filter(|r| r.fill == ink && r.rect.center().distance(chip0.center()) < 80.0 && (r.rect.width() - 13.0).abs() < 0.6).count();
    assert!(ink_boxes >= 1, "目录签的实心墨勾应保留（chip0 附近应至少有 1 个 13×13 ink 块，chk={chk:?}）");
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(4.0, 4.0))]);

    // 载入更多（Secondary）：rest surface_2 → hover 中性 7% → pressed 13%；rect 不因状态改变
    let out = h.idle();
    assert!(has(&out, load, s2), "载入更多静止 = surface_2 实底");
    let _ = h.frame(vec![Event::PointerMoved(load.center())]);
    let out = h.idle();
    assert!(has(&out, load, theme::mix(s2, ink, 0.07)), "载入更多 hover = mix(surface_2, ink, 7%)");
    assert_eq!(h.app.collection.hits.load_more, Some(load), "hover 不改按钮 rect");
    let down = Event::PointerButton { pos: load.center(), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
    let out = h.frame(vec![down]);
    assert!(has(&out, load, theme::mix(s2, ink, 0.13)), "载入更多 pressed = mix(surface_2, ink, 13%)");
    let up = Event::PointerButton { pos: load.center(), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    let _ = h.frame(vec![up]);
    let _ = h.settle(5);
    assert!(h.app.collection.loaded.len() >= 4, "真实点载入更多仍应载入下一批");

    // 全选/清空：默认全选时「全选」禁用（无底），「清空」可用（hover 中性 7%、pressed 13%）
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(4.0, 4.0))]);
    let out = h.idle();
    let hits = h.app.collection.hits.clone();
    let all0 = hits.select_all;
    let clear0 = hits.clear_all;
    assert!(!painted_rects(&out).iter().any(|r| r.rect == all0), "全选禁用时幽灵按钮不应画底");
    assert!(!has(&out, clear0, s2), "清空是幽灵按钮，静止无底");
    let _ = h.frame(vec![Event::PointerMoved(clear0.center())]);
    let out = h.idle();
    assert!(has(&out, clear0, theme::mix(surface, ink, 0.07)), "清空 hover = mix(surface, ink, 7%)");
    let down = Event::PointerButton { pos: clear0.center(), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
    let out = h.frame(vec![down]);
    assert!(has(&out, clear0, theme::mix(surface, ink, 0.13)), "清空 pressed = mix(surface, ink, 13%)");
    let up = Event::PointerButton { pos: clear0.center(), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    let _ = h.frame(vec![up]);
    let _ = h.settle(5);
    assert!(h.app.collection.selected.is_empty(), "真实点清空后应无选中");

    // 清空后：清空变禁用（无底不响应），全选变可用（hover 中性 7%）；未选目录签 hover 中性 7%、勾选框为 surface_2 实心浅面（无描边）
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(4.0, 4.0))]);
    let out = h.idle();
    let hits = h.app.collection.hits.clone();
    let all1 = hits.select_all;
    let clear1 = hits.clear_all;
    let chip1 = hits.chips.iter().find(|(idx, _)| *idx == 0).expect("第 0 章目录签仍在").1;
    assert_eq!(all1, all0, "清空后全选按钮几何不变");
    assert_eq!(clear1, clear0, "清空后清空按钮几何不变");
    assert!(!painted_rects(&out).iter().any(|r| r.rect == clear1), "清空禁用时不应画底");
    let _ = h.frame(vec![Event::PointerMoved(all1.center())]);
    let out = h.idle();
    assert!(has(&out, all1, theme::mix(surface, ink, 0.07)), "全选可用 hover = mix(surface, ink, 7%)");
    let _ = h.frame(vec![Event::PointerMoved(chip1.center())]);
    let out = h.idle();
    assert!(has(&out, chip1, theme::mix(surface, ink, 0.07)), "未选目录签 hover = mix(surface, ink, 7%)");
    assert!(!has(&out, chip1, theme::accent_wash()), "未选目录签仅 hover 不应是 accent_wash");
    let chk1 = Rect::from_min_size(Pos2::new(chip1.left() + 9.0, chip1.center().y - 6.5), Vec2::splat(13.0));
    assert!(has(&out, chk1, theme::mix(s2, ink, 0.07)), "悬停中的未选勾选框 = surface_2 向 ink 7%（实心浅面，不再画描边）");
    for r in painted_rects(&out) {
        if r.rect == chip1 || r.rect == chk1 {
            assert_eq!(r.stroke.width, 0.0, "目录签/勾选框不应再用描边：{r:?}");
        }
    }
    // 移开指针：未选目录签与勾选框回到静止 surface_2 实心浅面
    let _ = h.frame(vec![Event::PointerMoved(Pos2::new(4.0, 4.0))]);
    let out = h.idle();
    assert!(has(&out, chk1, s2), "未选目录签的勾选框静止 = surface_2 实心浅面");
    let _ = std::fs::remove_dir_all(&dir);
}