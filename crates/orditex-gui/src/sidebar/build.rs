//! 三个数据源 → 统一的 `Row` 列表。
use std::path::{Path, PathBuf};

use orditex_core::TextBuffer;
use orditex_store::Project;

use super::{Mode, Row, RowKind};
use crate::app::OrditexApp;

/// 目录树忽略规则
pub const IGNORE: &[&str] = &[".git", "node_modules", "target", ".orditex", ".svn", ".idea", ".vscode"];

/// 侧栏只显示"能当文档打开"的东西。
///
/// 用户要求：文件夹、md/txt、Word/EPUB 之外的东西**一律不显示**（pdf 已撤）
/// （apk、exe、图片这些混在稿子目录里只会添乱）。
pub fn shows_in_sidebar(path: &Path) -> bool {
    if path.is_dir() {
        return true;
    }
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("md")
            | Some("markdown")
            | Some("txt")
            | Some("docx")
                | Some("epub")
            | Some("mobi")
            | Some("html")
            | Some("htm")
    )
}

fn ext_kind(path: &Path) -> RowKind {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("md") | Some("markdown") | Some("txt") => RowKind::Doc,
        // 这些不是 md：打开走"导入/只读"，不在本编辑器里直接改
        Some("epub") | Some("mobi") | Some("docx") | Some("html") | Some("htm") => {
            RowKind::External
        }
        _ => RowKind::Doc,
    }
}

pub fn rows(app: &mut OrditexApp) -> Vec<Row> {
    match app.sidebar.mode() {
        Mode::Binder => binder_rows(app),
        Mode::Files => file_rows(app),
        Mode::Toc => toc_rows(app),
    }
}

/// Binder：manifest 为准，顺序即用户排序
fn binder_rows(app: &mut OrditexApp) -> Vec<Row> {
    let Some(project) = app.project.as_ref() else {
        return Vec::new();
    };
    let root = project.root().to_path_buf();
    // 产品简化批三：草稿/修订/定稿状态筛选 UI 已撤；Binder 始终按 manifest 正常树形展示（Row.status 仅作兼容读取，不参与显示/过滤）。
    let mut out = Vec::new();
    let expanded = app.sidebar.expanded.clone();
    walk_manifest(&root, &project.manifest().roots, 0, &expanded, &mut out, None);
    // 批 A：归档特殊文件夹固定在 Binder 最下方（所有普通文件夹/文档之后）；旧归档内部文档随其父节点仍可展开在其下。
    // 稳定分区，不改普通节点的相对顺序；即使旧 manifest 把归档放在中间也归底。
    {
        let (archive_rows, ordinary): (Vec<Row>, Vec<Row>) = out.into_iter().partition(|r| r.kind == RowKind::Archive || r.archived);
        out = ordinary;
        out.extend(archive_rows);
    }
    // OneDrive / 外部冲突：汇总成一行提示，不混进文件列表
    if let Some(summary) = project.report().conflict_summary() {
        out.insert(0, Row {
            key: "__conflict__".into(),
            title: summary,
            depth: 0,
            kind: RowKind::Conflict,
            has_children: false,
            expanded: false,
            label: None,
            status: None,
            words: 0,
            favorite: false,
            path: None,
            prev_sibling: None,
            archived: false,
            locked: false,
        });
    }
    out
}

fn walk_manifest(
    root: &Path,
    nodes: &[orditex_core::layout::ManifestNode],
    depth: u16,
    expanded: &std::collections::HashSet<String>,
    out: &mut Vec<Row>,
    prev: Option<String>,
) {
    let mut prev_key = prev;
    for n in nodes {
        let has_children = !n.children.is_empty();
        let is_open = expanded.contains(&n.path);
        // 归档区（`.orditex/archive`）是**特殊目录**，不是普通目录（docs/32 §二）
        let is_archive = orditex_store::project::is_archive_path(&n.path);
        let exists_on_disk = root.join(&n.path).exists();
        // An externally deleted folder is hidden together with its subtree. Keep its manifest entry (and
        // metadata/order) so a temporarily unavailable drive/folder can return; an explicit F5 refresh
        // forgets it instead. Missing individual documents stay visible as a red warning.
        if !exists_on_disk && n.kind == orditex_core::layout::NodeKind::Folder && !is_archive { continue; }
        let missing = !exists_on_disk;
        out.push(Row {
            key: n.path.clone(),
            title: if n.title.is_empty() { n.path.clone() } else { n.title.clone() },
            depth,
            kind: if is_archive {
                RowKind::Archive
            } else if missing {
                RowKind::Missing
            } else {
                match n.kind {
                    orditex_core::layout::NodeKind::Folder => RowKind::Folder,
                    orditex_core::layout::NodeKind::External => RowKind::External,
                    _ => RowKind::Doc,
                }
            },
            has_children,
            expanded: is_open,
            label: n.meta.label.clone(),
            status: n.meta.status.clone(),
            words: n.meta.words,
            favorite: n.meta.favorite,
            path: Some(PathBuf::from(&n.path)),
            prev_sibling: prev_key.clone(),
            archived: n.meta.archived || is_archive,
            locked: n.meta.locked && !n.meta.archived && !orditex_store::project::is_archived_path(&n.path),
        });
        let _ = missing;
        if has_children && is_open {
            walk_manifest(root, &n.children, depth + 1, expanded, out, None);
        }
        prev_key = Some(n.path.clone());
    }
}

