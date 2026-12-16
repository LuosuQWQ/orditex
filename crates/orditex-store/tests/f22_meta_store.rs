//! F-22 存储层验收：文档元数据（synopsis / status / label / keywords）。
//!
//! 真写 `.orditex/project.json` 再真读回来：默认值、序列化、旧 manifest 兼容、
//! set_meta → save → reopen 保留、清空、非文档拒绝、回收站 / 归档还原不动这些字段。

use std::path::{Path, PathBuf};

use orditex_core::layout::DocStatus;
use orditex_store::{remove_dir_all_force, DocText, MetaPatch, Project, RestoreOptions, TrashStore};

fn tmpdir(tag: &str) -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/f22-store-test");
    let _ = std::fs::create_dir_all(&base);
    let dir = base.join(format!("{tag}-{}", std::process::id()));
    remove_dir_all_force(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_file(dir: &Path, rel: &str, text: &str) {
    let abs = dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    if let Some(p) = abs.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    std::fs::write(abs, text).unwrap();
}

fn project_with(tag: &str, files: &[(&str, &str)]) -> (PathBuf, Project) {
    let dir = tmpdir(tag);
    let _ = Project::create(&dir, "F22 元数据").unwrap();
    for (rel, body) in files {
        write_file(&dir, rel, body);
    }
    let mut p = Project::open(&dir).unwrap();
    p.save_if_dirty().unwrap();
    (dir, p)
}

fn manifest_raw(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(".orditex").join("project.json")).unwrap()
}

// ---------------------------------------------------------------- 默认值 / 序列化

#[test]
fn fresh_docs_have_empty_f22_defaults_and_serialize_compact() {
    let (dir, p) = project_with("defaults", &[("第一章.md", "雨夜。\n")]);
    let n = p.node("第一章.md").unwrap();
    assert_eq!(n.meta.doc_status(), None, "没设过状态 = 不画圆点");
    assert_eq!(n.meta.synopsis_text(), "");
    assert_eq!(n.meta.label_text(), "");
    assert!(n.meta.keywords.is_empty());
    assert_eq!(n.meta.keywords_text(), "");
    // 新建的工程存盘后，旧字段不会凭空多出来
    let raw = manifest_raw(&dir);
    assert!(!raw.contains("keywords"), "{raw}");
    assert!(!raw.contains("\"status\""), "{raw}");
    assert!(!raw.contains("\"synopsis\""), "{raw}");

    // 类型本身的稳定小写序列化
    assert_eq!(serde_json::to_string(&DocStatus::Draft).unwrap(), "\"draft\"");
    assert_eq!(serde_json::to_string(&DocStatus::Revising).unwrap(), "\"revising\"");
    assert_eq!(serde_json::to_string(&DocStatus::Final).unwrap(), "\"final\"");
    remove_dir_all_force(&dir);
}

// ---------------------------------------------------------------- 旧 manifest

