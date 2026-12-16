//! F-15（第一半）：图片块的 alt 作为读屏名字（editor 渲染层）。
//!
//! 真实 egui/accesskit 树断言：打开 accesskit 跑帧，读 `FullOutput.platform_output.accesskit_update`，
//! 在节点里找 `Role::Image` 的名字。另带回归：图片块照常解码/绘制、普通文字照常画、
//! 光标进图片行回到源码、accesskit 节点不抢编辑区的按下与 F-11 缩放手柄的拖拽。
//!
//! 每个 Harness 用不同宽度：`ui/editor.rs` 的换行缓存是进程级 static，同文件的用例并行跑时
//! 靠列宽把 key 错开（同 `headless.rs` 的约定）。

use egui::accesskit::{Role, TreeUpdate};
use egui::{Event, FullOutput, PointerButton, Pos2, RawInput, Rect, Vec2};
use orditex_core::{DocBuffer, TextBuffer};
use orditex_gui::app::OrditexApp;
use orditex_syntax::RenderMode;

/// 合成帧的时间步长（假装 60fps，和 headless.rs 一致）
const DT: f64 = 1.0 / 60.0;

struct H {
    ctx: egui::Context,
    app: OrditexApp,
    t: f64,
    size: Vec2,
}

impl H {
    /// 打开一份文档：路径落在 `dir/doc.md`（图片相对路径的基准），隐藏档，光标在文末。
    /// 先跑两帧让字体/行表就位，再打开 accesskit（之后每一帧都带完整 TreeUpdate）。
    fn new(width: f32, text: &str, dir: &std::path::Path) -> Self {
        let ctx = egui::Context::default();
        orditex_gui::fonts::install(&ctx);
        let mut app = OrditexApp::new_for_test();
        app.doc_mut().buffer = DocBuffer::from_text(text.to_string());
        app.doc_mut().path = Some(dir.join("doc.md"));
        app.render_mode = RenderMode::Hidden;
        app.doc_mut().cursor = app.doc().buffer.len_bytes();
        let mut h = Self { ctx, app, t: 0.0, size: Vec2::new(width, 800.0) };
        h.idle();
        h.idle();
        h.ctx.enable_accesskit();
        h.idle();
        h
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.t),
            predicted_dt: DT as f32,
            events,
            focused: true,
            ..Default::default()
        };
        let Self { ctx, app, .. } = self;
        let out = ctx.run(raw, |c| app.ui(c));
        self.t += DT;
        out
    }

    fn idle(&mut self) {
        self.frame(Vec::new());
    }

    /// 跑一帧并取这一帧的无障碍树更新。
    fn tree(&mut self) -> TreeUpdate {
        let out = self.frame(Vec::new());
        out.platform_output
            .accesskit_update
            .expect("已 enable_accesskit，帧输出里应有 accesskit_update")
    }

    fn button(&self, p: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }
}

fn f15_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("f15-a11y-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn f15_png(dir: &std::path::Path, name: &str, w: u32, h: u32) -> std::path::PathBuf {
    let path = dir.join(name);
    let mut img = image::RgbaImage::new(w, h);
    for (x, y, p) in img.enumerate_pixels_mut() {
        *p = image::Rgba([(x % 256) as u8, (y % 256) as u8, 180, 255]);
    }
    img.save(&path).unwrap();
    path
}

/// 无障碍树里所有 Image 角色的节点：(名字, 边界)。
fn image_nodes(upd: &TreeUpdate) -> Vec<(String, Option<egui::accesskit::Rect>)> {
    upd.nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::Image)
        .map(|(_, n)| (n.name().unwrap_or("").to_string(), n.bounds()))
        .collect()
}

/// 这一帧画出去的所有文字（含嵌套的 `Shape::Vec`）。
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