/// F-22：筛选视图的行（只含 `status == want` 的文档，按 manifest 顺序平铺）。
///
/// - 文件夹本身不显示（它没有状态），但其下任意深度的文档都找得到，和文件夹展没展开无关；
/// - 行一律 `depth = 0`、`has_children = false`：这是一张按状态取出的清单，不是树；
/// - `status` 原样带进 `Row`，侧栏行右侧照常画同一枚批校记号；
/// - 磁盘上找不到的文档也显示（`RowKind::Missing`），不静默藏起来。
#[allow(dead_code)]
fn status_filtered_rows(root: &Path, nodes: &[orditex_core::layout::ManifestNode], want: orditex_core::layout::DocStatus, out: &mut Vec<Row>) {
    use orditex_core::layout::NodeKind;
    for n in nodes {
        if n.kind == NodeKind::Folder {
            status_filtered_rows(root, &n.children, want, out);
            continue;
        }
        if n.kind != NodeKind::Doc || n.meta.doc_status() != Some(want) || n.meta.archived {
            continue;
        }
        let missing = !root.join(&n.path).exists();
        out.push(Row {
            key: n.path.clone(),
            title: if n.title.is_empty() { n.path.clone() } else { n.title.clone() },
            depth: 0,
            kind: if missing { RowKind::Missing } else { RowKind::Doc },
            has_children: false,
            expanded: false,
            label: n.meta.label.clone(),
            status: n.meta.status.clone(),
            words: n.meta.words,
            favorite: n.meta.favorite,
            path: Some(PathBuf::from(&n.path)),
            prev_sibling: None,
            archived: n.meta.archived,
            locked: n.meta.locked && !n.meta.archived && !orditex_store::project::is_archived_path(&n.path),
        });
    }
}

/// 侧栏的「版本戳」：模式 / 浏览根 / 展开集合 / 状态筛选。变了才重建。
pub fn stamp(app: &OrditexApp) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    h.write_u8(match app.sidebar.mode() {
        Mode::Binder => 0,
        Mode::Files => 1,
        Mode::Toc => 2,
    });
    match app.sidebar.mode() {
        Mode::Files => {
            if let Some(r) = app.sidebar.browse.as_ref() {
                r.to_string_lossy().hash(&mut h);
            }
        }
        Mode::Binder => {
            if let Some(p) = app.project.as_ref() {
                p.root().to_string_lossy().hash(&mut h);
            }
            // F-22：筛选条件进戳 —— 换筛选就重建行（只影响侧栏显示）
            app.sidebar.filter.key().hash(&mut h);
        }
        Mode::Toc => {
            app.doc().serial.hash(&mut h);
            app.doc().buffer.version().hash(&mut h);
        }
    }
    let mut keys: Vec<&String> = app.sidebar.expanded.iter().collect();
    keys.sort();
    for k in keys {
        k.hash(&mut h);
    }
    h.finish()
}

/// 异步建树（PF-05）。
///
/// 文件模式要真的走磁盘：本机 1 万个文件同步走一遍 0.87s，笔记本上 7.6s——
/// 期间窗口完全冻住。这里把 walk 丢到后台线程，本帧最多等 20ms（小目录照样一帧内出来），
/// 没建好就先画上一版行，下一帧再来取。
///
/// 返回 `None` = 还在建，调用方保留旧行。
pub fn rows_async(app: &mut OrditexApp) -> Option<Vec<Row>> {
    match app.sidebar.mode() {
        // Binder / Toc 只是内存里的列表，同步建（几十行，不值得起线程）
        Mode::Binder => Some(binder_rows(app)),
        Mode::Toc => Some(toc_rows(app)),
        Mode::Files => file_rows_async(app),
    }
}