#[test]
fn old_manifest_without_f22_fields_opens_with_defaults_and_saves_unchanged() {
    let dir = tmpdir("oldmanifest");
    std::fs::create_dir_all(dir.join(".orditex")).unwrap();
    write_file(&dir, "第一卷/第一章.md", "# 第一章\n\n旧稿正文。\n");
    write_file(&dir, "封面.md", "# 封面\n");
    // 升级前的 project.json：节点只有 path/title/kind/meta{include_in_export, words, favorite}
    let old = r#"{
  "version": 1,
  "title": "旧工程",
  "created": "2026-01-01T00:00:00Z",
  "roots": [
    {
      "path": "第一卷",
      "title": "第一卷",
      "kind": "folder",
      "meta": { "include_in_export": true, "words": 0 },
      "children": [
        {
          "path": "第一卷/第一章.md",
          "title": "第一章",
          "kind": "doc",
          "meta": { "label": "开场", "status": "draft", "include_in_export": true, "favorite": true, "words": 9 },
          "children": []
        }
      ]
    },
    {
      "path": "封面.md",
      "title": "封面",
      "kind": "doc",
      "meta": { "include_in_export": true, "words": 4 },
      "children": []
    }
  ]
}"#;
    std::fs::write(dir.join(".orditex").join("project.json"), old).unwrap();

    let mut p = Project::open(&dir).unwrap();
    let ch = p.node("第一卷/第一章.md").unwrap();
    // 旧文档里已有的 label / status 照样读；新字段按默认值
    assert_eq!(ch.meta.label_text(), "开场");
    assert_eq!(ch.meta.doc_status(), Some(DocStatus::Draft));
    assert_eq!(ch.meta.synopsis_text(), "");
    assert!(ch.meta.keywords.is_empty());
    assert!(ch.meta.favorite);
    let cover = p.node("封面.md").unwrap();
    assert_eq!(cover.meta.doc_status(), None, "没有 status 的旧文档：None");
    assert_eq!(cover.meta.label_text(), "");
    assert!(cover.meta.keywords.is_empty());

    // 不碰元数据直接保存：旧数据不被破坏，也不凭空多出 keywords / synopsis 键
    let before: serde_json::Value = serde_json::from_str(old).unwrap();
    p.save().unwrap();
    let raw = manifest_raw(&dir);
    let after: serde_json::Value = serde_json::from_str(&raw).unwrap();
    // 旧清单里每个节点的 path / title / kind / meta 逐键保留（老字段 favorite 等缺省值由 serde 补齐，
    // 这是升级前就有的行为，不算 F-22 改动）；F-22 新键一个都不该出现
    fn nodes(v: &serde_json::Value, out: &mut Vec<serde_json::Value>) {
        if let Some(arr) = v.as_array() {
            for n in arr {
                let mut m = n.get("meta").cloned().unwrap_or(serde_json::Value::Null);
                if let Some(obj) = m.as_object_mut() {
                    if obj.get("favorite") == Some(&serde_json::Value::Bool(false)) {
                        obj.remove("favorite");
                    }
                }
                out.push(serde_json::json!({
                    "path": n.get("path"), "title": n.get("title"), "kind": n.get("kind"), "meta": m
                }));
                if let Some(c) = n.get("children") {
                    nodes(c, out);
                }
            }
        }
    }
    let (mut bn, mut an) = (Vec::new(), Vec::new());
    nodes(&before["roots"], &mut bn);
    nodes(&after["roots"], &mut an);
    assert_eq!(bn, an, "没动元数据时旧字段应逐键保留：\n{raw}");
    for k in ["keywords", "synopsis", "\"status\"", "\"label\"", "locked", "archived"] {
        if k == "\"label\"" || k == "\"status\"" {
            continue; // 旧清单里本来就有这两个键，值保持不变已在上面逐键比对
        }
        assert!(!raw.contains(k), "旧清单不该多出 {k}：\n{raw}");
    }

    // 再打开仍正常
    let again = Project::open(&dir).unwrap();
    assert_eq!(again.node("第一卷/第一章.md").unwrap().meta.status.as_deref(), Some("draft"));
    remove_dir_all_force(&dir);
}

// ---------------------------------------------------------------- 设置 → 保存 → 重开

