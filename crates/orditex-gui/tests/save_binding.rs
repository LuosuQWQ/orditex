//! P0-02 / DETACH-01：另存为换绑与异步保存归属的无头回归。
//! 只用合成稿件和独立临时目录；不启动真实窗口或原生对话框线程。

use std::sync::Mutex;

use egui::{Event, Key, Modifiers, Pos2, PointerButton, RawInput, Rect, Vec2};
use orditex_core::{CommandId, DocBuffer, TextBuffer};
use orditex_gui::app::{Document, InflightSave, OrditexApp, SaveRequestPurpose};
use orditex_gui::dialog::{self, Kind};
static SERIAL: Mutex<()> = Mutex::new(());

fn standalone_base() -> std::path::PathBuf {
    use std::sync::OnceLock;
    static BASE: OnceLock<std::path::PathBuf> = OnceLock::new();
    BASE.get_or_init(|| {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("save-binding-standalone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::create_dir_all(&base);
        unsafe { std::env::set_var("ORDITEX_STANDALONE_ROOT", &base); }
        base
    }).clone()
}

fn tmpdir(tag: &str) -> std::path::PathBuf {
    let _ = standalone_base();
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("save-binding-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn body(d: &Document) -> String {
    d.buffer.slice(0..d.buffer.len_bytes()).to_string()
}

fn ctrl() -> Modifiers {
    Modifiers { ctrl: true, command: true, ..Modifiers::NONE }
}

fn test_ctx() -> egui::Context {
    let ctx = egui::Context::default();
    orditex_gui::fonts::install(&ctx);
    ctx
}
fn frame(ctx: &egui::Context, app: &mut OrditexApp) {
    let raw = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
        time: Some(1.0),
        predicted_dt: 1.0 / 60.0,
        focused: true,
        ..Default::default()
    };
    let _ = ctx.run(raw, |c| app.ui(c));
}

fn deliver_save_as(ctx: &egui::Context, app: &mut OrditexApp, picked: Option<std::path::PathBuf>) {
    app.pending_dialog = None;
    app.native_dialog_test = Some((Kind::SaveAs, picked.clone()));
    dialog::inject_result(Kind::SaveAs, picked, ctx);
    for _ in 0..4 { frame(ctx, app); }
}

fn app_with_main(doc: Document) -> OrditexApp {
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.docs.clear();
    app.docs.push(doc);
    app.active = 0;
    app
}

fn untitled(title: &str, text: &str) -> Document {
    let mut d = Document::untitled(orditex_gui::i18n::Lang::Zh);
    d.show_welcome = false;
    d.title = title.into();
    d.buffer = DocBuffer::from_text(text.to_string());
    d.dirty = true;
    d
}
#[test]
fn p002_word_save_as_markdown_then_ctrl_s_keeps_new_sentence_in_b() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tmpdir("word");
    let a = dir.join("a.docx");
    let b = dir.join("b.md");
    let md = "# Word\n\n原始正文\n";
    let exported = orditex_convert::export(md, orditex_convert::Target::Docx, &Default::default()).unwrap();
    let orditex_convert::Exported::Docx(docx) = exported else { panic!("应生成 docx") };
    std::fs::write(&a, &docx.bytes).unwrap();
    let a_before = std::fs::read(&a).unwrap();

    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.docs.clear();
    app.import_docx_at(&a);
    assert_eq!(app.doc().path.as_deref(), Some(a.as_path()));
    assert_eq!(app.doc().docx_source.as_deref(), Some(a.as_path()));

    let ctx = test_ctx();
    app.run_command(CommandId::DocSaveAs);
    deliver_save_as(&ctx, &mut app, Some(b.clone()));
    assert_eq!(app.doc().path.as_deref(), Some(b.as_path()), "首次另存后应绑定 B：{:?}", app.last_error);
    assert_eq!(app.doc().docx_source, None, "另存为 Markdown 后不能保留旧 Word 来源");

    let end = app.doc().buffer.len_bytes();
    app.doc_mut().cursor = end;
    app.doc_mut().insert_text("新增一句");
    app.run_command(CommandId::DocSave);

    let b_text = String::from_utf8(std::fs::read(&b).unwrap()).unwrap();
    assert!(b_text.contains("新增一句"), "Ctrl+S 后 B 必须包含新句；实际 B={b_text:?}");
    assert_eq!(std::fs::read(&a).unwrap(), a_before, "旧 Word A 的字节不能被 Ctrl+S 重写");
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn p002_ordinary_gbk_crlf_save_as_rebinds_encoding_lock_baseline_and_wal() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tmpdir("gbk");
    let a = dir.join("a.md");
    let b = dir.join("b.md");
    let original = "甲\r\n乙\r\n";
    let gbk = orditex_store::encoding::encode(original, orditex_store::TextEncoding::Gbk, false).unwrap();
    std::fs::write(&a, &gbk).unwrap();
    let a_before = std::fs::read(&a).unwrap();

    let doc = Document::from_path(a.clone()).unwrap();
    let old_lock = doc.io.lock_path();
    let mut app = app_with_main(doc);
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    app.doc_mut().insert_text("新增");
    assert!(app.doc().dirty);

    let ctx = test_ctx();
    app.run_command(CommandId::DocSaveAs);
    deliver_save_as(&ctx, &mut app, Some(b.clone()));

    let d = app.doc();
    assert_eq!(d.path.as_deref(), Some(b.as_path()), "另存应绑定 B：{:?}", app.last_error);
    assert!(!d.dirty);
    assert_eq!(d.docx_source, None);
    assert_eq!(d.io.encoding, orditex_store::TextEncoding::Gbk, "首次另存必须沿用源 GBK 策略");
    assert_eq!(d.io.newline, orditex_store::NewlineStyle::Crlf, "首次另存必须沿用源 CRLF 策略");
    assert_eq!(d.io.had_bom, false);
    let got = std::fs::read(&b).unwrap();
    let decoded = orditex_store::encoding::decode(&got);
    assert_eq!(decoded.encoding, orditex_store::TextEncoding::Gbk, "B 的首次落盘就是 GBK");
    assert_eq!(decoded.text, "甲\r\n乙\r\n新增");
    assert_eq!(std::fs::read(&a).unwrap(), a_before, "旧 A 字节不变");
    let new_lock = d.io.lock_path().expect("新目标应持锁");
    assert_ne!(Some(new_lock), old_lock, "锁必须从旧 A 换到新 B");
    let want_hash = orditex_store::fnv1a64(body(d).as_bytes());
    assert_eq!(d.disk_hash, want_hash, "保存基线应属于新 B");
    assert_eq!(d.disk_text_hash, Some(want_hash), "会话文本基线应属于新 B");
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    app.doc_mut().insert_text("二");
    app.doc_mut().dirty = true;
    assert!(app.doc_mut().save(), "第二次保存应成功：{:?}", app.doc().save_error);
    let again = std::fs::read(&b).unwrap();
    let decoded2 = orditex_store::encoding::decode(&again);
    assert_eq!(decoded2.encoding, orditex_store::TextEncoding::Gbk, "第二次保存不能变成 UTF-8");
    assert_eq!(decoded2.text, "甲\r\n乙\r\n新增二");
    assert_eq!(app.doc().disk_text_hash, Some(orditex_store::fnv1a64(body(app.doc()).as_bytes())), "第二次保存后文本基线继续属于 B");
    assert_eq!(std::fs::read(&a).unwrap(), a_before, "第二次保存也不能改旧 A");    drop(app);
    let (replayed, _io) = orditex_gui::io::DocIo::load_text(&a);
    assert_eq!(replayed, original, "旧 A 的 WAL 不应把已另存的编辑重放进 A");
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn detach01_untitled_detached_ctrl_s_routes_to_originating_document() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tmpdir("detach");
    let a_path = dir.join("a.md");
    let c_path = dir.join("c.md");
    std::fs::write(&a_path, "AAAA").unwrap();
    let a_doc = Document::from_path(a_path.clone()).unwrap();
    let mut app = app_with_main(a_doc);
    let a_serial = app.doc().serial;
    let a_lock = app.doc().io.lock_path();
    let a_dirty = app.doc().dirty;
    let b = untitled("b.md", "BBBB");
    app.docs.push(b);
    let b_serial = app.docs[1].serial;
    let vid = app.detach_tab_ex(1).expect("B 应拆出");
    assert_eq!(app.active, 0);
    assert_eq!(app.doc().serial, a_serial);
    assert_eq!(app.detached.len(), 1);
    assert_eq!(app.detached[0].doc.serial, b_serial);

    let ctx = test_ctx();
    let raw = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
        time: Some(1.0),
        predicted_dt: 1.0 / 60.0,
        focused: true,
        modifiers: ctrl(),
        events: vec![
            Event::Key { key: Key::S, physical_key: None, pressed: true, repeat: false, modifiers: ctrl() },
            Event::Key { key: Key::S, physical_key: None, pressed: false, repeat: false, modifiers: ctrl() },
        ],
        ..Default::default()
    };
    let _ = ctx.run(raw, |c| app.draw_detached_doc(c, 0));    assert_eq!(app.active, 0, "拆窗帧后主窗活动文档恢复 A");
    assert_eq!(app.doc().serial, a_serial);
    assert_eq!(app.detached[0].doc.serial, b_serial);
    assert_eq!(body(&app.detached[0].doc), "BBBB");
    assert_eq!(app.detached[0].doc.path, None, "对话框返回前不能预先绑定");

    deliver_save_as(&ctx, &mut app, Some(c_path.clone()));

    let c_text = std::fs::read_to_string(&c_path).unwrap_or_else(|e| panic!("C 应落盘：{e}; last_error={:?}", app.last_error));
    assert_eq!(c_text, "BBBB", "C 必须来自发起保存的拆窗 B，而不是主窗 A");
    assert_eq!(app.detached.len(), 1, "普通保存成功后拆窗 B 必须保持打开（vid={vid:?}）");
    let bd = &app.detached[0].doc;
    assert_eq!(bd.serial, b_serial);
    assert_eq!(bd.path.as_deref(), Some(c_path.as_path()), "B 应绑定 C：{:?}", app.last_error);
    assert_eq!(bd.title, "c.md");
    assert!(!bd.dirty && !bd.conflict);
    assert_eq!(body(bd), "BBBB");    let ad = app.doc();
    assert_eq!(ad.serial, a_serial);
    assert_eq!(body(ad), "AAAA", "A 正文不变");
    assert_eq!(ad.path.as_deref(), Some(a_path.as_path()), "A 路径不变");
    assert_eq!(ad.title, "a.md", "A 标题不变");
    assert_eq!(ad.dirty, a_dirty, "A 未保存标记不变");
    assert_eq!(ad.io.lock_path(), a_lock, "A 仍持有自己的锁");
    assert_eq!(std::fs::read_to_string(&a_path).unwrap(), "AAAA");
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
/// 在真实拆窗绘制帧里点 File → label，走 titlebar 的实际命令入口。
fn click_detached_menu(ctx: &egui::Context, app: &mut OrditexApp, label: &str) {
    let t = 0.5;
    app.menu_open = Some(1);
    app.menu_opened_at = t - 1.0;
    let raw = |time: f64, events: Vec<Event>| RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
        time: Some(time), predicted_dt: 1.0 / 60.0, focused: true, events, ..Default::default()
    };
    let _ = ctx.run(raw(t, vec![]), |c| app.draw_detached_doc(c, 0));
    let rect = ctx.memory(|m| m.area_rect(egui::Id::new(("menu_area", 1))))
        .expect("拆窗里应画出 File 菜单");
    let items = orditex_gui::ui::titlebar::menu_items(app, 1);
    let idx = items.iter().position(|(l, _, _, _)| *l == label)
        .unwrap_or_else(|| panic!("菜单里没有 {label}"));
    let pitch = ((rect.height() - 8.0) / items.len() as f32).max(26.0);
    let p = Pos2::new(rect.left() + 30.0, rect.top() + 4.0 + idx as f32 * pitch + pitch * 0.5);
    let _ = ctx.run(raw(t + 0.02, vec![Event::PointerMoved(p)]), |c| app.draw_detached_doc(c, 0));
    let press = Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
    let release = Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    let _ = ctx.run(raw(t + 0.04, vec![press]), |c| app.draw_detached_doc(c, 0));
    let _ = ctx.run(raw(t + 0.06, vec![release]), |c| app.draw_detached_doc(c, 0));
}
#[test]
fn detach01_real_menu_save_as_from_detached_routes_to_its_serial() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tmpdir("detach-menu");
    let a_path = dir.join("a.md");
    let c_path = dir.join("c.md");
    std::fs::write(&a_path, "AAAA").unwrap();
    let mut app = app_with_main(Document::from_path(a_path.clone()).unwrap());
    let a_serial = app.doc().serial;
    app.docs.push(untitled("b.md", "BBBB"));
    let b_serial = app.docs[1].serial;
    app.detach_tab_ex(1).expect("B 应拆出");
    let ctx = test_ctx();
    click_detached_menu(&ctx, &mut app, "另存为…");
    assert_eq!(app.active, 0);
    let req = app.pending_save.as_ref().expect("拆窗菜单另存为应捕获请求");
    assert_eq!(req.serial, b_serial);
    assert_eq!(req.purpose, SaveRequestPurpose::Ordinary);
    assert_eq!(app.detached[0].doc.path, None, "对话框未返回前不绑定");
    deliver_save_as(&ctx, &mut app, Some(c_path.clone()));
    assert_eq!(std::fs::read_to_string(&c_path).unwrap(), "BBBB");
    assert_eq!(app.detached.len(), 1, "普通另存为后 B 仍拆窗打开");
    assert_eq!(app.detached[0].doc.serial, b_serial);
    assert_eq!(app.detached[0].doc.path.as_deref(), Some(c_path.as_path()), "{:?}", app.last_error);
    assert_eq!(app.doc().serial, a_serial);
    assert_eq!(body(app.doc()), "AAAA");
    assert_eq!(app.doc().path.as_deref(), Some(a_path.as_path()));
    assert_eq!(std::fs::read_to_string(&a_path).unwrap(), "AAAA");
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn p002_existing_target_overwrites_with_source_policy_then_external_change_conflicts() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tmpdir("existing");
    let a = dir.join("a.md");
    let b = dir.join("b.md");
    let a_bytes = orditex_store::encoding::encode("甲\r\n", orditex_store::TextEncoding::Gbk, false).unwrap();
    std::fs::write(&a, &a_bytes).unwrap();
    std::fs::write(&b, "外部旧目标\n").unwrap();
    let mut app = app_with_main(Document::from_path(a.clone()).unwrap());
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    app.doc_mut().insert_text("新增");
    let ctx = test_ctx();
    app.run_command(CommandId::DocSaveAs);
    deliver_save_as(&ctx, &mut app, Some(b.clone()));
    let got = orditex_store::encoding::decode(&std::fs::read(&b).unwrap());
    assert_eq!(got.encoding, orditex_store::TextEncoding::Gbk);
    assert_eq!(got.text, "甲\r\n新增");
    assert_eq!(std::fs::read(&a).unwrap(), a_bytes);
    assert_eq!(app.doc().path.as_deref(), Some(b.as_path()));
    assert!(!app.doc().dirty);

    std::thread::sleep(std::time::Duration::from_millis(30));
    let external = b"EXTERNAL-VERSION".to_vec();
    std::fs::write(&b, &external).unwrap();
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    app.doc_mut().insert_text("二");
    app.run_command(CommandId::DocSave);
    assert!(app.doc().conflict, "B 被外部改动后普通保存应进入冲突");
    assert!(app.doc().dirty, "冲突时仍必须保持未保存标记");
    assert_eq!(std::fs::read(&b).unwrap(), external, "未明确覆盖前外部版本不变");
    assert_eq!(std::fs::read(&a).unwrap(), a_bytes);
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn p002_cancel_save_as_keeps_binding_body_and_absence_of_target() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tmpdir("cancel");
    let a = dir.join("a.md");
    let b = dir.join("b.md");
    std::fs::write(&a, "AAAA").unwrap();
    let bytes = std::fs::read(&a).unwrap();
    let mut app = app_with_main(Document::from_path(a.clone()).unwrap());
    let serial = app.doc().serial;
    let lock = app.doc().io.lock_path();
    app.doc_mut().cursor = 4;
    app.doc_mut().insert_text("+");
    let ctx = test_ctx();
    app.run_command(CommandId::DocSaveAs);
    deliver_save_as(&ctx, &mut app, None);
    assert_eq!(app.doc().serial, serial);
    assert_eq!(app.doc().path.as_deref(), Some(a.as_path()));
    assert_eq!(app.doc().title, "a.md");
    assert_eq!(body(app.doc()), "AAAA+");
    assert!(app.doc().dirty);
    assert_eq!(app.doc().io.lock_path(), lock);
    assert!(!b.exists());
    assert_eq!(std::fs::read(&a).unwrap(), bytes);
    assert!(app.pending_save.is_none() && app.inflight_save.is_none());
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn p002_write_failure_keeps_existing_target_bytes_old_binding_and_dirty() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tmpdir("fail-main");
    let a = dir.join("a.md");
    let b = dir.join("b.md");
    std::fs::write(&a, "OLD-A").unwrap();
    std::fs::write(&b, "KEEP-B").unwrap();
    let mut perms = std::fs::metadata(&b).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&b, perms.clone()).unwrap();
    let a_before = std::fs::read(&a).unwrap();
    let b_before = std::fs::read(&b).unwrap();
    let mut app = app_with_main(Document::from_path(a.clone()).unwrap());
    let serial = app.doc().serial;
    let lock = app.doc().io.lock_path();
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    app.doc_mut().insert_text("+脏");
    let ctx = test_ctx();
    app.run_command(CommandId::DocSaveAs);
    deliver_save_as(&ctx, &mut app, Some(b.clone()));
    assert_eq!(app.doc().serial, serial);
    assert_eq!(app.doc().path.as_deref(), Some(a.as_path()), "失败不能改旧绑定");
    assert_eq!(app.doc().title, "a.md");
    assert_eq!(body(app.doc()), "OLD-A+脏");
    assert!(app.doc().dirty, "失败后必须仍然脏");
    assert_eq!(app.doc().io.lock_path(), lock, "失败仍持有旧 A 锁");
    assert_eq!(std::fs::read(&b).unwrap(), b_before, "已有 B 字节完整");
    assert_eq!(std::fs::read(&a).unwrap(), a_before, "旧 A 字节不变");
    assert!(app.pending_save.is_none() && app.inflight_save.is_none());
    let mut perms = std::fs::metadata(&b).unwrap().permissions();
    perms.set_readonly(false);
    std::fs::set_permissions(&b, perms).unwrap();
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn p002_word_source_external_update_is_rejected_without_silent_overwrite() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tmpdir("word-ext");
    let a = dir.join("a.docx");
    let exported = orditex_convert::export("# Word\n\n原始正文\n", orditex_convert::Target::Docx, &Default::default()).unwrap();
    let orditex_convert::Exported::Docx(docx) = exported else { panic!("应生成 docx") };
    std::fs::write(&a, &docx.bytes).unwrap();
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.docs.clear();
    app.import_docx_at(&a);
    let mut external = docx.bytes.clone();
    external.extend_from_slice(b"EXTERNAL-WORD-CHANGE");
    std::thread::sleep(std::time::Duration::from_millis(30));
    std::fs::write(&a, &external).unwrap();
    app.doc_mut().cursor = app.doc().buffer.len_bytes();
    app.doc_mut().insert_text("本地新句");
    app.run_command(CommandId::DocSave);
    assert!(!app.doc().conflict, "Word 走错误拒绝路径，不能带入会按纯文本 force_save 的冲突条");
    assert!(app.doc().dirty, "冲突后本地修改仍保留");
    assert_eq!(std::fs::read(&a).unwrap(), external, "未明确覆盖前外部 Word 版本保持不变");
    let err = app.last_error.clone().or_else(|| app.doc().save_error.clone()).unwrap_or_default();
    assert!(err.contains("外部修改"), "应说明外部修改原因：{err}");
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn p002_detached_helper_rebinds_target_and_failure_keeps_old_target_and_binding() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tmpdir("detach-helper");
    let a_path = dir.join("a.md");
    std::fs::write(&a_path, "AAAA").unwrap();
    let mut app = app_with_main(Document::from_path(a_path.clone()).unwrap());
    app.docs.push(untitled("b.md", "BBBB"));
    let vid = app.detach_tab_ex(1).expect("B 应拆出");
    let c_path = dir.join("c.md");
    assert!(app.save_detached_to(vid, c_path.clone()), "{:?}", app.last_error);
    let bd = &app.detached[0].doc;
    assert_eq!(std::fs::read_to_string(&c_path).unwrap(), "BBBB");
    assert_eq!(bd.path.as_deref(), Some(c_path.as_path()));
    assert_eq!(bd.title, "c.md");
    assert_eq!(bd.docx_source, None);
    assert!(!bd.dirty && !bd.conflict);
    let h = orditex_store::fnv1a64(b"BBBB");
    assert_eq!(bd.disk_hash, h);
    assert_eq!(bd.disk_text_hash, Some(h));
    let c_lock = bd.io.lock_path().expect("B 应取得 C 的锁");
    assert!(c_lock.exists());
    assert_eq!(body(app.doc()), "AAAA");

    app.detached[0].doc.cursor = 4;
    app.detached[0].doc.insert_text("+");
    let d = dir.join("d.md");
    std::fs::write(&d, "KEEP-D").unwrap();
    let mut perms = std::fs::metadata(&d).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&d, perms.clone()).unwrap();
    assert!(!app.save_detached_to(vid, d.clone()), "只读目标应写入失败");
    assert_eq!(std::fs::read_to_string(&d).unwrap(), "KEEP-D");
    assert_eq!(std::fs::read_to_string(&c_path).unwrap(), "BBBB");
    let bd = &app.detached[0].doc;
    assert_eq!(bd.path.as_deref(), Some(c_path.as_path()), "失败不能改绑 D");
    assert_eq!(bd.title, "c.md");
    assert_eq!(body(bd), "BBBB+");
    assert!(bd.dirty, "失败后仍脏");
    assert_eq!(bd.io.lock_path(), Some(c_lock), "失败仍持原 C 锁");
    let mut perms = std::fs::metadata(&d).unwrap().permissions();
    perms.set_readonly(false);
    std::fs::set_permissions(&d, perms).unwrap();
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn detach01_close_save_success_closes_original_window_and_cancel_keeps_it() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tmpdir("detach-close");
    let a_path = dir.join("a.md");
    let c_path = dir.join("c.md");
    std::fs::write(&a_path, "AAAA").unwrap();
    let mut app = app_with_main(Document::from_path(a_path.clone()).unwrap());
    let a_serial = app.doc().serial;
    app.docs.push(untitled("b.md", "BBBB"));
    let b_serial = app.docs[1].serial;
    let vid = app.detach_tab_ex(1).unwrap();
    let ctx = test_ctx();
    app.save_then_close_detached(&ctx, vid);
    assert_eq!(app.pending_save.as_ref().map(|r| r.serial), Some(b_serial));
    assert!(matches!(app.pending_save.as_ref().map(|r| r.purpose), Some(SaveRequestPurpose::CloseDetached(v)) if v == vid));
    deliver_save_as(&ctx, &mut app, Some(c_path.clone()));
    assert_eq!(std::fs::read_to_string(&c_path).unwrap(), "BBBB");
    assert!(app.detached.is_empty(), "关闭后保存成功应关闭原视口");
    assert_eq!(app.doc().serial, a_serial);
    assert_eq!(app.doc().path.as_deref(), Some(a_path.as_path()));
    assert_eq!(body(app.doc()), "AAAA");
    assert!(app.pending_save.is_none() && app.inflight_save.is_none());
    drop(app);

    // 取消：窗口留着、仍脏、仍未绑定；A 不受影响。
    let c2 = dir.join("c2.md");
    let mut app = app_with_main(Document::from_path(a_path.clone()).unwrap());
    app.docs.push(untitled("b2.md", "BBBB2"));
    let vid = app.detach_tab_ex(1).unwrap();
    let ctx = test_ctx();
    app.save_then_close_detached(&ctx, vid);
    deliver_save_as(&ctx, &mut app, None);
    assert_eq!(app.detached.len(), 1);
    assert_eq!(app.detached[0].id, vid);
    assert_eq!(body(&app.detached[0].doc), "BBBB2");
    assert_eq!(app.detached[0].doc.path, None);
    assert!(app.detached[0].doc.dirty);
    assert!(!c2.exists());
    assert!(app.pending_save.is_none() && app.inflight_save.is_none());
    assert_eq!(body(app.doc()), "AAAA");
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn detach01_closed_or_dragged_target_discards_late_result_without_writing_c() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tmpdir("detach-invalid");
    let a_path = dir.join("a.md");
    let c_path = dir.join("c.md");
    let c2_path = dir.join("c2.md");
    std::fs::write(&a_path, "AAAA").unwrap();
    let mut app = app_with_main(Document::from_path(a_path.clone()).unwrap());
    app.docs.push(untitled("b.md", "BBBB"));
    let vid = app.detach_tab_ex(1).unwrap();
    let ctx = test_ctx();
    app.save_then_close_detached(&ctx, vid);
    let req = app.pending_save.take().expect("待启动关闭保存");
    let ticket = dialog::inject_save_as_tracked(Some(c_path.clone()), &ctx);
    app.inflight_save = Some(InflightSave { ticket, request: req });
    app.close_detached_windows(&ctx, &[vid]);
    assert!(app.inflight_save.is_none(), "关闭目标只清对应在途请求");
    frame(&ctx, &mut app);
    assert!(!c_path.exists(), "目标已关闭时迟到结果不能写 C");
    assert!(app.detached.is_empty());
    assert_eq!(app.doc().path.as_deref(), Some(a_path.as_path()));
    assert_eq!(body(app.doc()), "AAAA");
    drop(app);

    // 关闭后保存请求尚未启动就被拖回标签：关闭意图失效，迟到结果不得写盘/关标签。
    let mut app = app_with_main(Document::from_path(a_path.clone()).unwrap());
    app.docs.push(untitled("b2.md", "BBBB2"));
    let b2_serial = app.docs[1].serial;
    let vid2 = app.detach_tab_ex(1).unwrap();
    let ctx = test_ctx();
    app.save_then_close_detached(&ctx, vid2);
    assert!(app.pending_save.is_some());
    assert!(app.merge_back_from_drag(&ctx, vid2));
    assert!(app.pending_save.is_none(), "拖回只取消关闭保存请求");
    assert_eq!(app.docs.iter().filter(|d| d.serial == b2_serial).count(), 1);
    deliver_save_as(&ctx, &mut app, Some(c2_path.clone()));
    assert!(!c2_path.exists(), "拖回后迟到结果不能写 C");
    let d = app.docs.iter().find(|d| d.serial == b2_serial).expect("B2 应作为标签保留");
    assert_eq!(body(d), "BBBB2");
    assert_eq!(d.path, None);
    assert!(d.dirty);
    let ad = app.docs.iter().find(|d| d.path.as_deref() == Some(a_path.as_path())).expect("A 仍在标签");
    assert_eq!(body(ad), "AAAA");
    assert_eq!(ad.title, "a.md");
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn detach01_second_request_cannot_overwrite_first_and_reorder_keeps_vid_identity() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tmpdir("detach-two");
    let a_path = dir.join("a.md");
    let c_path = dir.join("c.md");
    std::fs::write(&a_path, "AAAA").unwrap();
    let mut app = app_with_main(Document::from_path(a_path.clone()).unwrap());
    app.docs.push(untitled("b1.md", "B1"));
    app.docs.push(untitled("b2.md", "B2"));
    let b1_serial = app.docs[1].serial;
    let b2_serial = app.docs[2].serial;
    let vid1 = app.detach_tab_ex(1).unwrap();
    let vid2 = app.detach_tab_ex(1).unwrap();
    assert_eq!(app.detached.len(), 2);
    let ctx = test_ctx();
    app.save_then_close_detached(&ctx, vid1);
    assert_eq!(app.pending_save.as_ref().map(|r| r.serial), Some(b1_serial));
    app.save_then_close_detached(&ctx, vid2);
    assert_eq!(app.pending_save.as_ref().map(|r| r.serial), Some(b1_serial), "第二请求不能覆盖第一请求");
    assert!(app.inflight_save.is_none(), "未真正启动对话框不得登记在途");
    let busy = app.last_error.clone().unwrap_or_default();
    assert!(!busy.is_empty(), "忙碌拒绝应走既有错误通道");
    // 拆窗列表换位后仍应按原视口/文档身份命中 B1，而不是按旧下标命中 B2。
    app.detached.swap(0, 1);
    deliver_save_as(&ctx, &mut app, Some(c_path.clone()));
    assert_eq!(std::fs::read_to_string(&c_path).unwrap(), "B1");
    assert_eq!(app.detached.len(), 1, "只应关闭原视口 B1");
    assert_eq!(app.detached[0].doc.serial, b2_serial);
    assert_ne!(app.detached[0].doc.serial, b1_serial);
    assert_eq!(body(&app.detached[0].doc), "B2");
    assert_eq!(app.detached[0].doc.path, None);
    assert!(app.detached[0].doc.dirty);
    assert_eq!(app.doc().path.as_deref(), Some(a_path.as_path()));
    assert_eq!(body(app.doc()), "AAAA");
    assert!(app.pending_save.is_none() && app.inflight_save.is_none());
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
fn send_detached_ctrl_s(ctx: &egui::Context, app: &mut OrditexApp) {
    let raw = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
        time: Some(1.0), predicted_dt: 1.0 / 60.0, focused: true, modifiers: ctrl(),
        events: vec![
            Event::Key { key: Key::S, physical_key: None, pressed: true, repeat: false, modifiers: ctrl() },
            Event::Key { key: Key::S, physical_key: None, pressed: false, repeat: false, modifiers: ctrl() },
        ],
        ..Default::default()
    };
    let _ = ctx.run(raw, |c| app.draw_detached_doc(c, 0));
}