/// 浏览根：项目/文档所在目录，一旦定下不跟着当前文档跑（见 `file_rows` 的注释）
fn browse_root(app: &mut OrditexApp) -> PathBuf {
    if let Some(r) = app.sidebar.browse.clone() {
        return r;
    }
    let r = app
        .sidebar_root()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    app.sidebar.browse = Some(r.clone());
    r
}

fn file_rows_async(app: &mut OrditexApp) -> Option<Vec<Row>> {
    use std::sync::mpsc::RecvTimeoutError;
    let root = browse_root(app);
    let expanded = app.sidebar.expanded.clone();
    let want = stamp(app);

    // 已在建：等 20ms；小目录这一步就够建完，用户体验和同步没差别。
    //
    // 接收端挂在 `SidebarState` 上，不是进程级 static：一个进程里可以有多个 app
    // （无头用例并行跑就是），共用一个槽位时后动帧的那个会把前一个的扫描结果顶掉，
    // 于是 `rows` 迟迟不出现（ui51 的删除用例偶发红，2026-12-15 抓到）。
    if let Some((s, rx)) = app.sidebar.pending_rows.take() {
        if s == want {
            match rx.recv_timeout(std::time::Duration::from_millis(20)) {
                Ok(rows) => return Some(rows),
                Err(RecvTimeoutError::Timeout) => {
                    app.sidebar.pending_rows = Some((s, rx));
                    return None;
                }
                Err(RecvTimeoutError::Disconnected) => {} // 线程挂了：下一帧重来
            }
        }
        // 戳变了：旧扫描作废（rx 在这里 drop，线程发送时发现断开会自己结束）
    }

    let (tx, rx) = std::sync::mpsc::channel();
    let (root2, exp2) = (root.clone(), expanded.clone());
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let mut seen = 0usize;
        // 文件浏览器只展示当前浏览根一层；不再内联展开子树（进入目录靠双击切换 browse 根）。
        let _ = &exp2;
        let no_expand = std::collections::HashSet::new();
        walk_dir(&root2, &root2, 0, &no_expand, &mut out, &mut seen);
        for r in out.iter_mut() {
            if r.kind == RowKind::Folder { r.has_children = false; r.expanded = false; }
        }
        let _ = tx.send(out);
    });
    // 再等 20ms：小目录（测试夹具、普通工程）这一帧就能拿到
    match rx.recv_timeout(std::time::Duration::from_millis(20)) {
        Ok(rows) => Some(rows),
        Err(RecvTimeoutError::Timeout) => {
            app.sidebar.pending_rows = Some((want, rx));
            None
        }
        Err(RecvTimeoutError::Disconnected) => None,
    }
}

/// 文件目录树：从当前文档所在目录或工程根扫起
fn file_rows(app: &mut OrditexApp) -> Vec<Row> {
    // 浏览根：**一旦定下就不跟着当前文档跑**（以前 `sidebar_root()` 取"文档所在目录"，
    // 点开子文件夹里的文件之后根就变成那个子文件夹，再也回不去上级 —— 用户反馈的
    // "没有返回上级按钮"）。打开工程时会把 `browse` 清掉，让它重新跟随工程根。
    let root = match app.sidebar.browse.clone() {
        Some(r) => r,
        None => {
            let r = app
                .sidebar_root()
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
            app.sidebar.browse = Some(r.clone());
            r
        }
    };
    let _expanded = app.sidebar.expanded.clone();
    let mut out = Vec::new();
    let mut seen = 0usize;
    // 文件浏览器只展示当前浏览根一层；文件夹行不画/不响应展开 chevron。
    let no_expand = std::collections::HashSet::new();
    walk_dir(&root, &root, 0, &no_expand, &mut out, &mut seen);
    for r in out.iter_mut() {
        if r.kind == RowKind::Folder { r.has_children = false; r.expanded = false; }
    }
    out
}


/// 自然序比较：数字段按数值比，其余按字符比。
/// `img2` < `img10`，`第2章` < `第10章`，`a` < `a1`。
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let ab: Vec<char> = a.chars().collect();
    let bb: Vec<char> = b.chars().collect();
    let (mut i, mut j) = (0usize, 0usize);
    while i < ab.len() && j < bb.len() {
        let ca = ab[i];
        let cb = bb[j];
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            // 取两边的数字串，去掉前导 0 后按长度再按字典序比（避免溢出）
            let si = i;
            while i < ab.len() && ab[i].is_ascii_digit() { i += 1; }
            let sj = j;
            while j < bb.len() && bb[j].is_ascii_digit() { j += 1; }
            let na: String = ab[si..i].iter().collect();
            let nb: String = bb[sj..j].iter().collect();
            let ta = na.trim_start_matches('0');
            let tb = nb.trim_start_matches('0');
            let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
            if ord != Ordering::Equal {
                return ord;
            }
            continue;
        }
        if ca != cb {
            return ca.cmp(&cb);
        }
        i += 1;
        j += 1;
    }
    (ab.len() - i).cmp(&(bb.len() - j))
}