#[test]
fn set_meta_persists_all_fields_across_save_and_reopen() {
    let (dir, mut p) = project_with("roundtrip", &[("第一卷/第一章.md", "正文"), ("封面.md", "封面")]);
    let patch = MetaPatch::new()
        .synopsis("雨夜重逢。\n第二行：她没认出他。")
        .status(DocStatus::Revising)
        .label("第一卷 · 主线")
        .keywords_text("伏笔, 雨夜，重逢、伏笔 主线");
    let flags_before = {
        let m = &p.node("第一卷/第一章.md").unwrap().meta;
        (m.include_in_export, m.favorite, m.locked, m.archived, m.words)
    };
    let changed = p.set_meta("第一卷/第一章.md", &patch).unwrap();
    assert!(changed, "第一次设置应当有变化");
    assert!(p.is_dirty(), "改过元数据后应置脏，等 save_if_dirty 落盘");
    let saved = p.save_if_dirty().unwrap();
    assert!(saved, "save_if_dirty 应把 manifest 写盘");
    assert!(!p.is_dirty());

    // 磁盘上的原始 JSON：状态是稳定小写串；关键词是数组且已去重保序
    let raw = manifest_raw(&dir);
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let dump = serde_json::to_string(&v).unwrap();
    assert!(dump.contains("\"status\":\"revising\""), "{dump}");
    assert!(dump.contains("\"keywords\":[\"伏笔\",\"雨夜\",\"重逢\",\"主线\"]"), "{dump}");
    assert!(dump.contains("\"synopsis\":\"雨夜重逢。\\n第二行：她没认出他。\""), "{dump}");
    assert!(dump.contains("\"label\":\"第一卷 · 主线\""), "{dump}");

    // 重开：字段都在，其它字段没被顺手改掉
    let again = Project::open(&dir).unwrap();
    let n = again.node("第一卷/第一章.md").unwrap();
    assert_eq!(n.meta.synopsis_text(), "雨夜重逢。\n第二行：她没认出他。");
    assert_eq!(n.meta.doc_status(), Some(DocStatus::Revising));
    assert_eq!(n.meta.status.as_deref(), Some("revising"));
    assert_eq!(n.meta.label_text(), "第一卷 · 主线");
    assert_eq!(n.meta.keywords, vec!["伏笔".to_string(), "雨夜".to_string(), "重逢".to_string(), "主线".to_string()]);
    // 其它元数据（导出开关 / 收藏 / 锁定 / 归档 / 字数）一个都不该被顺手改掉
    assert_eq!((n.meta.include_in_export, n.meta.favorite, n.meta.locked, n.meta.archived, n.meta.words), flags_before);
    assert!(!n.meta.favorite && !n.meta.locked && !n.meta.archived);
    // 另一份文档不受影响
    let other = again.node("封面.md").unwrap();
    assert_eq!(other.meta.doc_status(), None);
    assert_eq!(other.meta.synopsis_text(), "");
    assert!(other.meta.keywords.is_empty());

    // 三态都能写、都能读回
    let mut p2 = Project::open(&dir).unwrap();
    for st in DocStatus::ALL {
        p2.set_meta("封面.md", &MetaPatch::new().status(st)).unwrap();
        p2.save().unwrap();
        let re = Project::open(&dir).unwrap();
        let m = &re.node("封面.md").unwrap().meta;
        assert_eq!(m.doc_status(), Some(st));
        assert_eq!(m.status.as_deref(), Some(st.as_str()));
    }
    remove_dir_all_force(&dir);
}

#[test]
fn set_meta_clears_fields_and_unchanged_patch_is_not_dirty() {
    let (dir, mut p) = project_with("clear", &[("章.md", "正文")]);
    let full = MetaPatch::new().synopsis("摘要").status(DocStatus::Final).label("A 线").keywords_text("甲, 乙");
    assert!(p.set_meta("章.md", &full).unwrap());
    p.save().unwrap();

    // 同样的值再来一次：没有变化，不置脏（不白写盘）
    assert!(!p.set_meta("章.md", &full).unwrap(), "值没变应返回 false");
    assert!(!p.is_dirty(), "值没变不该置脏");
    let empty = MetaPatch::new();
    assert!(empty.is_empty());
    assert!(!p.set_meta("章.md", &empty).unwrap());
    assert!(!p.is_dirty());

    // 只改状态：别的字段原样保留（部分更新）
    assert!(p.set_meta("章.md", &MetaPatch::new().status(DocStatus::Draft)).unwrap());
    let m = &p.node("章.md").unwrap().meta;
    assert_eq!(m.synopsis_text(), "摘要");
    assert_eq!(m.label_text(), "A 线");
    assert_eq!(m.keywords.len(), 2);
    p.save().unwrap();

    // 清空：空白摘要 / 空标签 / 空关键词 / clear_status
    let clear = MetaPatch::new().synopsis("   ").label("").keywords_text(" , ").clear_status();
    assert!(p.set_meta("章.md", &clear).unwrap());
    p.save().unwrap();
    let raw = manifest_raw(&dir);
    assert!(!raw.contains("keywords"), "清空后不该再写 keywords 键：{raw}");
    assert!(!raw.contains("\"synopsis\""));
    assert!(!raw.contains("\"status\""));
    assert!(!raw.contains("\"label\""));
    let again = Project::open(&dir).unwrap();
    let m = &again.node("章.md").unwrap().meta;
    assert_eq!(m.doc_status(), None);
    assert_eq!(m.synopsis_text(), "");
    assert_eq!(m.label_text(), "");
    assert!(m.keywords.is_empty());

    // 只有空白的关键词 / 标签：等于清空
    let mut p3 = Project::open(&dir).unwrap();
    p3.set_meta("章.md", &MetaPatch::new().keywords(&["  ".into(), "".into()]).label(" \t ")).unwrap();
    assert!(!p3.is_dirty(), "全是空白不算变化");
    remove_dir_all_force(&dir);
}