#[test]
fn detach01_existing_path_ctrl_s_and_close_save_stay_synchronous_and_correct() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tmpdir("detach-sync");
    let a_path = dir.join("a.md");
    let b_path = dir.join("b.md");
    std::fs::write(&a_path, "AAAA").unwrap();
    std::fs::write(&b_path, "BBBB").unwrap();
    let mut app = app_with_main(Document::from_path(a_path.clone()).unwrap());
    app.docs.push(Document::from_path(b_path.clone()).unwrap());
    let vid = app.detach_tab_ex(1).unwrap();
    app.detached[0].doc.cursor = 4;
    app.detached[0].doc.insert_text("+");
    let ctx = test_ctx();
    send_detached_ctrl_s(&ctx, &mut app);
    assert_eq!(std::fs::read_to_string(&b_path).unwrap(), "BBBB+");
    assert_eq!(app.detached.len(), 1);
    assert_eq!(app.detached[0].id, vid);
    assert_eq!(app.detached[0].doc.path.as_deref(), Some(b_path.as_path()));
    assert!(!app.detached[0].doc.dirty);
    assert!(app.pending_save.is_none() && app.inflight_save.is_none());
    assert_eq!(std::fs::read_to_string(&a_path).unwrap(), "AAAA");
    drop(app);

    // 关闭保存已有路径：同步写回 B 后关闭原视口，A 不变。
    let mut app = app_with_main(Document::from_path(a_path.clone()).unwrap());
    app.docs.push(Document::from_path(b_path.clone()).unwrap());
    let vid = app.detach_tab_ex(1).unwrap();
    app.detached[0].doc.cursor = 4;
    app.detached[0].doc.insert_text("+");
    let ctx = test_ctx();
    app.save_then_close_detached(&ctx, vid);
    assert!(app.detached.is_empty());
    assert_eq!(std::fs::read_to_string(&b_path).unwrap(), "BBBB++");
    assert_eq!(std::fs::read_to_string(&a_path).unwrap(), "AAAA");
    assert!(app.pending_save.is_none() && app.inflight_save.is_none());
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn detach01_project_untitled_ctrl_s_is_synchronous_and_lands_in_detached_doc() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tmpdir("detach-project");
    let root = dir.join("proj");
    std::fs::create_dir_all(&root).unwrap();
    let _project = orditex_store::Project::create(&root, "p").unwrap();
    let mut app = OrditexApp::new_for_test();
    app.persist_to_disk = false;
    app.project = Some(_project);
    app.docs.clear();
    let mut a = untitled("a.md", "AAAA");
    a.dirty = false;
    app.docs.push(a);
    app.active = 0;
    app.docs.push(untitled("b.md", "BBBB"));
    let b_serial = app.docs[1].serial;
    let vid = app.detach_tab_ex(1).unwrap();
    let ctx = test_ctx();
    send_detached_ctrl_s(&ctx, &mut app);
    let target = root.join("b.md");
    assert_eq!(std::fs::read_to_string(&target).unwrap_or_else(|e| panic!("{e}; last={:?}", app.last_error)), "BBBB");
    assert_eq!(app.detached.len(), 1);
    let bd = &app.detached[0].doc;
    assert_eq!(bd.serial, b_serial);
    assert_eq!(bd.path.as_deref(), Some(target.as_path()));
    assert!(!bd.dirty);
    assert!(bd.docx_source.is_none());
    assert!(app.pending_save.is_none() && app.inflight_save.is_none(), "工程未命名同步保存不登记对话框");
    assert_eq!(body(app.doc()), "AAAA");
    assert_eq!(app.doc().path, None);
    assert_eq!(app.detached[0].id, vid);
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