/// 画出来的文字三元组：(文字, 左上角, 尺寸)——用来找一行可点的文字。
fn text_shapes(out: &FullOutput) -> Vec<(String, Pos2, Vec2)> {
    fn walk(shape: &egui::Shape, acc: &mut Vec<(String, Pos2, Vec2)>) {
        match shape {
            egui::Shape::Text(t) => acc.push((t.galley.text().to_string(), t.pos, t.galley.size())),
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

// ============================================================ 1. alt = 读屏名字

#[test]
fn alt_is_the_accessible_name_of_the_image_block() {
    let dir = f15_dir("alt");
    f15_png(&dir, "pic.png", 64, 48);
    let mut h = H::new(1100.0, "开头一行普通文字\n![封面图](pic.png)\n结尾一行普通文字\n", &dir);
    assert!(h.app.image_cache.loads >= 1, "隐藏档下图片块应被解码上传一次");
    assert_eq!(h.app.image_cache.loads, 1, "同一张图只该解码上传一次");

    let out = h.frame(Vec::new());
    let upd = out.platform_output.accesskit_update.clone().expect("打开 accesskit 后帧输出应有 TreeUpdate");
    let imgs = image_nodes(&upd);
    assert_eq!(imgs.len(), 1, "应恰好有一个 Role::Image 节点：{imgs:?}");
    assert_eq!(imgs[0].0, "封面图", "Image 节点的名字应是 alt（trim 后）");
    let b = imgs[0].1.expect("Image 节点应带边界");
    // 64x48 的 PNG 按自然尺寸显示：边界就是画出来的图片块（不是整行/整个编辑区）
    assert!((b.x1 - b.x0 - 64.0).abs() < 0.01, "节点宽度应等于图片显示宽度 64：{b:?}");
    assert!((b.y1 - b.y0 - 48.0).abs() < 0.01, "节点高度应等于图片显示高度 48：{b:?}");
    let er = h.app.last_editor_rect;
    assert!(
        b.x0 >= er.left() as f64 - 0.5 && b.x1 <= er.right() as f64 + 0.5 && b.y0 >= er.top() as f64 - 0.5 && b.y1 <= er.bottom() as f64 + 0.5,
        "节点边界应落在编辑区里：{b:?} vs {er:?}"
    );

    // 回归：普通文字照常绘制；图片行画成图片（不再画源码，也不是缺图占位）
    let txt = painted_text(&out);
    assert!(txt.contains("开头一行普通文字"), "普通文字应照常绘制：{txt}");
    assert!(txt.contains("结尾一行普通文字"), "普通文字应照常绘制：{txt}");
    assert!(!txt.contains("![封面图]"), "渲染成图片块后不该再画源码：{txt}");
    assert!(!txt.contains("图片无法显示"), "图能解码，不该是占位：{txt}");

    // 光标进图片行 + 仅当前行档 → 显示源码（可编辑）；这一行不再报 Image 节点
    h.app.render_mode = RenderMode::CursorLine;
    let b2 = h.app.doc().buffer.line_to_byte(2).expect("第 2 行应是图片行");
    h.app.doc_mut().cursor = b2;
    h.idle();
    let out = h.frame(Vec::new());
    let flat: String = painted_text(&out).chars().filter(|c| *c != '\n').collect();
    assert!(flat.contains("![封面图](pic.png)"), "光标在图片行时应显示源码：{flat}");
    let upd = out.platform_output.accesskit_update.clone().expect("TreeUpdate");
    assert!(image_nodes(&upd).is_empty(), "回到源码编辑时不该再报 Image 节点：{:?}", image_nodes(&upd));

    // 光标移走 → 又是图片块，节点回来（同名、同边界）
    h.app.render_mode = RenderMode::Hidden;
    h.app.doc_mut().cursor = h.app.doc().buffer.len_bytes();
    h.idle();
    let upd = h.tree();
    let imgs = image_nodes(&upd);
    assert_eq!(imgs.len(), 1, "光标移走后应重新报 Image 节点：{imgs:?}");
    assert_eq!(imgs[0].0, "封面图");
    assert_eq!(imgs[0].1, Some(b), "滚动没变，节点边界应和之前一致（id/几何稳定）");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 2. 缺图 / 解码失败

#[test]
fn missing_image_name_keeps_alt_and_reports_missing_with_src() {
    let dir = f15_dir("missing");
    let mut h = H::new(1101.0, "![封面图](nope.png)\n", &dir);
    assert_eq!(h.app.image_cache.loads, 0, "缺图不该去解码");
    let out = h.frame(Vec::new());
    let upd = out.platform_output.accesskit_update.clone().expect("TreeUpdate");
    let imgs = image_nodes(&upd);
    assert_eq!(imgs.len(), 1, "缺图占位块也应有 Image 节点：{imgs:?}");
    let name = imgs[0].0.clone();
    assert!(name.contains("封面图"), "缺图名字里应保留 alt：{name}");
    assert!(name.contains("缺失"), "缺图名字应带缺失状态：{name}");
    assert!(name.contains("nope.png"), "缺图名字应带 src 方便定位：{name}");
    assert_eq!(name, "封面图（图片缺失：nope.png）");
    let b = imgs[0].1.expect("占位块应带边界");
    assert!(b.x1 - b.x0 > 10.0 && b.y1 - b.y0 > 10.0, "占位块边界应非空：{b:?}");
    // 视觉占位文案照旧
    let txt = painted_text(&out);
    assert!(txt.contains("图片无法显示：nope.png"), "占位文案照旧：{txt}");
    assert_eq!(h.app.image_cache.loads, 0);

    // alt 为空的缺图：不出现空名字/空括号，直接说缺的是哪个文件
    let mut h2 = H::new(1102.0, "![](nope.png)\n", &dir);
    let upd = h2.tree();
    let imgs = image_nodes(&upd);
    assert_eq!(imgs.len(), 1, "缺图占位块也应有 Image 节点：{imgs:?}");
    assert_eq!(imgs[0].0, "图片缺失：nope.png");
    assert_eq!(h2.app.image_cache.loads, 0);

    // 文件在、但不是合法图片（解码失败 → drawn=false）：同样按缺失态报名字
    std::fs::write(dir.join("broken.png"), b"not a png at all").unwrap();
    let mut h3 = H::new(1103.0, "![坏图](broken.png)\n", &dir);
    let out = h3.frame(Vec::new());
    let upd = out.platform_output.accesskit_update.clone().expect("TreeUpdate");
    let imgs = image_nodes(&upd);
    assert_eq!(imgs.len(), 1, "解码失败的占位块也应有 Image 节点：{imgs:?}");
    assert_eq!(imgs[0].0, "坏图（图片缺失：broken.png）", "解码失败按缺失态报名字");
    assert!(painted_text(&out).contains("图片无法显示：broken.png"), "解码失败应画占位文案");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 3. alt 为空 / 名字规则

#[test]
fn empty_alt_falls_back_to_file_name_then_localized_label() {
    let dir = f15_dir("empty-alt");
    f15_png(&dir, "pic.png", 64, 48);
    std::fs::create_dir_all(dir.join("images")).unwrap();
    f15_png(&dir.join("images"), "sub.png", 32, 32);

    // alt 空 → 文件名
    let mut h = H::new(1104.0, "![](pic.png)\n", &dir);
    assert!(h.app.image_cache.loads >= 1, "空 alt 的图也要正常解码显示");
    let upd = h.tree();
    let imgs = image_nodes(&upd);
    assert_eq!(imgs.len(), 1, "应有 Image 节点：{imgs:?}");
    assert_eq!(imgs[0].0, "pic.png", "alt 为空应退回文件名");
    assert!(!imgs[0].0.trim().is_empty(), "名字不能为空");

    // alt 纯空白 + 带子目录的 src → 只取文件名
    let mut h2 = H::new(1105.0, "![   ](images/sub.png)\n", &dir);
    let upd = h2.tree();
    let imgs = image_nodes(&upd);
    assert_eq!(imgs.len(), 1, "应有 Image 节点：{imgs:?}");
    assert_eq!(imgs[0].0, "sub.png", "纯空白 alt 等同空；多级路径只念文件名");

    // 名字规则单测（中/英 × 正常/缺图 × alt 有/空白/无）
    use orditex_gui::ui::editor::image_block_a11y_name as name;
    assert_eq!(name("封面图", "images/a.png", true, true), "封面图");
    assert_eq!(name("  封面图  ", "pic.png", true, true), "封面图", "alt 要 trim");
    assert_eq!(name("cover", "pic.png", true, true), "cover");
    assert_eq!(name("", "images/a.png", true, true), "a.png");
    assert_eq!(name("   ", "images/a.png", true, false), "a.png");
    assert_eq!(name("", r"images\a.png", true, true), "a.png", "反斜杠路径同样取文件名");
    assert_eq!(name("", "", true, true), "图片");
    assert_eq!(name("", "", true, false), "Image");
    assert_eq!(name("", "nope.png", false, true), "图片缺失：nope.png");
    assert_eq!(name("", "nope.png", false, false), "Image missing: nope.png");
    assert_eq!(name("封面图", "nope.png", false, true), "封面图（图片缺失：nope.png）");
    assert_eq!(name(" 封面图 ", "nope.png", false, true), "封面图（图片缺失：nope.png）");
    assert_eq!(name("cover", "nope.png", false, false), "cover (image missing: nope.png)");
    assert_eq!(name("cover", "nope.png", true, false), "cover");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 4. 指针回归：a11y 节点不抢点击/拖拽

#[test]
fn accesskit_image_node_does_not_steal_pointer_or_the_resize_drag() {
    let dir = f15_dir("pointer");
    f15_png(&dir, "pic.png", 64, 48);
    let mut h = H::new(1106.0, "开头一行普通文字\n![封面图](pic.png)\n结尾一行普通文字\n", &dir);
    let out = h.frame(Vec::new());
    let upd = out.platform_output.accesskit_update.clone().expect("TreeUpdate");
    let imgs = image_nodes(&upd);
    assert_eq!(imgs.len(), 1, "应有且只有一个 Image 节点：{imgs:?}");
    let b = imgs[0].1.expect("Image 节点应有边界");
    let (x0, y0, x1, y1) = (b.x0 as f32, b.y0 as f32, b.x1 as f32, b.y1 as f32);

    // 1) 图片正中按下：hover-only 的 Image 节点不参与 click/drag 命中，按下仍归编辑区（editor_area）
    let center = Pos2::new((x0 + x1) * 0.5, (y0 + y1) * 0.5);
    // 节点用的是 a11y::interact_with 里 ui.interact 的同一个 Id：直接读它的 Response 看谁接住了指针。
    // （不能只看 editor_area.is_pointer_button_down_on：它还看 potential_drag_id，Sense::click() 时仍为 true。
    //   负对照实测：把 Sense::hover() 换成 Sense::click() → img.clicked()==true、按下帧 img.is_pointer_button_down_on()==true。）
    let img_id = egui::Id::new(("image-block", 1usize));
    h.frame(vec![Event::PointerMoved(center)]);
    let _ = h.frame(vec![h.button(center, true)]);
    let area = h.ctx.read_response(egui::Id::new("editor_area")).expect("editor_area 应已注册");
    let img = h.ctx.read_response(img_id).expect("Image 节点（accesskit 同 id 的 widget）应已注册");
    assert!(area.is_pointer_button_down_on(), "按下应仍落在编辑区上");
    assert!(!img.is_pointer_button_down_on(), "a11y 的 Image 节点不该把按下从编辑区抢走");
    let _ = h.frame(vec![h.button(center, false)]);
    let area = h.ctx.read_response(egui::Id::new("editor_area")).expect("editor_area 应已注册");
    let img = h.ctx.read_response(img_id).expect("Image 节点应已注册");
    assert!(area.clicked(), "图片块上的单击应仍由编辑区接住（editor_area.clicked）");
    assert!(!img.clicked(), "a11y 的 Image 节点不该接住单击（失败说明 Sense 不是 hover-only）");
    assert!(h.app.image_resize.is_none(), "图片正中不是缩放手柄，不该进入缩放");

    // 2) F-11 缩放手柄（右下角）照旧：悬停 → 按下进入缩放 → 左拖变窄 → 松手退出
    let handle = Pos2::new(x1 - 2.0, y1 - 2.0);
    h.frame(vec![Event::PointerMoved(handle)]);
    let _ = h.frame(vec![h.button(handle, true)]);
    let rs = h.app.image_resize.clone().expect("F-11 缩放手柄按下后应进入缩放状态");
    assert_eq!(rs.src, "pic.png");
    let start_w = rs.start_w;
    let target = Pos2::new(handle.x - 20.0, handle.y);
    let _ = h.frame(vec![Event::PointerMoved(target)]);
    let rs = h.app.image_resize.clone().expect("拖拽中应仍在缩放状态");
    assert!(rs.cur_w < start_w, "左拖应把图变窄：start_w={start_w} cur_w={}", rs.cur_w);
    let saved = h.app.image_widths.get("pic.png").copied().expect("拖拽应把新宽度写进 image_widths");
    assert!((saved - rs.cur_w).abs() <= 1.0, "image_widths 应跟着拖拽走：saved={saved} cur_w={}", rs.cur_w);
    let _ = h.frame(vec![h.button(target, false)]);
    assert!(h.app.image_resize.is_none(), "松手后应退出缩放状态");

    // 3) 普通文字行照旧能点：点在行上把光标挪到那一行
    let out = h.frame(Vec::new());
    let shapes = text_shapes(&out);
    let (tp, tsize) = shapes
        .iter()
        .find(|(t, _, _)| t.contains("开头一行普通文字"))
        .map(|(_, p, s)| (*p, *s))
        .expect("第一行文字应照常绘制");
    let click_at = tp + Vec2::new(20.0, tsize.y * 0.5);
    h.frame(vec![Event::PointerMoved(click_at)]);
    let _ = h.frame(vec![h.button(click_at, true)]);
    let _ = h.frame(vec![h.button(click_at, false)]);
    let cur = h.app.doc().cursor;
    let (line, _col) = h.app.doc().buffer.byte_to_line_col(cur).expect("光标应在文档内");
    assert_eq!(line, 1, "点第一行文字后光标应落在第 1 行（cursor={cur}）");
    assert!(cur > 0, "点在第一行文字中间，光标不该还在行首");
    let _ = std::fs::remove_dir_all(&dir);
}

// ============================================================ 5. F-15 第二半：缺图占位块一键重选

/// 文档全文。
fn doc_text(h: &H) -> String {
    let d = h.app.doc();
    d.buffer.slice(0..d.buffer.len_bytes()).to_string()
}

/// 无障碍树里所有 Button 角色的节点：(名字, 边界)。
fn button_nodes(upd: &TreeUpdate) -> Vec<(String, Option<egui::accesskit::Rect>)> {
    upd.nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::Button)
        .map(|(_, n)| (n.name().unwrap_or("").to_string(), n.bounds()))
        .collect()
}

#[test]
fn reselect_rewrites_the_line_to_a_real_image() {
    let dir = f15_dir("reselect-ok");
    let picked_dir = dir.join("picked");
    std::fs::create_dir_all(&picked_dir).unwrap();
    // 自然尺寸 80x48（>= IMG_MIN_W 48，按自然宽度显示）
    let picked = f15_png(&picked_dir, "new-cover.png", 80, 48);
    let picked_bytes = std::fs::read(&picked).unwrap();
    let mut h = H::new(1107.0, "![封面图](nope.png)\n", &dir);
    assert_eq!(h.app.image_cache.loads, 0, "缺图不该去解码");
    let out = h.frame(Vec::new());
    let txt = painted_text(&out);
    assert!(txt.contains("图片无法显示：nope.png"), "起始应是缺图占位：{txt}");
    assert!(txt.contains("点击重新选择图片…"), "占位块应提示可以点击重选：{txt}");
    let upd = out.platform_output.accesskit_update.clone().expect("TreeUpdate");
    let imgs = image_nodes(&upd);
    assert_eq!(imgs.len(), 1, "缺图占位仍是 Image 节点：{imgs:?}");
    assert_eq!(imgs[0].0, "封面图（图片缺失：nope.png）");
    assert_eq!(h.app.image_reselect_request, None, "没点不该有重选请求");

    // 相当于对话框替用户选中了一张真 PNG
    let before_epoch = h.app.image_epoch;
    assert!(h.app.reselect_image_at(0, "nope.png", &picked), "重选应成功：{:?}", h.app.last_error);

    // 1) 文档：只改那一行，alt 沿用，新引用是文档旁 images/<16 位哈希>.png
    let text = doc_text(&h);
    let stored: Vec<std::path::PathBuf> = std::fs::read_dir(dir.join("images"))
        .expect("应在文档旁建 images/")
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(stored.len(), 1, "应只复制一张图：{stored:?}");
    let name = stored[0].file_name().unwrap().to_string_lossy().to_string();
    let stem = name.strip_suffix(".png").expect("扩展名沿用 png");
    assert_eq!(stem.len(), 16, "文件名应是 16 位十六进制哈希：{name}");
    assert!(stem.chars().all(|c| c.is_ascii_hexdigit()), "哈希应是十六进制：{name}");
    let rel = format!("images/{name}");
    assert_eq!(text, format!("![封面图]({rel})\n"), "只替换这一行的引用，alt 与换行保持");
    let stored_bytes = std::fs::read(&stored[0]).unwrap();
    assert_eq!(stored_bytes, picked_bytes, "复制过去的字节应与源文件一致");
    assert!(picked.exists(), "源文件不该被移走");
    let expected_msg = format!("已重新选择图片：{rel}");
    assert_eq!(h.app.last_error.as_deref(), Some(expected_msg.as_str()), "成功后应给出提示文案");
    assert!(h.app.doc().dirty, "替换后应标记为未保存");
    assert!(h.app.image_epoch > before_epoch, "版本应 +1 让行表/纹理重算");
    assert!(h.app.doc().undo.can_undo(), "应记入撤销栈");
    assert!(h.app.pending_dialog.is_none() && h.app.image_reselect_request.is_none(), "直接调用不该产生对话框");

    // 2) 两帧后：纹理被解码上传，占位消失，Image 节点名字恢复成 alt，重选按钮不再出现
    h.idle();
    h.idle();
    assert!(h.app.image_cache.loads >= 1, "重选后图片块应被解码上传");
    let out = h.frame(Vec::new());
    let txt = painted_text(&out);
    assert!(!txt.contains("图片无法显示"), "图已就位，不该再画占位：{txt}");
    assert!(!txt.contains("点击重新选择图片"), "图已就位，不该再有重选提示：{txt}");
    let upd = out.platform_output.accesskit_update.clone().expect("TreeUpdate");
    let imgs = image_nodes(&upd);
    assert_eq!(imgs.len(), 1, "应恢复成正常的 Image 节点：{imgs:?}");
    assert_eq!(imgs[0].0, "封面图", "读屏名字应恢复成 alt");
    let b = imgs[0].1.expect("Image 节点应带边界");
    assert!(
        (b.x1 - b.x0 - 80.0).abs() < 0.01 && (b.y1 - b.y0 - 48.0).abs() < 0.01,
        "应按新图 80x48 的自然尺寸显示：{b:?}"
    );
    let buttons = button_nodes(&upd);
    assert!(
        buttons.iter().all(|(n, _)| !n.contains("重新选择图片")),
        "正常图片不该再挂重选按钮：{buttons:?}"
    );

    // 3) 撤销：回到旧引用；光标挪开后占位块回来
    h.app.doc_mut().undo();
    assert_eq!(doc_text(&h), "![封面图](nope.png)\n", "一次撤销应回到旧的引用");
    h.app.doc_mut().cursor = h.app.doc().buffer.len_bytes();
    h.idle();
    let out = h.frame(Vec::new());
    let txt = painted_text(&out);
    assert!(txt.contains("图片无法显示：nope.png"), "撤销后应重新变成缺图占位：{txt}");
    assert!(txt.contains("点击重新选择图片…"), "占位块应重新带重选提示：{txt}");
    let upd = out.platform_output.accesskit_update.clone().expect("TreeUpdate");
    let imgs = image_nodes(&upd);
    assert_eq!(imgs.len(), 1, "撤销后应回到缺图的 Image 节点：{imgs:?}");
    assert_eq!(imgs[0].0, "封面图（图片缺失：nope.png）");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reselect_rejects_stale_line_and_non_image() {
    let dir = f15_dir("reselect-reject");
    let picked_dir = dir.join("picked");
    std::fs::create_dir_all(&picked_dir).unwrap();
    let real_png = f15_png(&picked_dir, "real.png", 64, 48);
    let fake_png = picked_dir.join("fake.png");
    std::fs::write(&fake_png, b"still not a png").unwrap();
    let png_named_txt = picked_dir.join("really-png.txt");
    std::fs::copy(&real_png, &png_named_txt).unwrap();
    let missing_png = picked_dir.join("gone.png");

    // 文档里的引用已经不是点击时的那张图 → 找不到就拒绝：不动文本、不复制文件
    let mut h = H::new(1108.0, "![封面图](changed.png)\n第二行\n", &dir);
    let before = doc_text(&h);
    assert!(!h.app.reselect_image_at(0, "nope.png", &real_png), "旧引用不存在应拒绝");
    let err = h.app.last_error.clone().unwrap_or_default();
    assert!(err.contains("图片引用已经变了"), "应说明引用已变：{err}");
    assert_eq!(doc_text(&h), before, "失败不该改文档");
    assert!(!dir.join("images").exists(), "失败不该复制图片或建目录");
    assert!(!h.app.doc().dirty, "失败不该把文档标脏");
    assert_eq!(h.app.image_reselect_request, None);

    // .txt：哪怕内容其实是 PNG 的字节，也只收 png/jpg（和插入一致）
    h.app.last_error = None;
    assert!(!h.app.reselect_image_at(0, "changed.png", &png_named_txt), ".txt 应被拒");
    let err = h.app.last_error.clone().unwrap_or_default();
    assert!(err.contains("不支持的图片格式"), "应说明格式不收：{err}");
    assert_eq!(doc_text(&h), before);

    // 坏字节的 .png：解不开 → 拒绝
    h.app.last_error = None;
    assert!(!h.app.reselect_image_at(0, "changed.png", &fake_png), "解不开的图应被拒");
    let err = h.app.last_error.clone().unwrap_or_default();
    assert!(err.contains("解不开"), "应说明图片解不开：{err}");
    assert_eq!(doc_text(&h), before);

    // 文件不在了：读不了 → 拒绝
    h.app.last_error = None;
    assert!(!h.app.reselect_image_at(0, "changed.png", &missing_png), "读不到的文件应被拒");
    let err = h.app.last_error.clone().unwrap_or_default();
    assert!(err.contains("图片读不了"), "应说明读不了：{err}");
    assert_eq!(doc_text(&h), before);

    assert!(!dir.join("images").exists(), "全部失败路径都不该留下 images/ 或文件");
    assert!(!h.app.doc().dirty, "失败不该把文档标脏");
    assert!(h.app.pending_dialog.is_none() && h.app.image_reselect_request.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn clicking_missing_placeholder_requests_reselect_without_opening_a_dialog() {
    use orditex_gui::ui::editor::image_reselect_a11y_name as rname;
    assert_eq!(rname("封面图", "nope.png", true), "重新选择图片：封面图");
    assert_eq!(rname("  封面图  ", "nope.png", true), "重新选择图片：封面图");
    assert_eq!(rname("", "nope.png", true), "重新选择图片：nope.png");
    assert_eq!(rname("   ", "images/a.png", true), "重新选择图片：images/a.png");
    assert_eq!(rname("cover", "nope.png", false), "Choose a replacement image: cover");
    assert_eq!(rname("", "nope.png", false), "Choose a replacement image: nope.png");

    let dir = f15_dir("reselect-click");
    let mut h = H::new(1109.0, "![封面图](nope.png)\n", &dir);
    let out = h.frame(Vec::new());
    assert!(!orditex_gui::dialog::busy(), "一开始不该有对话框在弹");
    let upd = out.platform_output.accesskit_update.clone().expect("TreeUpdate");
    let imgs = image_nodes(&upd);
    assert_eq!(imgs.len(), 1, "缺图占位仍有 Image 节点：{imgs:?}");
    let b = imgs[0].1.expect("占位应带边界");
    // 缺图占位同时是一个可点的 Button：名字说清动作与对象，边界就是占位矩形
    let buttons = button_nodes(&upd);
    let btn = buttons
        .iter()
        .find(|(n, _)| n == "重新选择图片：封面图")
        .unwrap_or_else(|| panic!("缺图占位应有重选按钮：{buttons:?}"));
    assert_eq!(btn.1, Some(b), "按钮边界应与占位矩形一致");
    let txt = painted_text(&out);
    assert!(
        txt.contains("图片无法显示：nope.png") && txt.contains("点击重新选择图片…"),
        "占位应有两行文案：{txt}"
    );

    let center = Pos2::new(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32);
    let text_before = doc_text(&h);
    // 悬停 → 按下：只是按下，还不该有请求
    h.frame(vec![Event::PointerMoved(center)]);
    let _ = h.frame(vec![h.button(center, true)]);
    assert_eq!(h.app.image_reselect_request, None, "只有按下还不算点了重选");
    assert!(h.app.pending_dialog.is_none(), "按下不该产生待弹对话框");
    assert!(!orditex_gui::dialog::busy(), "按下不该 spawn 任何对话框");
    // 抬起：Button 的 clicked() 成立 → 只记下 (行号, 旧 src) 的请求
    let out = h.frame(vec![h.button(center, false)]);
    assert_eq!(
        h.app.image_reselect_request,
        Some((0usize, "nope.png".to_string())),
        "单击缺图占位应记下重选请求"
    );
    assert!(
        h.app.pending_dialog.is_none(),
        "请求要到下一帧开头才转成待弹对话框；本帧不该已经 pending"
    );
    assert!(
        !orditex_gui::dialog::busy(),
        "点击占位只记请求，不该已经 spawn 出 rfd 对话框"
    );
    assert!(out.platform_output.accesskit_update.is_some(), "这一帧仍应有无障碍树更新");
    assert_eq!(doc_text(&h), text_before, "点占位不该改文档");
    assert!(h.app.last_error.is_none(), "只是请求，不该有错误/提示：{:?}", h.app.last_error);
    let resp = h
        .ctx
        .read_response(egui::Id::new(("image-reselect", 0usize)))
        .expect("重选按钮应已注册");
    assert!(resp.clicked(), "重选按钮这一帧应收到单击");

    // 关键：清掉请求，并且之后不再跑帧——否则下一帧会把它转成 pending 并真的 spawn rfd。
    h.app.image_reselect_request = None;
    assert!(h.app.pending_dialog.is_none());
    assert!(!orditex_gui::dialog::busy(), "测试结束时不该有对话框线程在跑");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reselect_falls_back_to_old_src_keeps_crlf_and_handles_empty_alt() {
    let dir = f15_dir("reselect-fallback");
    let picked_dir = dir.join("picked");
    std::fs::create_dir_all(&picked_dir).unwrap();
    let a = f15_png(&picked_dir, "a.png", 64, 48);
    let b = f15_png(&picked_dir, "b.png", 72, 40);
    let mut h = H::new(1110.0, "前言\r\n![甲](old-a.png)\r\n![乙](old-b.png)\r\n结尾\r\n", &dir);
    // 行号对不上（文档在对话框开着时被改过）：按 old_src 找第一处同引用的行
    assert!(h.app.reselect_image_at(1, "old-a.png", &a), "应按 old_src 找回第一行：{:?}", h.app.last_error);
    let text = doc_text(&h);
    assert!(text.starts_with("前言\r\n![甲](images/"), "应替换第一处同引用的行并沿用 alt：{text:?}");
    assert!(text.ends_with(")\r\n![乙](old-b.png)\r\n结尾\r\n"), "别的行与 CRLF 原样保留：{text:?}");
    // 行号指向了另一张图：仍按 old_src 找到第二行
    assert!(h.app.reselect_image_at(0, "old-b.png", &b), "应按 old_src 找回第二行：{:?}", h.app.last_error);
    let text2 = doc_text(&h);
    assert!(text2.contains("![乙](images/") && text2.contains(".png)\r\n结尾\r\n"), "第二行应换成新图：{text2:?}");
    assert!(!text2.contains("old-a.png") && !text2.contains("old-b.png"), "两处旧引用都应已换掉：{text2:?}");
    assert_eq!(text2.matches("\r\n").count(), 4, "换行符一个不多一个不少：{text2:?}");
    // 撤销两次回到原文
    h.app.doc_mut().undo();
    h.app.doc_mut().undo();
    assert_eq!(doc_text(&h), "前言\r\n![甲](old-a.png)\r\n![乙](old-b.png)\r\n结尾\r\n", "两次撤销应逐步回到原文");

    // alt 为空：重选后仍是空 alt 的 ![](rel)
    let mut h2 = H::new(1111.0, "![](old-empty.png)\n", &dir);
    assert!(h2.app.reselect_image_at(0, "old-empty.png", &b), "空 alt 的重选应成功：{:?}", h2.app.last_error);
    let t = doc_text(&h2);
    assert!(t.starts_with("![](images/") && t.ends_with(".png)\n"), "空 alt 应保留为空：{t:?}");
    h2.app.doc_mut().undo();
    assert_eq!(doc_text(&h2), "![](old-empty.png)\n");
    let _ = std::fs::remove_dir_all(&dir);
}