#[test]
fn unknown_legacy_status_text_is_left_alone_by_other_edits() {
    let (dir, mut p) = project_with("legacy", &[("章.md", "正文")]);
    // 旧稿里手写的自由状态：认不出三态，但也不能在改别的字段时被顺手清掉
    p.manifest_mut().roots.iter_mut().find(|n| n.path == "章.md").unwrap().meta.status = Some("二校".into());
    p.save().unwrap();
    let mut p = Project::open(&dir).unwrap();
    assert_eq!(p.node("章.md").unwrap().meta.doc_status(), None);
    p.set_meta("章.md", &MetaPatch::new().synopsis("新的摘要")).unwrap();
    p.save().unwrap();
    let again = Project::open(&dir).unwrap();
    assert_eq!(again.node("章.md").unwrap().meta.status.as_deref(), Some("二校"), "没点状态就不该改旧值");
    assert_eq!(again.node("章.md").unwrap().meta.synopsis_text(), "新的摘要");
    // 明确选了状态才覆盖
    let mut p = Project::open(&dir).unwrap();
    p.set_meta("章.md", &MetaPatch::new().status(DocStatus::Final)).unwrap();
    p.save().unwrap();
    let again = Project::open(&dir).unwrap();
    assert_eq!(again.node("章.md").unwrap().meta.status.as_deref(), Some("final"));
    remove_dir_all_force(&dir);
}

// ---------------------------------------------------------------- 拒绝非文档 / 不存在

#[test]
fn set_meta_rejects_folders_externals_and_missing_nodes_without_side_effects() {
    let (dir, mut p) = project_with("reject", &[("第一卷/第一章.md", "正文"), ("图.pdf", "%PDF-1.4")]);
    // 文件夹
    let err = p.set_meta("第一卷", &MetaPatch::new().synopsis("卷摘要")).unwrap_err();
    assert!(err.to_string().contains("只有文档"), "{err}");
    // 外部资源（pdf 归 External）
    let err = p.set_meta("图.pdf", &MetaPatch::new().label("附件")).unwrap_err();
    assert!(err.to_string().contains("只有文档"), "{err}");
    // 不在工程里
    let err = p.set_meta("不存在.md", &MetaPatch::new().status(DocStatus::Draft)).unwrap_err();
    assert_eq!(err.code, orditex_core::ErrCode::NotFound);
    // 都没有改动内存 / 脏标记
    assert!(!p.is_dirty(), "被拒绝的修改不该置脏");
    assert!(p.node("第一卷").unwrap().meta.synopsis.is_none());
    assert!(p.node("图.pdf").unwrap().meta.label.is_none());
    remove_dir_all_force(&dir);
}

// ---------------------------------------------------------------- 回收站 / 归档回归