fn walk_dir(
    root: &Path,
    dir: &Path,
    depth: u16,
    expanded: &std::collections::HashSet<String>,
    out: &mut Vec<Row>,
    count: &mut usize,
) {
    if *count > 20_000 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut items: Vec<_> = rd.flatten().collect();
    // 自然序：目录在前，然后按"人眼顺序"排（img2 在 img10 前，第2章 在 第10章 前）
    items.sort_by(|a, b| {
        let ad = a.path().is_dir();
        let bd = b.path().is_dir();
        bd.cmp(&ad).then_with(|| {
            natural_cmp(
                &a.file_name().to_string_lossy().to_lowercase(),
                &b.file_name().to_string_lossy().to_lowercase(),
            )
        })
    });
    let mut prev: Option<String> = None;
    for e in items {
        let path = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') && name != ".orditex" {
            continue;
        }
        if IGNORE.contains(&name.as_str()) {
            continue;
        }
        // 只显示文件夹 + 文档类文件（apk / exe / 图片…都不显示）
        if !shows_in_sidebar(&path) {
            continue;
        }
        let is_dir = path.is_dir();
        let rel = path
            .strip_prefix(root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| name.clone());
        *count += 1;
        let is_open = expanded.contains(&rel);
        out.push(Row {
            key: rel.clone(),
            title: name,
            depth,
            kind: if is_dir { RowKind::Folder } else { ext_kind(&path) },
            has_children: is_dir,
            expanded: is_open,
            label: None,
            status: None,
            words: 0,
            favorite: false,
            path: Some(path.clone()),
            prev_sibling: prev.clone(),
            archived: false,
            locked: false,
        });
        if is_dir && is_open {
            walk_dir(root, &path, depth + 1, expanded, out, count);
        }
        prev = Some(rel);
    }
}

/// 目录模式：md 标题 / epub 章节。点了跳过去。
fn toc_rows(app: &mut OrditexApp) -> Vec<Row> {
    let mut rows = Vec::new();
    let toc = app.doc().toc.clone();
    if toc.is_empty() {
        // 这里**不再**往列表里塞一行"没有标题"的假数据：
        // 那行能点、能选中、还能按 F2 重命名，背后却没有任何文件（B4 顺手修掉）。
        // 现在返回空列表，交给 view::empty_state 画两行空态文案；
        // header 又会保证 toc 为空时根本停不在 Toc 模式（会退回工程/文件），
        // 所以这条空态实际是兜底，但兜底也得说人话。
        return Vec::new();
    }
    for (i, (level, title)) in toc.iter().enumerate() {
        rows.push(Row {
            // key 里带序号：同名的标题也能各自定位
            key: format!("__toc_{i}"),
            title: title.clone(),
            depth: (level.saturating_sub(1)) as u16,
            kind: RowKind::Doc,
            has_children: false,
            expanded: true,
            label: None,
            status: None,
            words: 0,
            favorite: false,
            path: None,
            prev_sibling: None,
            archived: false,
            locked: false,
        });
    }
    // 大文件只扫了前面一段：明说，否则用户会以为"后面的标题丢了"
    if app.doc().toc_truncated {
        rows.push(Row {
            key: "__toc_truncated".into(),
            title: if app.lang == crate::i18n::Lang::Zh {
                format!("（目录只扫了前 {}MB）", crate::app::TOC_MAX_BYTES >> 20)
            } else {
                format!("(first {}MB only)", crate::app::TOC_MAX_BYTES >> 20)
            },
            depth: 0,
            kind: RowKind::Section,
            has_children: false,
            expanded: false,
            label: None,
            status: None,
            words: 0,
            favorite: false,
            path: None,
            prev_sibling: None,
            archived: false,
            locked: false,
        });
    }
    rows
}

/// 打开工程：目录里有 project.json 才算工程，否则只当普通目录
pub fn open_project(root: &Path) -> Option<Project> {
    if orditex_store::project::manifest_path(root).exists() {
        // Project::open 内部规范化归档锁定；若旧 manifest 残留归档 locked=true 会只针对该自愈结果落盘，干净工程不重写。
        Project::open(root).ok()
    } else {
        None
    }
}