#[test]
fn trash_and_restore_preserve_all_f22_fields() {
    let (dir, mut p) = project_with("trash", &[("第一卷/第一章.md", "潮水退了。\r\n")]);
    p.set_meta(
        "第一卷/第一章.md",
        &MetaPatch::new()
            .synopsis("回收站往返要带上我")
            .status(DocStatus::Final)
            .label("卷三 · B 线")
            .keywords(&["雨夜".into(), "重逢".into()]),
    )
    .unwrap();
    p.save().unwrap();
    let entry = p.move_to_trash("第一卷/第一章.md", Some("回归")).unwrap();
    p.save().unwrap();
    assert!(p.node("第一卷/第一章.md").is_none());

    let rep = p.restore_trashed(&entry.id, &RestoreOptions::default()).unwrap();
    assert!(rep.applied && rep.manifest_registered);
    let m = &p.node("第一卷/第一章.md").unwrap().meta;
    assert_eq!(m.synopsis_text(), "回收站往返要带上我");
    assert_eq!(m.doc_status(), Some(DocStatus::Final));
    assert_eq!(m.label_text(), "卷三 · B 线");
    assert_eq!(m.keywords, vec!["雨夜".to_string(), "重逢".into()]);
    p.save().unwrap();

    let again = Project::open(&dir).unwrap();
    let m = &again.node("第一卷/第一章.md").unwrap().meta;
    assert_eq!(m.doc_status(), Some(DocStatus::Final));
    assert_eq!(m.synopsis_text(), "回收站往返要带上我");
    assert_eq!(m.label_text(), "卷三 · B 线");
    assert_eq!(m.keywords.len(), 2);
    // 回收站确实空了
    assert!(TrashStore::new(&dir).list().unwrap().is_empty());
    remove_dir_all_force(&dir);
}

#[test]
fn archive_and_restore_preserve_all_f22_fields() {
    let (dir, mut p) = project_with("archive", &[("第一卷/第一章.md", "归档不改元数据")]);
    p.set_meta(
        "第一卷/第一章.md",
        &MetaPatch::new()
            .synopsis("归档往返")
            .status(DocStatus::Revising)
            .label("线 A")
            .keywords_text("伏笔, 暗线"),
    )
    .unwrap();
    p.save().unwrap();
    let archived_rel = p.archive("第一卷/第一章.md").unwrap();
    p.save().unwrap();
    assert!(archived_rel.starts_with(".orditex/archive/"));
    let m = &p.node(&archived_rel).unwrap().meta;
    assert!(m.archived);
    assert_eq!(m.synopsis_text(), "归档往返");
    assert_eq!(m.doc_status(), Some(DocStatus::Revising));
    assert_eq!(m.label_text(), "线 A");
    assert_eq!(m.keywords, vec!["伏笔".to_string(), "暗线".into()]);
    // 归档区里的文档仍然能被 set_meta 改（它还是 Doc）
    assert!(p.set_meta(&archived_rel, &MetaPatch::new().status(DocStatus::Final)).unwrap());
    assert_eq!(p.node(&archived_rel).unwrap().meta.doc_status(), Some(DocStatus::Final));

    let back = p.restore_archived(&archived_rel).unwrap();
    assert_eq!(back.path, "第一卷/第一章.md");
    p.save().unwrap();
    let again = Project::open(&dir).unwrap();
    let m = &again.node("第一卷/第一章.md").unwrap().meta;
    assert!(!m.archived);
    assert_eq!(m.synopsis_text(), "归档往返");
    assert_eq!(m.doc_status(), Some(DocStatus::Final), "归档里改的状态也要跟回来");
    assert_eq!(m.label_text(), "线 A");
    assert_eq!(m.keywords, vec!["伏笔".to_string(), "暗线".into()]);
    // 归档路径不再有节点
    assert!(again.node(&archived_rel).is_none());
    remove_dir_all_force(&dir);
}

#[test]
fn set_meta_does_not_touch_doc_body_or_text_based_fields() {
    let (dir, mut p) = project_with("body", &[("章.md", "原始正文一字不动。\n")]);
    let before = std::fs::read(dir.join("章.md")).unwrap();
    p.set_meta("章.md", &MetaPatch::new().synopsis("只改清单").status(DocStatus::Revising).label("卷一").keywords_text("甲")).unwrap();
    p.save().unwrap();
    assert_eq!(std::fs::read(dir.join("章.md")).unwrap(), before, "元数据不该碰正文文件");
    // read_doc 仍读得到原文
    let t: DocText = p.read_doc("章.md").unwrap();
    assert_eq!(t.text, "原始正文一字不动。\n");
    remove_dir_all_force(&dir);
}
