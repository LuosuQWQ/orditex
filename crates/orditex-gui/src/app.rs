//! Stage 1：外壳 + 编辑区（自绘）+ 标签 + 状态栏 + 命令面板 + 中英切换
use eframe::egui;
use orditex_core::{CommandId, DocBuffer, TextBuffer, UndoStack};

use crate::i18n::{self, Key, Lang};
use crate::theme;
use crate::ui;

pub struct Document {
    /// 进程内唯一的身份。拆窗口（同进程多视口）时用它找回文档——
    /// 下标会随打开/关闭漂，内容哈希会随编辑变，只有这个不动。
    pub serial: u64,
    pub title: String,
    pub path: Option<std::path::PathBuf>,
    pub buffer: DocBuffer,
    pub dirty: bool,
    /// 「和磁盘一致」时的内容指纹（加载 / 保存成功后更新）。撤销回到这个状态 = 不脏（UI-15）。
    pub disk_hash: u64,
    pub cursor: usize,
    pub anchor: Option<usize>,
    pub scroll: f32,
    pub undo: UndoStack,
    /// 这个标签上次浏览的目录（切换标签时侧栏跟着回来）
    pub browse: Option<std::path::PathBuf>,
    /// 只读文档的分页文本（epub/mobi 每章一段）。空 = 普通文档。
    pub pages: Vec<String>,
    pub page: usize,
    /// 行尾风格：`true` = CRLF。打开时按多数派检测，保存时按它写回（不静默改用户的换行）。
    pub eol_crlf: bool,
    /// 这份文档是从哪个 **.docx** 导入的。
    ///
    /// 有了它，保存就能写回 docx（有限编辑闭环：打开 docx → 改 md → 存回 docx），
    /// 而不是在 docx 旁边莫名多出一个同名 .md。`None` = 普通 md/txt。
    pub docx_source: Option<std::path::PathBuf>,
    /// 打开/保存时算一次的"磁盘正文哈希"（会话草稿的 base_hash 用它，
    /// 不再每 2 秒整篇读盘重算 —— PF-03）。
    pub disk_text_hash: Option<u64>,
    /// 空白文档要不要显示欢迎页。
///
/// 以前是"文档为空就画欢迎页"，于是**新建出来的空白文档永远停在欢迎页**，
/// 光标放不进去、打字也看不见（用户报的"新建文件为什么永远是欢迎页"）。
/// 现在：只有"启动时那个初始空白文档"显示欢迎页，新建（Ctrl+N）直接给可编辑空页；
/// 欢迎页上随便打一个字或点一下也会立刻切到编辑态。
pub show_welcome: bool,
/// Project mode with zero open tabs is represented internally by one hidden blank placeholder.
/// It is never written to disk and is not drawn as a tab; the UI shows an empty project lobby instead.
pub project_empty: bool,
pub readonly: bool,
    /// 用户**主动**上的锁（docs/32 §四）。和 `readonly` 的分别：
    ///
    /// - `readonly`：**外部原因**——超过 200MB 的大小闸、epub/mobi 只读打开、文件被别的
    ///   窗口/进程占着。用户改不了这个原因，只能换文件或关掉占它的程序。
    /// - `locked`：用户自己在侧栏点「锁定」。落在工程 manifest（`meta.locked`）里，
    ///   重开工程仍然锁着；再点一次「锁定」就解开。
    ///
    /// 两者都拦住插入/删除/格式/撤销，提示语不一样，而且 `locked` 还额外拦**保存**和**归档**。
    pub locked: bool,
    /// 打开时发现上次未合并的分片
    pub recovered: bool,
    /// 磁盘契约（编码/换行/锁/WAL）
    pub io: crate::io::DocIo,
    /// 保存失败的原因（状态栏/提示用）
    pub save_error: Option<String>,
    /// 只读文档的目录（epub/mobi 才有）；有它侧栏才会出现「目录」
    pub toc: Vec<(usize, String)>,
    /// 拼写可疑词的字节区间（按需重算）
    pub spell_hits: Vec<(usize, usize)>,
    /// 目录只扫了文件的前一段（大文件）。侧栏会说明，免得用户以为"标题丢了"
    pub toc_truncated: bool,
    /// 保存时发现"磁盘已被外部改过"——需要用户选：覆盖 / 另存为 / 放弃。
    /// 这是**冲突窗口是否显示**的状态；真正的写保护见 `write_conflict`。
    pub conflict: bool,
    /// 未解决冲突的持久写保护：一旦恢复草稿发现磁盘已变、或保存时戳冲突，就锁住一切普通/自动写入。
    /// 只有显式「覆盖保存」成功或另存到新目标成功才解除；「放弃本次保存」/取消另存只隐藏窗口，不解除它。
    pub write_conflict: bool,
    /// 连续预览换路径：Some = 这个标签是可编辑的拼接预览（来源快照/区间/基线，见 `stitch.rs`）。
    pub stitch: Option<crate::stitch::StitchMeta>,
}

/// 拆到独立窗口的文档（**同一进程的立即视口**）。
///
/// 为什么不再起一个进程：每个进程都要单独建一个 OpenGL 上下文，
/// 实测一个空窗口就要 83 MB 工作集 / 约 45 MB 私有内存（见 docs/25 8.4）。
/// 同进程多视口共用同一个上下文，第二个窗口只多十几 MB。
pub struct DetachedWin {
    pub id: egui::ViewportId,
    pub doc: Document,
    /// 它原来在主窗口标签栏里的位置（收回时放回原位，UI-41）。
    /// `docs.len()` = 追加到末尾（外部双击文件开出来的窗口本来就不在标签栏里）。
    pub origin: usize,
}
/// 异步另存为在对话框返回后的动作。请求只认发起时的文档身份，不认返回时的 active。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveRequestPurpose {
    /// 普通另存为：成功后文档留在原来的标签或拆窗。
    Ordinary,
    /// 主窗关闭队列：成功后推进队列；取消/失败撤销关闭。
    CloseMainQueue,
    /// 拆窗关闭时保存：成功后只关闭原视口。
    CloseDetached(egui::ViewportId),
}

#[derive(Clone, Debug)]
pub struct SaveRequest {
    pub serial: u64,
    pub purpose: SaveRequestPurpose,
    pub default_name: String,
}

#[derive(Clone, Debug)]
pub struct InflightSave {
    pub ticket: u64,
    pub request: SaveRequest,
}

/// 画哪一档外壳：主窗口有标签栏/侧栏，拆出去的窗口只有标题栏+工具栏+正文+状态栏
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WinMode {
    Main,
    Detached,
}

/// 按"多数派"判断行尾：这一份里 CRLF 多就是 CRLF。
pub fn detect_crlf(text: &str) -> bool {
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count();
    crlf * 2 > lf
}



/// 文档身份自增（拆窗口/多视口靠它对上号）
static NEXT_SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_serial() -> u64 {
    NEXT_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Document {
    /// 选区"可见文字"（去掉 `**`/`#` 这类标记）—— 档①的默认复制语义（B13a）。
    ///
    /// 逐行用 `render_segments(hide_markers=true)` 还原成屏幕上看得到的字，
    /// 行与行之间用换行拼回去。`raw = true` 时直接给原文（"连标记一起复制"）。
    pub fn selection_text(&self, raw: bool) -> String {
        use orditex_core::TextBuffer;
        let Some((a, b)) = self.selection() else {
            return String::new();
        };
        let text = self.buffer.slice(a..b).to_string();
        if raw {
            return text;
        }
        let lang = if self.title.ends_with(".md") { orditex_syntax::highlight::Lang::Markdown } else { orditex_syntax::highlight::Lang::Plain };
        let mut st = orditex_syntax::highlight::State::default();
        let mut out = String::new();
        // 跨行强调：复制的可见文字必须和屏幕上一致（`**跨行` 那两行不能把标记带进剪贴板）
        let lines: Vec<&str> = text.split('\n').collect();
        let chain = orditex_syntax::emph::EmphChain::build(&lines, &vec![false; lines.len()]);
        for (i, line) in lines.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            let segs = orditex_syntax::segments::render_segments_link(line, true, false, lang, &mut st, chain.link(i));
            for sg in segs {
                out.push_str(&sg.text);
            }
        }
        out
    }


    pub fn untitled(lang: Lang) -> Self {
        Self {
            serial: next_serial(),
            // 新文档默认就是 **.md**（用户："新建文件应该是默认 .md，连个格式都没有"）
            title: format!("{}.md", i18n::t(lang, Key::Untitled)),
            path: None,
            buffer: DocBuffer::new_empty(),
            dirty: false,
            // 空白文档也算「和磁盘一致」：撤销回空内容时脏点要灭
            disk_hash: orditex_store::fnv1a64(b""),
            cursor: 0,
            anchor: None,
            scroll: 0.0,
            undo: UndoStack::default(),
            readonly: false,
            locked: false,
            recovered: false,
            show_welcome: true,
            project_empty: false,
            disk_text_hash: None,
            browse: None,
            pages: Vec::new(),
            page: 0,
            eol_crlf: true,
            docx_source: None,
            io: crate::io::DocIo::scratch(),
            save_error: None,
            toc: Vec::new(),
            toc_truncated: false,
        spell_hits: Vec::new(),
            conflict: false,
            write_conflict: false,
            stitch: None,
        }
    }

    pub fn from_path(path: std::path::PathBuf) -> Option<Self> {
        // S01：目录/不可读/非普通文件在进入锁、WAL、DocBuffer 之前拒绝；读取失败不能伪装成空稿。
        let meta = std::fs::metadata(&path).ok()?;
        if !meta.is_file() || std::fs::File::open(&path).is_err() { return None; }
        // 小文件：带 WAL 重放与文件锁；大文件：交给分片自愈
        let size = meta.len();
        if size <= orditex_core::CHUNK_THRESHOLD {
            // 先认工程根：工程里的文档 WAL 在工程根，不先定根就重放不到（真机踩过）
            let proj_root = find_project_root(&path);
            let (text, io) = crate::io::DocIo::load_text_anchored(&path, proj_root.as_deref());
            let eol_crlf = detect_crlf(&text);
            let title = path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "untitled".into());
            let replayed = io.replayed;
            // 真实磁盘基线（重放前）与重放后的当前正文分开：净效果回到磁盘一致时不能虚报未保存/已恢复。
            let disk_hash = io.disk_base_hash.unwrap_or_else(|| fnv1a64(""));
            let current_hash = fnv1a64(&text);
            let dirty = current_hash != disk_hash;
            let recovered = replayed > 0 && dirty;
            let doc_buf = DocBuffer::from_text(text);
            let (toc_v, toc_tr) = scan_headings_capped(&doc_buf, TOC_MAX_BYTES, TOC_MAX_ITEMS);
            return Some(Self {
                serial: next_serial(),
                toc: toc_v,
                toc_truncated: toc_tr,
        spell_hits: Vec::new(),
                conflict: false,
                write_conflict: false,
                stitch: None,
                title,
                path: Some(path),
                buffer: doc_buf,
                dirty,
                // 加载时的真实磁盘内容指纹：撤销回到这个状态就不算脏（UI-15）
                disk_hash,
                cursor: 0,
                anchor: None,
                scroll: 0.0,
                undo: UndoStack::default(),
                readonly: false,
                locked: false,
                recovered,
                io,
                save_error: None,
                show_welcome: false,
            project_empty: false,
                // 打开时算好（PF-03：别每 2 秒整篇重读）；冲突恢复时它仍是旧草稿的基准
                disk_text_hash: Some(disk_hash),
                browse: None,
                pages: Vec::new(),
                page: 0,
                eol_crlf,
                docx_source: None,
            });
        }
        // 大文件也必须先认工程根再开：`DocIo::open` 会把锁落在「文件旁边」，
        // 而 CLI 按工程根算锁 —— 两边互相看不见，同一个文档能同时被两边写（DS-04）。
        let proj_root = find_project_root(&path);
        let io = crate::io::DocIo::open_at(&path, proj_root.as_deref());
        let (buffer, recovered) = DocBuffer::open(&path).ok()?;
        let (toc_v, toc_tr) = scan_headings_capped(&buffer, TOC_MAX_BYTES, TOC_MAX_ITEMS);
        let title = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "untitled".into());
        Some(Self {
            serial: next_serial(),
            toc: toc_v,
            toc_truncated: toc_tr,
        spell_hits: Vec::new(),
            conflict: false,
            write_conflict: false,
            stitch: None,
            title,
            path: Some(path),
            buffer,
            dirty: false,
            // 分片文档不为了算指纹去读全文：给它一个不可能匹配的值，撤销后仍按「脏」处理
            disk_hash: u64::MAX,
            cursor: 0,
            anchor: None,
            scroll: 0.0,
            undo: UndoStack::default(),
            readonly: false,
            locked: false,
            recovered,
            io,
            save_error: None,
            disk_text_hash: None,
            show_welcome: false,
            project_empty: false,
            browse: None,
            pages: Vec::new(),
            page: 0,
            eol_crlf: true,
            docx_source: None,
        })
    }

    pub fn save(&mut self) -> bool {
        // STITCH-M03 最终兜底：拼接预览没有自己的磁盘正文，普通 save 绝不能把它当合并稿写出或清脏。
        // 唯一合法写回路径是 Ctrl+S → stitch_save_to_sources（分摊到来源并各自原子保存）。
        if self.stitch.is_some() {
            self.save_error = Some("拼接预览不能直接保存为普通文件：请用 Ctrl+S 写回各来源，或先关闭预览。/ A stitched preview cannot be saved directly: use Ctrl+S to write back to its sources.".into());
            return false;
        }
        // 锁定 = 连保存都不做（docs/32 §四）：既然一个字都改不了，落盘只会把
        // "用户以为改过了"的错觉写进磁盘。解锁后才能存。
        if self.locked {
            self.save_error = Some(if self.title.is_empty() {
                String::from("locked")
            } else {
                format!("{} 已锁定，不能保存", self.title)
            });
            return false;
        }
        // 未解决冲突的持久闸门：恢复草稿/外部修改后，后台自动保存、强制刷新、手动保存都不能静默覆盖。
        // 出口只有显式覆盖保存成功或另存到新目标成功（后两者由各自调用方解除此状态）。
        if self.write_conflict {
            self.conflict = true;
            self.save_error = Some("磁盘上的版本已被外部修改，尚未明确选择覆盖；本次没有写入。".to_string());
            return false;
        }
        // 恢复日志有错时正文可能只是部分重放结果：绝不能写回去，更不能清掉唯一证据。
        if let Some(reason) = &self.io.replay_err {
            self.save_error = Some(format!("恢复日志有错误，未保存：{reason}"));
            return false;
        }
        // 从 docx 导入的文档：保存 = 导出回 docx（markdown 只是编辑时的中间态）
        if let Some(src) = self.docx_source.clone() {
            // Word 来源不是普通文件缓冲；保存前也必须发现外部应用已经改过原 docx，不能静默覆盖。
            if let Some(prev) = self.io.disk_stamp {
                let mut probe = crate::io::DocIo::scratch();
                probe.refresh_stamp(&src);
                if probe.disk_stamp != Some(prev) {
                    // Word 的覆盖必须整篇重编码 docx，不能走普通文本冲突条的 force_save；这里走明确错误拒绝静默写。
                    self.conflict = false;
                    self.save_error = Some(format!("磁盘上的 {} 已被外部修改，未保存", src.display()));
                    return false;
                }
            }
            let md = self.buffer.slice(0..self.buffer.len_bytes()).to_string();
            // **拿原 docx 当模板**：转换器会复用它的 styles.xml（字体/字号/颜色）与
            // sectPr（纸张/页边距）。所以"打开 Word → 改字 → 存回 Word"之后，
            // 样式和页面设置不变；变的只有 md 能表达的那部分语义格式（粗/斜/标题/列表）。
            // 真正"逐字节只改文字"的 patch 路线在 docs/25 里记成 D7（用 patch_docx_text_bytes）。
            let opts = orditex_convert::DocxOptions {
                reference: Some(src.clone()),
                base_dir: src.parent().map(|p| p.to_path_buf()),
                ..Default::default()
            };
            match orditex_convert::export(&md, orditex_convert::Target::Docx, &opts) {
                Ok(orditex_convert::Exported::Docx(d)) => {
                    return match orditex_store::write_atomic(&src, &d.bytes) {
                        Ok(_) => {
                            self.dirty = false;
                            self.disk_hash = orditex_store::fnv1a64(
                                self.buffer.slice(0..self.buffer.len_bytes()).as_bytes(),
                            );
                            self.disk_text_hash = Some(self.disk_hash);
                            self.io.refresh_stamp(&src);
                            self.conflict = false;
                            self.write_conflict = false;
                            self.save_error = None;
                            true
                        }
                        Err(e) => {
                            self.save_error = Some(format!("{e}"));
                            false
                        }
                    };
                }
                Ok(_) => {
                    self.save_error = Some("导出结果不是 docx".into());
                    return false;
                }
                Err(e) => {
                    self.save_error = Some(format!("{e}"));
                    return false;
                }
            }
        }
        let Some(path) = self.path.clone() else { return false };
        if self.buffer.is_chunked() {
            match self.buffer.save_to(&path) {
                Ok(_) => {
                    self.dirty = false;
                    self.save_error = None;
                    // 分片保存以前不清 WAL（只有 `DocIo::save` 那条路清）：
                    // 大文件崩过一次之后，下次打开会把 WAL 里早就落盘的编辑又重放一遍，
                    // 内容重复（静态审读 ST-04）。
                    self.io.mark_saved(&path);
                    self.conflict = false;
                    self.write_conflict = false;
                    true
                }
                Err(e) => {
                    self.save_error = Some(format!("{e}"));
                    false
                }
            }
        } else {
            let text = self.buffer.slice(0..self.buffer.len_bytes()).to_string();
            // 行尾**只归一化一次**（在 `DocIo::save` 里按 `io.newline` 做）。
            //
            // 以前这里先按 `eol_crlf` 转一遍，`DocIo::save` 又按 `io.newline` 转一遍：
            // 而 `io.newline` 从来没有跟着 `eol_crlf` 更新（scratch 文档恒为 CRLF），
            // 于是状态栏那个 CRLF/LF 开关**永远无效**，混排内容还会被来回翻两次。
            self.io.newline = if self.eol_crlf {
                orditex_store::NewlineStyle::Crlf
            } else {
                orditex_store::NewlineStyle::Lf
            };
            match self.io.save(&path, &text) {
                Ok(_) => {
                    self.dirty = false;
                    self.disk_hash = orditex_store::fnv1a64(text.as_bytes());
                    self.disk_text_hash = Some(self.disk_hash);
                    self.save_error = None;
                    self.conflict = false;
                    self.write_conflict = false;
                    true
                }
                Err(e) => {
                    // 外部改过 → 弹三选一，而不是只报个错；同时锁住后台写入直到明确覆盖/另存成功。
                    if e.code == orditex_core::ErrCode::Conflict {
                        self.conflict = true;
                        self.write_conflict = true;
                    }
                    self.save_error = Some(format!("保存失败（{}）：{e}", path.display()));
                    false
                }
            }
        }
    }

    /// 对**明确文档**提交另存为：先安全写目标，成功后才整体换绑。
    /// 编码/BOM/换行沿用源策略；scratch 与 Word 导入稿固定 UTF-8 无 BOM、LF。
    pub(crate) fn save_as_commit(&mut self, path: &std::path::Path) -> orditex_core::Result<()> {
        let same = self.path.as_deref().map(|p| {
            p == path || (p.exists() && path.exists() && std::fs::canonicalize(p).ok() == std::fs::canonicalize(path).ok())
        }).unwrap_or(false);
        if same {
            if self.save() { return Ok(()); }
            let msg = self.save_error.clone().unwrap_or_else(|| "保存失败".to_string());
            return Err(orditex_core::OrditexError::general(msg));
        }
        let scratch = self.path.is_none() || self.docx_source.is_some();
        let encoding = if scratch { orditex_store::TextEncoding::Utf8 } else { self.io.encoding };
        let had_bom = if scratch { false } else { self.io.had_bom };
        let newline = if scratch { orditex_store::NewlineStyle::Lf } else if self.eol_crlf { orditex_store::NewlineStyle::Crlf } else { orditex_store::NewlineStyle::Lf };
        let source_err = self.io.encoding_err.clone();
        let source_had_errors = if scratch { false } else { self.io.had_errors };
        let text = self.buffer.slice(0..self.buffer.len_bytes()).to_string();
        let root = find_project_root(path);
        let mut target_io = crate::io::DocIo::open_at(path, root.as_deref());
        if target_io.lock_path().is_none() {
            let why = target_io.lock_err.clone().unwrap_or_else(|| "无法取得目标文件锁".to_string());
            return Err(orditex_core::OrditexError::general(format!("另存为失败（{}）：{why}", path.display())));
        }
        target_io.encoding = encoding;
        target_io.had_bom = had_bom;
        target_io.newline = newline;
        target_io.had_errors = source_had_errors;
        target_io.encoding_err = source_err.clone();
        target_io.lock_err = source_err;
        target_io.save(path, &text)?;
        // 目标已安全替换。旧目标尚未提交的日志只按旧磁盘状态收尾，之后不能再给新目标使用。
        if let Some(old_path) = self.path.clone() {
            if old_path != path {
                self.io.mark_saved(&old_path);
                // 旧键若因重放错误被保守保留，这里隔离旧 WAL 并释放旧写通道，不能让旧文件名
                // 留下一个会阻塞将来同名新文档的“幽灵 WAL”。新目标此时已有完整权威正文。
                self.io.retire_old_wal_after_save_as();
            }
        }
        let title = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| self.title.clone());
        let hash = orditex_store::fnv1a64(text.as_bytes());
        self.path = Some(path.to_path_buf());
        self.title = title;
        self.docx_source = None;
        self.io = target_io;
        self.disk_hash = hash;
        self.disk_text_hash = Some(hash);
        self.eol_crlf = newline == orditex_store::NewlineStyle::Crlf;
        self.dirty = false;
        self.conflict = false;
        self.write_conflict = false;
        self.save_error = None;
        self.locked = false;
        self.readonly = false;
        self.recovered = false;
        self.show_welcome = false;
        Ok(())
    }

    pub fn word_count(&self) -> usize {
        // 大文件不逐字统计（状态栏/检查器另有未知显示）；与 manifest、侧栏、CLI、统计共用同一算法：
        // CJK 逐字 + 连续字母数字串按词。旧实现漏数字/扩展汉字，导致同一保存版本状态栏与清单不一致。
        if self.buffer.len_bytes() > (2 << 20) {
            return 0;
        }
        let s = self.buffer.slice(0..self.buffer.len_bytes());
        orditex_store::count_words(&s) as usize
    }

    pub fn line_col(&self) -> (usize, usize) {
        self.buffer
            .byte_to_line_col(self.cursor)
            .unwrap_or((1, 1))
    }

    /// 光标前一个字符的字节长度（不读全文）
    fn prev_char_len(&self, at: usize) -> usize {
        if at == 0 {
            return 0;
        }
        let lo = at.saturating_sub(4);
        self.buffer
            .slice(lo..at)
            .chars()
            .next_back()
            .map(|c| c.len_utf8())
            .unwrap_or(0)
    }

    fn next_char_len(&self, at: usize) -> usize {
        let len = self.buffer.len_bytes();
        if at >= len {
            return 0;
        }
        let hi = (at + 4).min(len);
        self.buffer
            .slice(at..hi)
            .chars()
            .next()
            .map(|c| c.len_utf8())
            .unwrap_or(0)
    }

    /// 带自动配对的输入：`(` → `()|`，右括号已存在则跳过
    pub fn insert_typed(&mut self, text: &str) {
        let mut chars = text.chars();
        let (Some(first), None) = (chars.next(), chars.next()) else {
            self.insert_text(text);
            return;
        };
        // 选中一段再打字 = 替换，别走自动配对
        if self.selection().is_some() {
            self.insert_text(text);
            return;
        }
        let at = self.cursor;
        let line_start = self.buffer.line_to_byte(self.line_col().0).unwrap_or(0);
        let line_end = self
            .buffer
            .line_to_byte(self.line_col().0 + 1)
            .unwrap_or(self.buffer.len_bytes());
        let before = self.buffer.slice(line_start..at).to_string();
        let after = self.buffer.slice(at..line_end).to_string();
        match orditex_syntax::pairs::decide(&before, &after, first) {
            orditex_syntax::pairs::PairAction::Skip => {
                self.cursor = at + first.len_utf8();
                self.anchor = None;
            }
            orditex_syntax::pairs::PairAction::Insert(l, r) => {
                let mut s = String::new();
                s.push(l);
                s.push(r);
                self.insert_text(&s);
                self.cursor = at + l.len_utf8();
            }
            orditex_syntax::pairs::PairAction::None => self.insert_text(text),
        }
    }

    /// 把字节偏移夹到**字符边界**（中文/emoji 中间的位置会被往里收）。
    ///
    /// 会话恢复、CLI 传进来的 `byte:N`、以及测试直接改 `cursor` 都可能给出非边界位置；
    /// 不夹的话 `replace` 会失败、输入被静默吞掉（"打字没反应"，ST-05）。
    pub fn snap_byte(buf: &orditex_core::DocBuffer, at: usize) -> usize {
        let len = buf.len_bytes();
        let at = at.min(len);
        let Some((line, _)) = buf.byte_to_line_col(at) else {
            return at;
        };
        let start = buf.line_to_byte(line).unwrap_or(0);
        let text = buf.line(line).to_string();
        let mut local = at.saturating_sub(start).min(text.len());
        while local > 0 && !text.is_char_boundary(local) {
            local -= 1;
        }
        start + local
    }

    /// 这份文档能不能改（docs/32 §四）。
    ///
    /// 插入 / 删除 / 格式 / 撤销 的**唯一**入口判定：外部只读和用户锁定都拦在这里，
    /// 两边语义不同但闸门是同一道，免得漏掉某一条编辑路径。
    pub fn editable(&self) -> bool {
        !self.readonly && !self.locked
    }

    /// 用户锁定时的提示语（`readonly` 的提示语在 `format_guarded` 里）。
    pub fn locked_reason(&self, zh: bool) -> String {
        if zh {
            "这份文档已锁定：先解锁才能编辑".to_string()
        } else {
            "This document is locked".to_string()
        }
    }

    pub fn insert_text(&mut self, text: &str) {
        // 只读文档（epub/mobi）只允许阅读：所有插入都从这里进，一刀切。
        // 用户锁定的文档同样拦在这里（docs/32 §四）。
        if !self.editable() {
            return;
        }
        // 光标/锚点可能落在字符中间（会话恢复、外部传入的字节偏移）：先夹回边界，
        // 否则 replace 会失败、这一下输入**静默消失**（ST-05）。
        self.cursor = Self::snap_byte(&self.buffer, self.cursor);
        if let Some(a) = self.anchor {
            self.anchor = Some(Self::snap_byte(&self.buffer, a));
        }
        // 有选区：输入即替换选区（一次撤销回退整段，不是"删一次 + 插一次"）
        if let Some((a, b)) = self.selection() {
            let removed = self.buffer.slice(a..b).to_string();
            if self.buffer.replace(a..b, text).is_ok() {
                self.io.append_wal(a, b - a, text);
                self.undo.record(a, &removed, text);
                self.cursor = a + text.len();
                self.anchor = None;
                self.dirty = true;
            }
            return;
        }
        let at = self.cursor;
        match self.buffer.replace(at..at, text) {
            Ok(_cs) => {
                self.io.append_wal(at, 0, text);
                self.undo.record(at, "", text);
                self.cursor = at + text.len();
                self.anchor = None;
                self.dirty = true;
            }
            Err(e) => {
                // 夹过边界还失败就是真问题（只读/越界）：必须让人看见，不能装作没发生。
                // `Document` 没有单独的提示通道，借 `save_error`（它在 app.rs 里会被弹出来）。
                self.save_error = Some(format!("这次输入没落下去（{e}）"));
            }
        }
    }

    /// 回车。Markdown 编辑器该有的行为（外部项目的经验）：
    /// - 列表项内回车 → 续一个同样的标记（有序列表数字 +1）
    /// - **空列表项回车 → 结束列表**（把标记删掉），而不是再加一个空项
    /// - 引用内回车 → 续 `> `
    /// - 光标不在行尾时按普通换行（不猜用户想干什么）
    pub fn enter(&mut self) {
        // 回车同样走唯一编辑权限闸门：空列表项/空引用的结束标记以前直接 replace + 记 WAL，
        // 绕过了只读/锁定保护，会把锁定稿改脏。先挡住，再沿用原有列表/引用按键行为。
        if !self.editable() {
            return;
        }
        let line_no = self.line_col().0;
        let line_start = self.buffer.line_to_byte(line_no).unwrap_or(0);
        let line_end = self
            .buffer
            .line_to_byte(line_no + 1)
            .map(|x| x.saturating_sub(1))
            .unwrap_or(self.buffer.len_bytes());
        let line = self.buffer.slice(line_start..line_end).to_string();
        let at_end = self.cursor >= line_end;

        if at_end {
            if let Some((indent, marker, rest)) = split_list_item(&line) {
                if rest.trim().is_empty() {
                    // 空项：把这一行的标记整个删掉 = 结束列表
                    let from = line_start;
                    let to = line_start + indent.len() + marker.len();
                    let removed = self.buffer.slice(from..to).to_string();
                    if self.buffer.replace(from..to, "").is_ok() {
                        self.io.append_wal(from, to - from, "");
                        self.undo.record(from, &removed, "");
                        self.cursor = from;
                        self.anchor = None;
                        self.dirty = true;
                    }
                    return;
                }
                let next = next_marker(&marker);
                self.insert_text(&format!("\n{indent}{next}"));
                return;
            }
            if let Some(q) = quote_prefix(&line) {
                if line.trim() == ">" || line.trim() == ">" {
                    // 空引用：结束引用
                    let from = line_start;
                    let to = line_start + q.len();
                    let removed = self.buffer.slice(from..to).to_string();
                    if self.buffer.replace(from..to, "").is_ok() {
                        self.io.append_wal(from, to - from, "");
                        self.undo.record(from, &removed, "");
                        self.cursor = from;
                        self.anchor = None;
                        self.dirty = true;
                    }
                    return;
                }
                self.insert_text(&format!("\n{q}"));
                return;
            }
        }
        self.insert_text("\n");
    }

    /// 让光标所在行进入视野（查找跳转 / 撤销后都用得上）。
    ///
    /// 这里只做"最少滚动"：行在视野内就不动，在视野外才把这一行贴到上/下边缘。
    pub fn scroll_to_cursor(&mut self) {
        // 行高与编辑器保持一致（26pt 正文行；估算够用）
        const LINE_H: f32 = 26.0;
        let line = self.buffer.byte_to_line_col(self.cursor).map(|(l, _)| l).unwrap_or(1);
        let y = (line.saturating_sub(1)) as f32 * LINE_H;
        // 可视高度在 Document 里拿不到（要等编辑器布局），保守按 30 行算
        const VIEW_LINES: f32 = 30.0;
        let view_h = VIEW_LINES * LINE_H;
        if y < self.scroll {
            self.scroll = y;
        } else if y + LINE_H > self.scroll + view_h {
            self.scroll = y + LINE_H - view_h;
        }
        self.scroll = self.scroll.max(0.0);
    }

    pub fn backspace(&mut self) {
        if !self.editable() {
            return;
        }
        if self.selection().is_some() {
            let _ = self.delete_selection();
            return;
        }
        let n = self.prev_char_len(self.cursor);
        if n == 0 {
            return;
        }
        let from = self.cursor - n;
        let removed = self.buffer.slice(from..self.cursor).to_string();
        if self.buffer.replace(from..self.cursor, "").is_ok() {
            self.io.append_wal(from, n, "");
            self.undo.record(from, &removed, "");
            self.cursor = from;
            // **必须清掉锚点**：以前只挪 cursor，`anchor` 还停在旧位置，
            // 于是 Shift+→ ← 退格之后凭空出现一个 1 字节的选区（端点还可能落在
            // 中文字符中间），接下来打的字被"替换选区"逻辑吞掉（无头压测最小复现 4 步）。
            self.anchor = None;
            self.dirty = true;
        }
    }

    /// 删除当前选区（剪切/替换用）。返回被删掉的原文。
    pub fn delete_selection(&mut self) -> Option<String> {
        if !self.editable() {
            return None;
        }
        let (a, b) = self.selection()?;
        let removed = self.buffer.slice(a..b).to_string();
        if self.buffer.replace(a..b, "").is_ok() {
            self.io.append_wal(a, b - a, "");
            self.undo.record(a, &removed, "");
            self.cursor = a;
            self.anchor = None;
            self.dirty = true;
            Some(removed)
        } else {
            None
        }
    }

    pub fn delete_forward(&mut self) {
        if !self.editable() {
            return;
        }
        if self.selection().is_some() {
            let _ = self.delete_selection();
            return;
        }
        let n = self.next_char_len(self.cursor);
        if n == 0 {
            return;
        }
        let to = self.cursor + n;
        let removed = self.buffer.slice(self.cursor..to).to_string();
        if self.buffer.replace(self.cursor..to, "").is_ok() {
            self.io.append_wal(self.cursor, n, "");
            self.undo.record(self.cursor, &removed, "");
            // 同 backspace：删除后锚点必须清掉，否则留下"幽灵选区"
            self.anchor = None;
            self.dirty = true;
        }
    }

    /// 当前文档用的行尾符（与 `eol_crlf` 一致）。
    fn line_sep(&self) -> &'static str {
        if self.eol_crlf { "\r\n" } else { "\n" }
    }

    /// 行操作范围：`(首行号 1 起, 末行号 1 起, [(内容, 原行尾)], 块起字节, 块止字节)`。
    /// 选区尾正好落在下一行行首时那一行不算；文档末尾的幽灵空行不算。
    fn selected_lines(&self) -> (usize, usize, Vec<(String, String)>, usize, usize) {
        let len = self.buffer.len_bytes();
        let (a, b) = match self.selection() {
            Some((x, y)) => (x.min(y).min(len), x.max(y).min(len)),
            None => (self.cursor.min(len), self.cursor.min(len)),
        };
        let first = self.buffer.byte_to_line_col(a).map(|(l, _)| l).unwrap_or(1);
        let mut last = self
            .buffer
            .byte_to_line_col(b)
            .map(|(l, _)| l)
            .unwrap_or(first)
            .max(first);
        if b > a && last > first && self.buffer.line_to_byte(last) == Some(b) {
            last -= 1;
        }
        last = last.min(self.buffer.line_count()).max(first);
        let start = self.buffer.line_to_byte(first).unwrap_or(0);
        let mut end = self.buffer.line_to_byte(last + 1).unwrap_or(len);
        let mut lines: Vec<(String, String)> = Vec::new();
        for n in first..=last {
            let s = self.buffer.line_to_byte(n).unwrap_or(len);
            let e = self.buffer.line_to_byte(n + 1).unwrap_or(len);
            let raw = self.buffer.slice(s..e).to_string();
            let content = self.buffer.line(n).to_string();
            let term = if raw.len() >= content.len() {
                raw[content.len()..].to_string()
            } else {
                String::new()
            };
            lines.push((content, term));
        }
        if end == len && lines.len() > 1 {
            let ghost = lines
                .last()
                .map(|(c, t)| c.is_empty() && t.is_empty())
                .unwrap_or(false);
            if ghost {
                lines.pop();
                last -= 1;
                end = self.buffer.line_to_byte(last + 1).unwrap_or(len);
            }
        }
        (first, last, lines, start, end)
    }

    /// F-03：当前行 / 选中行 上移或下移一段（Alt+↑/↓）。一次撤销可回退。
    pub fn move_lines(&mut self, up: bool) -> bool {
        if !self.editable() {
            return false;
        }
        let len = self.buffer.len_bytes();
        let count = self.buffer.line_count();
        let (first, last, lines, start, end) = self.selected_lines();
        let sep = self.line_sep();
        let old_cursor = self.cursor;
        let old_anchor = self.anchor;
        let (rs, re, new_text, delta, span) = if up {
            if first <= 1 {
                return false;
            }
            let prev = self.buffer.line(first - 1).to_string();
            let rs = self.buffer.line_to_byte(first - 1).unwrap_or(0);
            let re = end;
            let mut new_text = String::new();
            for (i, (c, _)) in lines.iter().enumerate() {
                new_text.push_str(c);
                if i + 1 < lines.len() {
                    new_text.push_str(sep);
                }
            }
            new_text.push_str(sep);
            new_text.push_str(&prev);
            if last < count {
                new_text.push_str(sep);
            }
            let delta = -(prev.len() as isize + sep.len() as isize);
            let span: usize = lines.iter().map(|(c, t)| c.len() + t.len()).sum();
            (rs, re, new_text, delta, span)
        } else {
            if last >= count {
                return false;
            }
            let next = self.buffer.line(last + 1).to_string();
            let rs = start;
            let re = if last + 1 < count {
                self.buffer.line_to_byte(last + 2).unwrap_or(len)
            } else {
                len
            };
            let mut new_text = String::new();
            new_text.push_str(&next);
            new_text.push_str(sep);
            for (i, (c, _)) in lines.iter().enumerate() {
                new_text.push_str(c);
                if i + 1 < lines.len() {
                    new_text.push_str(sep);
                }
            }
            if last + 1 < count {
                new_text.push_str(sep);
            }
            let delta = next.len() as isize + sep.len() as isize;
            let span: usize = lines.iter().map(|(c, t)| c.len() + t.len()).sum();
            (rs, re, new_text, delta, span)
        };
        let old = self.buffer.slice(rs..re).to_string();
        if old == new_text {
            return false;
        }
        let len_delta = new_text.len() as isize - old.len() as isize;
        let remap = |p: usize| -> usize {
            if up {
                let block_start = rs + (-delta) as usize;
                if p >= block_start && p <= block_start + span {
                    ((p as isize + delta).max(rs as isize)) as usize
                } else if p > re {
                    (p as isize + len_delta) as usize
                } else {
                    p
                }
            } else if p >= rs && p <= rs + span {
                (p as isize + delta) as usize
            } else if p > re {
                (p as isize + len_delta) as usize
            } else {
                p
            }
        };
        match self.buffer.replace(rs..re, &new_text) {
            Ok(_) => {
                self.io.append_wal(rs, old.len(), &new_text);
                self.undo.record(rs, &old, &new_text);
                let new_len = self.buffer.len_bytes();
                self.cursor = remap(old_cursor).min(new_len);
                self.anchor = old_anchor.map(|p| remap(p).min(new_len));
                self.dirty = true;
                true
            }
            Err(e) => {
                self.save_error = Some(format!("移动行失败：{e}"));
                false
            }
        }
    }

    /// F-03：复制当前行 / 选中行（Ctrl+D）。光标留在原行。
    pub fn duplicate_lines(&mut self) -> bool {
        if !self.editable() {
            return false;
        }
        let len = self.buffer.len_bytes();
        let count = self.buffer.line_count();
        let (_first, last, lines, _start, end) = self.selected_lines();
        let sep = self.line_sep();
        let mut joined = String::new();
        for (i, (c, _)) in lines.iter().enumerate() {
            joined.push_str(c);
            if i + 1 < lines.len() {
                joined.push_str(sep);
            }
        }
        let (at, ins) = if last < count {
            (end, format!("{joined}{sep}"))
        } else {
            (len, format!("{sep}{joined}"))
        };
        match self.buffer.replace(at..at, &ins) {
            Ok(_) => {
                self.io.append_wal(at, 0, &ins);
                self.undo.record(at, "", &ins);
                self.anchor = None;
                self.dirty = true;
                true
            }
            Err(e) => {
                self.save_error = Some(format!("复制行失败：{e}"));
                false
            }
        }
    }

    /// F-03：删除当前行 / 选中行（Ctrl+Shift+K）。一次撤销可回退。
    pub fn delete_lines(&mut self) -> bool {
        if !self.editable() {
            return false;
        }
        let len = self.buffer.len_bytes();
        let count = self.buffer.line_count();
        let sep = self.line_sep();
        let (first, last, _lines, start, end) = self.selected_lines();
        let (ds, de) = if last < count {
            (start, end)
        } else if first > 1 {
            (start.saturating_sub(sep.len()), len)
        } else {
            (0, len)
        };
        if de <= ds {
            return false;
        }
        let old = self.buffer.slice(ds..de).to_string();
        match self.buffer.replace(ds..de, "") {
            Ok(_) => {
                self.io.append_wal(ds, old.len(), "");
                self.undo.record(ds, &old, "");
                self.cursor = ds.min(self.buffer.len_bytes());
                self.anchor = None;
                self.dirty = true;
                true
            }
            Err(e) => {
                self.save_error = Some(format!("删除行失败：{e}"));
                false
            }
        }
    }

    /// F-04：整理当前文档的中文排版。返回 `Some(改动处数)`；只读/锁定返回 `None`。
    pub fn normalize_cjk(&mut self) -> Option<usize> {
        if !self.editable() {
            return None;
        }
        let len = self.buffer.len_bytes();
        let old = self.buffer.slice(0..len).to_string();
        let (new, changes) = crate::cjkfmt::normalize(&old);
        if changes == 0 || new == old {
            return Some(0);
        }
        match self.buffer.replace(0..len, &new) {
            Ok(_) => {
                self.io.append_wal(0, len, &new);
                self.undo.record(0, &old, &new);
                self.cursor = self.cursor.min(self.buffer.len_bytes());
                self.anchor = None;
                self.dirty = true;
                Some(changes)
            }
            Err(e) => {
                self.save_error = Some(format!("排版整理失败：{e}"));
                None
            }
        }
    }

    /// 撤销/重做之后重新判定脏标记：**退回和磁盘一致的状态时脏点要消失**（UI-15）。
    ///
    /// 以前 `dirty` 只在保存时清，撤销回原文也一直显示「未保存」，用户会以为还得再存一次。
    fn refresh_dirty(&mut self) {
        let text = self.buffer.slice(0..self.buffer.len_bytes());
        let h = orditex_store::fnv1a64(text.as_bytes());
        self.dirty = h != self.disk_hash;
    }

    pub fn undo(&mut self) {
        if !self.editable() {
            return;
        }
        if let Ok(Some(applied)) = self.undo.undo_with_edit(&mut self.buffer) {
            // 撤销也是一次真实的状态变更：把逆补丁写进 WAL，否则崩溃/重开会复活已撤销的文字。
            self.io.append_wal(applied.byte, applied.removed_len, &applied.text);
            self.cursor = applied.byte.min(self.buffer.len_bytes());
            self.anchor = None;
            self.dirty = true;
            self.refresh_dirty();
        }
    }

    pub fn redo(&mut self) {
        if !self.editable() {
            return;
        }
        if let Ok(Some(applied)) = self.undo.redo_with_edit(&mut self.buffer) {
            self.io.append_wal(applied.byte, applied.removed_len, &applied.text);
            self.cursor = applied.byte.min(self.buffer.len_bytes());
            self.anchor = None;
            self.dirty = true;
            self.refresh_dirty();
        }
    }

    pub fn move_cursor(&mut self, dir: i32, extend: bool) {
        let target = if dir < 0 {
            self.cursor - self.prev_char_len(self.cursor)
        } else {
            self.cursor + self.next_char_len(self.cursor)
        };
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = target;
    }

    /// 按词移动（Ctrl+←/→，IX-07）。
    ///
    /// 规则（和双击选词同一套"词"的定义）：
    /// - 拉丁/数字：整词（`foo_bar` 算一个）
    /// - 中文：一次 2 字（双字词占绝对多数，见 `orditex_syntax::words`）
    /// - 标点/空白：先跳过，再落到词边界上（`、双击` 上按 Ctrl+→ 会落到"选"）
    pub fn move_cursor_word(&mut self, dir: i32, extend: bool) {
        fn is_cjk(c: char) -> bool {
            matches!(c as u32,
                0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FA1F)
        }
        let len = self.buffer.len_bytes();
        let at = self.cursor.min(len);
        let text = self.buffer.slice(0..len).to_string();
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let is_word = |c: char| c.is_alphanumeric() || c == '_' || is_cjk(c);
        let mut idx = chars.partition_point(|(o, _)| *o < at);
        let target = if dir < 0 {
            while idx > 0 && !is_word(chars[idx - 1].1) {
                idx -= 1;
            }
            let mut n = 0usize;
            while idx > 0 && is_word(chars[idx - 1].1) {
                let c = chars[idx - 1].1;
                idx -= 1;
                n += 1;
                if is_cjk(c) && n >= 2 {
                    break;
                }
            }
            chars.get(idx).map(|(o, _)| *o).unwrap_or(0)
        } else {
            while idx < chars.len() && !is_word(chars[idx].1) {
                idx += 1;
            }
            let mut n = 0usize;
            while idx < chars.len() && is_word(chars[idx].1) {
                let c = chars[idx].1;
                idx += 1;
                n += 1;
                if is_cjk(c) && n >= 2 {
                    break;
                }
            }
            chars.get(idx).map(|(o, _)| *o).unwrap_or(len)
        };
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = target.min(len);
    }
    pub fn selection(&self) -> Option<(usize, usize)> {
        let a = self.anchor?;
        if a == self.cursor {
            None
        } else if a < self.cursor {
            Some((a, self.cursor))
        } else {
            Some((self.cursor, a))
        }
    }
}

/// 选区里已经**正好**被 `mark` 包着 → 脱掉一层（点第二次 = 取消格式）。
///
/// `***x***` 这种歧义（`*` 与 `**` 共用字符）不拆：宁可再叠一层，也不要把粗体降级成斜体。
fn strip_wrapping(inner: &str, mark: &str) -> Option<String> {
    let m = mark.len();
    if m == 0 || inner.len() < 2 * m {
        return None;
    }
    if !inner.starts_with(mark) || !inner.ends_with(mark) {
        return None;
    }
    let c = mark.chars().next()?;
    let after_head = inner[m..].chars().next();
    let before_tail = inner[..inner.len() - m].chars().next_back();
    if after_head == Some(c) || before_tail == Some(c) {
        return None;
    }
    Some(inner[m..inner.len() - m].to_string())
}

fn prev_boundary(s: &str, at: usize) -> usize {
    if at == 0 {
        return 0;
    }
    let mut i = at - 1;
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn next_boundary(s: &str, at: usize) -> usize {
    let len = s.len();
    if at >= len {
        return len;
    }
    let mut i = at + 1;
    while i < len && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// 打开体积闸门（PF-02）：>200MB 只读、>2GB 拒绝。
///
/// 以前这两条只写在**启动参数**那条路上，`open_file_at`（文件→打开 / 双击 / 最近列表）
/// 完全没有闸门 —— 300MB 的 md 照样整篇载入、可读可写。
pub enum SizeGate {
    Ok,
    /// 超过 200MB：能看能搜，但不允许改
    ReadOnly(String),
    /// 超过 2GB：直接拒绝（防止把内存吃光）
    Refuse(String),
}

pub fn size_gate(path: &std::path::Path, zh: bool) -> SizeGate {
    let Ok(m) = std::fs::metadata(path) else {
        return SizeGate::Ok;
    };
    let size = m.len();
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    if size > 2 << 30 {
        return SizeGate::Refuse(if zh {
            format!("《{name}》有 {:.1} GB，超过 2 GB 上限，不打开（防止把内存吃光）", size as f64 / (1u64 << 30) as f64)
        } else {
            format!("File is {:.1} GB, over the 2 GB limit", size as f64 / (1u64 << 30) as f64)
        });
    }
    if size > 200 << 20 {
        return SizeGate::ReadOnly(if zh {
            format!("《{name}》超过 200 MB，以只读方式打开")
        } else {
            format!("{name} is over 200 MB, opened read-only")
        });
    }
    SizeGate::Ok
}

/// S01：位置参数/已有实例转发路径在进入文档加载前的分类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathArgKind {
    /// 已存在且能由既有安全路径打开的工程根（有有效 project.json）。
    ProjectRoot,
    /// 有 project.json 但读取/解析失败的工程目录：走既有失败路径，不新建、不修复。
    BrokenProject,
    /// 可读的现有普通文件（不含 .orditex 元数据路径）。
    File,
    /// 普通目录、工程子目录、名为 *.md 的文件夹：不是文稿，也不自动建工程。
    Directory,
    /// 路径含 .orditex 元数据分量：不算文稿或工程根。
    Metadata,
    /// 不存在、不可读或不是普通文件/目录。
    Unavailable,
}

/// 判断两个路径是否指向同一对象（存在时 canonicalize；Windows 大小写不敏感）。
fn same_path_for_args(a: &std::path::Path, b: &std::path::Path) -> bool {
    let key = |p: &std::path::Path| {
        let c = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        c.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase()
    };
    key(a) == key(b)
}

/// S01：分类一个位置参数/转发路径；只读元数据/清单/可读性，不做加载、锁、WAL、会话、最近列表写入。
pub fn classify_path_arg(path: &std::path::Path) -> PathArgKind {
    if has_orditex_metadata_component(path) {
        return PathArgKind::Metadata;
    }
    let Ok(meta) = std::fs::metadata(path) else { return PathArgKind::Unavailable; };
    if meta.is_dir() {
        let manifest = orditex_store::project::manifest_path(path);
        if manifest.exists() {
            return if orditex_store::Project::open(path).is_ok() { PathArgKind::ProjectRoot } else { PathArgKind::BrokenProject };
        }
        return PathArgKind::Directory;
    }
    if !meta.is_file() || std::fs::File::open(path).is_err() {
        return PathArgKind::Unavailable;
    }
    PathArgKind::File
}

/// 一次冷启动路径请求处理的结果（供测试与 new 决定是否套用欢迎/最近工程启动模式）。
#[derive(Clone, Debug, Default)]
pub struct StartupPathOutcome {
    pub opened: usize,
    pub explicit_start: bool,
    pub deferred: Vec<std::path::PathBuf>,
    pub last_valid_file: Option<std::path::PathBuf>,
}

/// 段落级标记的种类（UI-32/33）：编号要按行递增，标记要**替换**不要叠加。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineMark {
    Quote,
    Bullet,
    /// 有序列表：第一行用起始号（已有编号就接着数），后面依次 +1
    Ordered,
    Heading(u8),
}

/// F-11：正在拖右下角把手的图片
#[derive(Debug, Clone)]
pub struct ImageResize {
    pub src: String,
    pub start_x: f32,
    pub start_w: f32,
    pub cur_w: f32,
}

// ============================================================ docs/44 I1：键盘主人与模态层栈

/// 键盘主人（docs/44 J1「一个主人」）：任何时刻键盘输入只属于一个目标。
///
/// - [`KeyOwner::Editor`]：正文编辑器（含欢迎页）拥有键入与全部编辑快捷键；
/// - [`KeyOwner::Layer`]：某个浮层/面板/对话框/确认框在最上层，键入与编辑快捷键都不得落到正文。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyOwner {
    Editor,
    Layer(ModalLayer),
}

impl KeyOwner {
    /// 当前最上层是哪一层（编辑器返回 `None`）。
    pub fn layer(self) -> Option<ModalLayer> {
        match self {
            KeyOwner::Editor => None,
            KeyOwner::Layer(l) => Some(l),
        }
    }
    pub fn is_editor(self) -> bool {
        self == KeyOwner::Editor
    }
}

/// 所有会抢键盘的表面，**声明顺序即优先级（从低到高）**：同一时刻开了多层时，
/// 最靠后的那一层是唯一的键盘主人，Esc 也只交给它。
///
/// 顺序大致对应绘制层序（后画的在上），再加两条安全规则：
/// 确认类（[`ModalLayer::ConflictConfirm`] / [`ModalLayer::ReplaceAllConfirm`] /
/// [`ModalLayer::CloseConfirm`]）永远压在普通面板与命令面板之上——确认框开着时，
/// Esc 只能回应确认框，绝不会顺手关掉下面的东西；
/// 命令面板（[`ModalLayer::Palette`]）压在普通面板之上。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ModalLayer {
    /// 「关于 orditex」
    About,
    /// 侧栏内联重命名输入框（家具里的文本字段，激活时独占键入）
    SidebarRename,
    /// 浮动查找 / 替换条（非模态，但键入归它）
    Findbar,
    /// 首选项
    Prefs,
    /// 快捷键一览
    Shortcuts,
    /// 崩溃日志
    Crash,
    /// 导入降级报告
    ImportReport,
    /// 版本历史（较老浮层）
    History,
    /// P3b：回收站 L1 家具上的临时键盘归属（两段式确认态 / 键盘焦点停在回收站控件时；展开本身不是模态）
    Trash,
    /// 检查器（较老浮层）
    Inspector,
    /// 快照时间轴浮层
    Timeline,
    /// 合集连续预览（较老浮层）
    Collection,
    /// 卡片与大纲
    Corkboard,
    /// 人物与设定（提及表）
    Mentions,
    /// 项目内替换（全库替换）
    Replace,
    /// 写作统计
    Stats,
    /// F-28：工程体检 / 备份 / 导入（L3 浮层）
    Health,
    /// 工程内跨文件查找
    ProjectSearch,
    /// 命令面板
    Palette,
    /// L4 自绘「新建工程」对话框（名称/位置/校验/创建；不调用原生文件夹选择器）
    NewProject,
    /// 检查更新浮层
    CheckUpdate,
    /// 磁盘冲突三选一（保存时发现文件被外部改过）：必须明确选择，Esc 不关
    ConflictConfirm,
    /// 「全部替换」确认：Esc = 取消（停留在查找条）
    ReplaceAllConfirm,
    /// 关闭未保存三选一（保存 / 不保存）：Esc = 取消关闭，不动文档
    CloseConfirm,
    /// 生产危险确认：清空用户数据并退出；Esc/取消/× 零删除
    ClearData,
}

impl ModalLayer {
    /// 从低到高的全部层（与声明顺序一致；诊断与回归用）。
    pub const ORDER: [ModalLayer; 24] = [
        ModalLayer::About,
        ModalLayer::SidebarRename,
        ModalLayer::Findbar,
        ModalLayer::Prefs,
        ModalLayer::Shortcuts,
        ModalLayer::Crash,
        ModalLayer::ImportReport,
        ModalLayer::History,
        ModalLayer::Trash,
        ModalLayer::Inspector,
        ModalLayer::Timeline,
        ModalLayer::Collection,
        ModalLayer::Corkboard,
        ModalLayer::Replace,
        ModalLayer::Stats,
        ModalLayer::Health,
        ModalLayer::ProjectSearch,
        ModalLayer::Palette,
        ModalLayer::NewProject,
        ModalLayer::CheckUpdate,
        ModalLayer::ConflictConfirm,
        ModalLayer::ReplaceAllConfirm,
        ModalLayer::CloseConfirm,
        ModalLayer::ClearData,
    ];

    /// 这一层是否让编辑器失去键盘（当前所有层都如此；独立成方法便于以后放非模态家具）。
    pub fn blocks_editor(self) -> bool {
        true
    }

    /// Esc 是否由本层关闭（或取消本层的确认）。`ConflictConfirm` 例外：磁盘冲突必须明确三选一。
    /// 输入法组合期间（`ime_preedit` 非空）所有层都不响应 Esc——由各层处理器统一判断。
    pub fn dismissible_on_esc(self) -> bool {
        !matches!(self, ModalLayer::ConflictConfirm)
    }
}

/// 文件模式普通删除的一次性撤销缓冲：原路径 + 原文件全部字节（纯内存，不创建任何回收站目录）。
#[derive(Debug, Clone)]
pub struct DeletedFileUndo {
    pub path: std::path::PathBuf,
    pub bytes: Vec<u8>,
}

/// 打开普通文档时的落点：当前标签 / 另起工程主窗口 / 另起文件模式主窗口。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenRoute {
    CurrentTab,
    NewProjectWindow(std::path::PathBuf),
    NewFileWindow,
}

/// 进入全屏前的可恢复窗口几何（逻辑点）。从全屏标题栏拖动退出时先恢复成可移动小窗，再 StartDrag。
#[derive(Debug, Clone, PartialEq)]
pub struct FullscreenRestore {
    pub inner_size: egui::Vec2,
    pub outer_pos: Option<egui::Pos2>,
}

/// 纯逻辑：由进入全屏前视口几何生成恢复快照。正常窗口优先原 inner size/outer position；最大化或缺失时用合理小窗默认 1180×760。
pub fn fullscreen_restore_from(inner: Option<egui::Rect>, outer: Option<egui::Rect>, maximized: bool) -> FullscreenRestore {
    let fallback = egui::vec2(1180.0, 760.0);
    let valid = |r: &egui::Rect| r.width().is_finite() && r.height().is_finite() && r.width() >= 420.0 && r.height() >= 300.0 && r.width() <= 2400.0 && r.height() <= 1600.0;
    let inner_size = match inner {
        Some(r) if !maximized && valid(&r) => r.size(),
        _ => fallback,
    };
    let outer_pos = outer.map(|r| r.min);
    FullscreenRestore { inner_size, outer_pos }
}

/// 纯逻辑：全屏标题栏按下拖动时的恢复命令序列（不含 StartDrag；StartDrag 留到窗口已退出全屏的下一帧，由 pending 状态发一次）。
pub fn fullscreen_drag_restore_plan(restore: Option<&FullscreenRestore>) -> Vec<egui::ViewportCommand> {
    let fallback = FullscreenRestore { inner_size: egui::vec2(1180.0, 760.0), outer_pos: None };
    let r = restore.unwrap_or(&fallback);
    let mut cmds = vec![
        egui::ViewportCommand::Fullscreen(false),
        egui::ViewportCommand::Maximized(false),
        egui::ViewportCommand::InnerSize(r.inner_size),
    ];
    if let Some(pos) = r.outer_pos {
        cmds.push(egui::ViewportCommand::OuterPosition(pos));
    }
    cmds
}

/// 路径中是否有名为 `.orditex` 的元数据目录分量（大小写不敏感）。这样的目录/其中路径永远不能当工程根或新工程目标。
pub fn has_orditex_metadata_component(path: &std::path::Path) -> bool {
    path.components().any(|c| matches!(c, std::path::Component::Normal(os) if os.to_string_lossy().eq_ignore_ascii_case(".orditex")))
}

/// 新建工程原生 Save 返回值规范化：未以 `.orditex`（忽略大小写）结尾则补上；已带后缀保持原样。
pub fn normalize_new_project_target(selected: &std::path::Path) -> std::path::PathBuf {
    let raw = selected.to_string_lossy();
    if raw.to_ascii_lowercase().ends_with(".orditex") { selected.to_path_buf() } else { let mut os = selected.as_os_str().to_os_string(); os.push(".orditex"); std::path::PathBuf::from(os) }
}

/// 目录式工程包装名去掉结尾 `.orditex`；不是该后缀则原样。
pub fn project_title_from_folder(dir: &std::path::Path) -> String {
    let name = dir.file_name().map(|s| s.to_string_lossy().trim().to_string()).unwrap_or_default();
    let suffix = ".orditex";
    if name.len() > suffix.len() && name[name.len() - suffix.len()..].eq_ignore_ascii_case(suffix) { name[..name.len() - suffix.len()].trim().to_string() } else { name }
}

/// 从目标路径的祖先（不含目标自身；目标自身存在由 exists/manifest 守卫处理）往上找任一含 `.orditex/project.json` 的工程根。
pub fn enclosing_project_root_for_target(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut cur = path.parent()?;
    loop {
        if cur.join(".orditex").join("project.json").is_file() { return Some(cur.to_path_buf()); }
        cur = cur.parent()?;
    }
}

pub struct OrditexApp {
    pub lang: Lang,
    pub docs: Vec<Document>,
    pub active: usize,
    pub sidebar_open: bool,
    pub sidebar_w: f32,
    pub palette_open: bool,
    pub palette_query: String,
    pub palette_index: usize,
    pub render_mode: orditex_syntax::RenderMode,
    pub zoom: f32,
    pub status_right: String,
    /// F-31：欢迎页的状态（模板样张的热区 / 滚动偏移 / 可视区）。不在欢迎页时是默认值。
    pub welcome: crate::ui::welcome::WelcomeState,
    pub maximized: bool,
    pub spawned_mode_windows: Vec<(Option<std::path::PathBuf>, std::path::PathBuf)>,
    pub spawn_mode_windows_enabled: bool,
    /// 菜单刚打开的时刻：用来忽略"打开它的那一次点击"，否则点开就被自己的 click 关掉
    pub menu_opened_at: f64,
    /// 编辑区右键菜单的位置（`Some` = 菜单开着）
    pub editor_menu: Option<egui::Pos2>,
    /// 单行格式工具栏是否显示（视图菜单可开关）
    pub toolbar_open: bool,
    /// 编辑区行号槽是否显示（视图菜单可关）
    pub line_numbers: bool,
    /// 「视图 → 页边轮廓」是否开启（按文件/工程模式存 ViewPrefs）。
    pub margin_guides: bool,
    /// 当前运行时显示的四边页边距（pt，始终与实际画出的版心一致；手动拖动/滑条修改时同步到 config.page_margins）。
    pub page_margins: crate::config::PageMargins,
    /// 上一次按 `config.page_margins` 完成被动适配时的编辑区尺寸 `(w, h)`（用于检测全屏↔小窗/最大化↔还原/侧栏伸缩）。
    pub margin_pane_size: Option<[f32; 2]>,
    /// 正在拖动的页边手柄（Some 表示按住轮廓手柄拖动中）。
    pub margin_drag: Option<crate::ui::editor::MarginEdge>,
    /// 页边手柄拖动起点（指针按下点 + 按下时的四边页边距）。
    pub margin_drag_origin: Option<(egui::Pos2, crate::config::PageMargins)>,
    /// 当前悬停/激活的页边手柄（绘制高亮与光标共用）。
    pub margin_hover_edge: Option<crate::ui::editor::MarginEdge>,
    /// 上一帧编辑器版心几何与轮廓手柄热区探针（仅当 margin_guides 生效时有手柄）。
    pub last_page_layout: crate::ui::editor::PageLayout,
    pub last_margin_hit_rects: Vec<(crate::ui::editor::MarginEdge, egui::Rect)>,
    pub margin_guides_drawn: bool,
    /// 上一帧的活动标签（用来检测"切换了标签"，好同步侧栏目录）
    pub last_active: usize,
    /// 工具栏「样式」下拉是否展开
    /// 最后一次**非空**选区 `(a, b)`。
    ///
    /// 用户报"选中后点 B 无效、跨行也失效"：点击工具栏那一帧选区被别的逻辑清掉了，
    /// 于是 `wrap_selection` 拿到 None，只在光标处插了一对空 `****`。
    /// 记一份，命令执行时优先用当前选区、没有就用它。
    pub sel_memo: Option<(usize, usize)>,
    pub style_menu: bool,
    /// 菜单打开的时刻：避免"刚打开就被『点外面』关掉"（首帧 area_rect 还是 None）
    pub style_menu_at: f64,
    /// 是否处于全屏（F11 / 视图菜单）。全屏时标题栏的最大化按钮变成"退出全屏"。
    pub fullscreen: bool,
    pub font_missing: bool,
    pub last_error: Option<String>,
    pub polished: bool,
    pub last_size: (f32, f32),
    /// --debug-keys：把按键事件写进 orditex-keys.log
    pub debug_keys: bool,
    /// 当前打开的下拉菜单（0=文件 1=编辑 2=视图 3=帮助）
    pub menu_open: Option<usize>,
    /// 命令面板刚打开：下一帧把焦点给输入框（之后不再抢，否则收不到 Enter）
    pub palette_focus_pending: bool,
    /// 已设置的窗口标题（变了才发 ViewportCommand，避免每帧刷）
    pub title_cache: String,
    /// 「关于」窗口是否打开
    pub about_open: bool,
    pub update_check: crate::ui::update_check::UpdateCheckState,
    pub toc_sync_key: (u64, u64),
    /// PERF-01 诊断计数：目录实际扫描次数与复制/扫描字节（仅用于无头基线/验收，不参与业务逻辑）。
    pub toc_scan_count: u64,
    pub toc_scan_bytes: u64,
    /// 正在等待防抖重扫的 (serial, buffer.version) 与到期时刻（egui 秒）。
    pub toc_pending_key: Option<(u64, u64)>,
    pub toc_refresh_due: f64,
    /// 上一次成功做历史清理维护的 egui 时刻；清理不随每次保存同步做（默认每 60s 最多一次）。
    pub last_timeline_prune: f64,
    /// F-20：版本历史（快照）浮层开着没
    pub history_open: bool,
    /// 工程级内容寻址时间轴弹窗。
    pub timeline_open: bool,
    /// F-20：版本历史面板的缓存状态（列表 / 选中 / diff / 状态行 / 命中区）
    pub history: crate::ui::history::HistoryState,
    /// F-22：检查器（文档元数据：摘要 / 状态 / 标签 / 关键词）浮层开着没
    pub inspector_open: bool,
    /// F-22：检查器表单 / 结果行 / 热区（见 `ui::inspector`）
    pub inspector: crate::ui::inspector::InspectorState,
    /// F-29：合集连续预览（只读）浮层开着没
    pub collection_open: bool,
    /// F-29：合集连续预览的选章 / 按需载入 / 热区状态
    pub collection: crate::ui::collection::CollectionState,
    /// F-23：卡片与大纲（Corkboard / Outliner）浮层开着没
    pub board_open: bool,
    /// F-23：卡片墙 + 大纲表的缓存、选中、拖拽、虚拟化窗口与回执（见 `ui::corkboard`）
    pub board: crate::ui::corkboard::BoardState,
    /// F-23 · P3c：顶栏可见「正文 | 卡片 | 大纲」分段控件本帧热区（由 titlebar 写，用例/截图脚本读）
    pub view_switch_hits: crate::ui::corkboard::ViewSwitchHits,
    /// 批二：标签栏最左侧的侧栏展开/收起按钮本帧热区（欢迎页不画标签栏时为 NOTHING）。
    pub sidebar_toggle_hit: egui::Rect,
    /// 最新方向：文件模式普通删除后的应用内撤销一次（Ctrl+Z / 编辑菜单撤销；工程删除不登记）。
    pub deleted_file_undo: Option<DeletedFileUndo>,
    /// motion 落地：生产构造器为 true（ui 每帧按配置/系统刷新策略）；new_for_test 为 false 默认 Off。
    pub motion_runtime: bool,
    /// 仅测试/截图 harness：显式指定 Policy（Some(Gentle) 才播动画；None 时 new_for_test 一律 Off）。
    pub motion_override: Option<crate::ui::motion::Policy>,
    /// 无头测试注入：下一次原生目录对话框直接返回预设结果（Some=选中，None=取消），走与真实 rfd 同一个 poll 结果路径。
    pub native_dialog_test: Option<(crate::dialog::Kind, Option<std::path::PathBuf>)>,
    /// 生产 new()=true 才写真实 appdata（projects.json/recent-files.json/config）；new_for_test=false：内存态、不污染用户目录。
    pub persist_to_disk: bool,
    /// 最近文件（仅文件模式独立打开/保存的普通文档；上限 8，独立 recent-files.json）。
    pub recent_files: Vec<crate::recent_files::RecentFile>,
    /// 进入全屏前几何快照（拖动退出/恢复用）；普通退出即丢弃。
    pub fullscreen_restore: Option<FullscreenRestore>,
    /// 全屏标题栏拖动：已发退出/恢复命令，下一帧若仍按住则发一次 StartDrag。
    pub pending_drag_after_fullscreen: bool,
    /// 已把拖动交给 Windows 原生标题栏：本次按住期间抑制重复 StartDrag，松开即清。
    pub suppress_drag_until_release: bool,
    /// 自绘最大化按钮/双击刚发出 Maximized 命令后的短暂宽限帧：别用尚未更新的旧视口状态覆盖乐观值。
    pub maximize_cmd_grace: u8,
    /// 批 C：Snap/全屏恢复拖动确认后的纯状态机。
    pub snap_drag: crate::ui::snap_drag::SnapDrag,
    /// 标题栏 egui `drag_started()` 兜底信号，帧首泵消费一次。
    pub snap_drag_hint: bool,
    /// 标题栏本次按下的起点（视口 Id + 逻辑坐标）：跨左/右两段拖动区共享；移动超过 max_click_dist 才发 StartDrag，原地松开留给 egui 判双击。
    pub titlebar_press_origin: Option<(egui::ViewportId, egui::Pos2)>,
    /// F-27：人物与设定（提及表）浮层开着没
    pub mentions_open: bool,
    /// F-27：提及表面板状态（词表 / 输入 / 缓存索引 / 回执 / 热区，见 `ui::mentions`）
    pub mentions_ui: crate::ui::mentions::MentionsUiState,
    /// F-26：项目内替换（全库替换）浮层开着没
    pub replace_open: bool,
    /// F-26：项目内替换的查询 / 预览 / 勾选 / 后台结果 / 报告（见 `ui::replace`）
    pub replace_ui: crate::ui::replace::ReplaceUiState,
    /// F-25：写作统计浮层开着没（视图菜单 / 命令面板 / 用例都设它）
    pub stats_open: bool,
    /// F-25：写作统计面板的表单 / 逐章表 / 回执 / 热区（见 `ui::stats`）
    pub stats_ui: crate::ui::stats::StatsUiState,
    /// F-25：统计的运行时状态（`.orditex/stats.json` 的 StatsStore、节流、注入日期、键盘暂存）
    pub stats_rt: crate::ui::stats::StatsRuntime,
    /// F-28：工程体检 / 备份 / 导入浮层开着没（视图菜单 / 命令面板 / Ctrl+Shift+E / 用例都走它）
    pub health_open: bool,
    /// F-28：工程体检 / 备份 / 导入面板的全部状态（报告 / 修复回执 / 备份与导入结果 / 热区，见 ui::health）
    pub health_ui: crate::ui::health::HealthUiState,
    /// 提示条（错误必须让人看见——之前 last_error 只赋值不渲染）
    pub toasts: Vec<crate::ui::toast::Toast>,
    /// 底栏这一帧的热区与悬停状态（UI-36/37）：用例与截图脚本都读它
    pub status_hits: crate::ui::statusbar::StatusHits,
    /// 标签栏横向滚动偏移（标签超过 13 个就放不下了，e2e-c 57）
    pub tab_scroll: f32,
    /// 命令面板是否已"进入待选"（按过 ↓ 或已有查询串）
    pub palette_armed: bool,
    /// 查找/替换面板
    pub find_open: bool,
    pub find_replace_mode: bool,
    pub find_query: String,
    pub find_replace: String,
    pub find_case: bool,
    pub find_whole_word: bool,
    /// 命中区间（字节），升序
    pub find_hits: Vec<(usize, usize)>,
    /// 当前命中下标
    pub find_index: usize,
    /// 下一帧把焦点给查找输入框
    pub find_focus_pending: bool,
    /// 打开查找时的光标位置（Esc 关回去用）
    pub find_origin: usize,
    /// 命中数被截断（显示 "20000+"，但仍作用于全文）
    pub find_capped: bool,
    /// 上一次刷新命中的时刻（大文档做防抖）
    pub find_last_refresh: f64,
    /// 期间发生过替换（此时 Esc 不回原位，否则光标会落进被改写的区域）
    pub find_replaced: bool,
    /// 待确认的"全部替换"（命中数太大时先问一句）
    pub find_confirm_all: bool,
    /// 正则模式（查找与替换共用同一个开关）
    pub find_regex: bool,
    /// 正则语法错误。**不弹 toast**，就写在查找面板里——边打字边改，弹窗会一直糊屏
    pub find_error: Option<String>,
    /// 正则模式编译好的表达式：替换时要靠它展开 `$1`
    pub find_compiled: Option<regex::Regex>,
    /// 项目级搜索（Ctrl+Shift+F）：面板开着没
    pub project_open: bool,
    /// Menu/palette opening click must not immediately count as an outside click for project search:
    /// dispatch sets this and the next frame (before drawing) actually opens the panel.
    pub pending_project_search_open: bool,
    pub pending_find_mode: Option<bool>,
    pub project_query: String,
    pub project_regex: bool,
    pub project_case: bool,
    /// 搜索结果的平铺列表（按文件路径、再按偏移排序）
    pub project_results: Vec<crate::ui::project_search::Hit>,
    pub project_index: usize,
    /// 这一轮扫了几个文件、结果有没有被截断
    pub project_files: usize,
    pub project_truncated: bool,
    pub project_error: Option<String>,
    pub project_focus_pending: bool,
    /// 上一次项目搜索的时刻（打字防抖：0.35 秒静下来才扫盘）
    pub project_last_search: f64,
    /// 后台项目搜索的接收端：UI 线程不再自己扫盘（PF-07），每帧来收一次结果
    pub project_pending: Option<
        std::sync::mpsc::Receiver<Result<crate::ui::project_search::Outcome, String>>,
    >,
    /// 后台搜索还在跑（摘要行显示「搜索中…」，并且要持续请求重绘）
    pub project_searching: bool,
    /// 最近打开过的工程（欢迎页直接用，省一次读盘）
    pub recent: Vec<crate::session::RecentProject>,
    /// 上次写 GUI 状态文件的时刻（节流 1 秒）与上次写的内容（内容没变就不落盘）
    pub status_saved_at: f64,
    pub status_last: String,
    /// IME 日志用：上一次上报的光标位置
    pub ime_log_last: String,
    /// 是否已经发过 IMEAllowed(true)
    pub ime_allowed_sent: bool,
    /// 上报过多少次 IME 矩形（日志用）
    pub ime_report_frames: u64,
    /// 全局配置（字号/会话恢复三态/自动保存）
    pub config: crate::config::Config,
    /// 首选项窗口开着没
    pub prefs_open: bool,
    /// 快捷键一览开着没
    pub shortcuts_open: bool,
    /// 崩溃日志窗口开着没
    pub crash_open: bool,
    /// 崩溃日志内容（路径, 正文）
    pub crash_info: Option<(String, String)>,
    /// 导入降级报告（标题、一行摘要、详情）
    pub import_report: Option<(String, String, String)>,
    /// 拼写检查器（词表加载失败就是空的，不会把满屏标红）
    pub spell: orditex_spell::SpellChecker,
    /// 拼写检查开着没（默认开，写作软件的预期）
    pub spell_on: bool,
    /// 上次检查时的（长度, 文档版本），避免每次重算
    pub spell_stamp: (usize, u64),
    /// 会话恢复开关（hot exit，由 config 派生）
    pub hot_exit: bool,
    /// Per-project main-window geometry: saved with the project workspace when the preference is
    /// "save session and window layout"; restored when that project is opened again.
    pub win_geom_owner: Option<std::path::PathBuf>,
    /// True once the current main-window geometry belongs to file mode (no active project).
    pub win_geom_file_ready: bool,
    pub last_normal_geom: Option<[f32; 4]>,
    pub last_win_maximized: bool,
    pub pending_win_geom: Option<([f32; 4], bool)>,
    pub geom_apply_wait: u8,
    /// GUI-M01：一次经用户明确批准的退出令牌。仅保存/不保存/保存队列完成等获准路径可置真；
    /// 每个原生 close_requested 在仍有未保存稿且无令牌时都必须 CancelClose。
    pub close_approved_for_quit: bool,
    /// 清空用户数据危险确认是否打开（只清运行时标记；确认前绝不删除）。
    pub clear_confirm_open: bool,
    pub clear_error: Option<String>,
    pub clear_failed: Vec<std::path::PathBuf>,
    /// 清空用户数据的安全执行计划：首次确认冻结目标，失败后只重试 pending 原目标；成功/明确取消才释放。
    pub clear_plan: Option<crate::ui::clear_data::ClearPlan>,
    pub sidebar_nav_swap: Option<crate::sidebar::view::SidebarNavSwap>,
    pub clear_partial: bool,
    pub clear_done_quit: bool,
    pub exit_on_clear: bool,
    pub clear_writes_disabled: bool,
    pub clear_exe_dir_override: Option<std::path::PathBuf>,
    /// 上次写会话的时刻（节流用，Zed 是 100ms，我们 2s 足够）
    pub session_saved_at: f64,
    /// 待弹出的原生对话框（`run_command` 里拿不到 ctx，先记下来，`ui()` 统一弹）
    pub pending_dialog: Option<crate::dialog::Kind>,
    /// L4 自绘「新建工程」对话框状态（默认名未命名工程.orditex / 默认位置真实文档目录 / 可改名改路径）。
    pub new_project_dlg: crate::ui::new_project::NewProjectState,
    /// 批 C：原生选父目录后遇到默认/候选同名占用的 L4 确认状态；None=无待确认。
    pub new_project_confirm: Option<crate::ui::new_project::NewProjectConfirm>,
    /// 关闭确认：`Some(..)` 时 UI 上有一张"要不要保存"的窗
    pub close_confirm: Option<CloseIntent>,
    /// 这次确认涉及哪些标签（关闭延后到用户答完）
    pub close_victims: Vec<usize>,
    /// 选"保存"时按顺序处理：有路径的直接存，没路径的弹"另存为"，队列空才真正关闭
    pub save_queue: Vec<usize>,
    /// 正在等"另存为"对话框的那个标签
    pub awaiting_save: Option<usize>,
    /// 用户已经点了"保存"：等队列跑完要执行的关闭动作（关标签 / 关窗口）
    pub pending_intent: Option<CloseIntent>,
    /// 命令面板刚打开（用于跳过"打开它的那一次点击"的关外判定）
    pub palette_just_opened: bool,
    /// 面板打开的时刻：0.2 秒内都不做"点外面关掉"（egui 一帧可能跑多趟，
    /// 单靠一个 bool 会在第二趟被清掉）
    pub palette_opened_time: f64,
    /// I1：本帧被收起、只交给最上层键盘主人的键盘事件（见 `key_frame_begin`）。
    pub key_stash: Option<(ModalLayer, Vec<egui::Event>)>,
    /// `key_stash` 所属的视口（主视口）：拆出去的视口各有自己的事件队列，不共用暂存。
    pub key_viewport: egui::ViewportId,
    /// 上一帧结算时的键盘主人：从某层回到编辑器那一帧负责清掉层里残留的 egui 焦点。
    pub last_key_owner: KeyOwner,
    /// 连击计数（自己数，不依赖 egui 的 double_clicked——它要求"同一个 widget"，
    /// 而编辑区是自绘的，没有 widget 响应）
    pub click_seq: u8,
    /// 上一次按下的时刻与位置
    pub click_at: f64,
    pub click_pos: egui::Pos2,
    /// IME 预编辑串（拼音还没上屏那一段）
    pub ime_preedit: String,
    /// 备用来源：egui 事件里的 `ImeEvent::Preedit`（winit 的 WM_IME_COMPOSITION 转来的）。
    /// 我们自己的 imm32 轮询读不到串时（TSF 输入法），这条路可能读得到。
    pub ime_preedit_egui: String,
    /// winit/egui 侧的组合态：`ImeEvent::Enabled`/`Preedit` 置真，`Commit`/`Disabled` 置假。
    /// 搜狗等 TSF 输入法读不到 preedit 字符串，但 winit 仍收到 `WM_IME_START/ENDCOMPOSITION`；
    /// 有了这个状态，组合期间 Backspace/Delete/Enter/方向键才能统一归输入法（2026-12-15 实机反馈）。
    pub ime_active_egui: bool,
    /// 提交帧的「回车吞掉」守卫截止时刻（ui 秒）：`ImeEvent::Commit` 后极短窗口内，
    /// 同一次物理回车带出来的 `Key::Enter` 不得再在正文里插换行；被消费一次 / 超时 / 其它键即失效。
    pub ime_commit_until: f64,
    /// 上一帧结束时是否在组合态（IMM/egui/winit/OS 消息任一）：用来识别「本帧组合刚结束」。
    pub ime_was_composing: bool,
    /// 组合结束后的「吞掉首个 Backspace」守卫截止时刻（ui 秒）：连续退格删拼音删到最后一个时，
    /// 同帧/紧邻一帧带出来的 Key::Backspace 不得再删正文里的上一个字符；一次性、短窗口。
    pub ime_backspace_until: f64,
    /// 已经处理过的 OS 级组合结束序号（`ime::os_end_seq`）：同帧内极短组合也能武装守卫。
    pub ime_os_end_seen: u64,
    /// 第三轮：本帧从 `ime::take_ime_consumed_keys()` 取到的「输入法以 VK_PROCESSKEY 接管」的按键队列。
    /// `app.ui()` 每帧开头刷新；编辑器按同一顺序对账，把这些按键当输入法已处理、不当编辑命令。
    pub ime_consumed_frame: std::collections::VecDeque<u32>,
    /// 光标矩形（屏幕坐标）。每帧都要上报给输入法，否则组合会被打断
    pub ime_caret: Option<egui::Rect>,
    /// 切换显示档位前的滚动锚点（首行字节，用于切完还原）
    pub scroll_anchor: Option<usize>,
    /// 软换行开关
    pub wrap: bool,
    /// 打字机模式：光标行垂直居中（F-01，2026-12-15）
    pub typewriter: bool,
    /// 专注模式：非当前段落降明度（F-02）
    pub focus_mode: bool,
    /// 上一帧编辑区的矩形（用例 / 打字机居中自检用；和 theme 常量不一定对得上）
    pub last_editor_rect: egui::Rect,
    /// F-10..F-13 图片：纹理 LRU 缓存（每 app 一份）
    pub image_cache: crate::ui::imageblock::ImageCache,
    /// 图片显示宽度覆盖（key = md 里的 src 原文；工程模式存 `.orditex/images.json`）
    pub image_widths: std::collections::HashMap<String, f32>,
    /// `image_widths` 是按哪个工程根读的（切换工程时重读）
    pub image_widths_root: Option<std::path::PathBuf>,
    /// 宽度覆盖 / 布局变化时 +1（进换行缓存 key，保证图片高度跟着重算）
    pub image_epoch: u64,
    /// 正在拖拽调宽的图片
    pub image_resize: Option<ImageResize>,
    /// F-15 第二半：缺图占位块被点了「重新选择」——(逻辑行号 0 起, 当时行里的 src 原文)。
    /// editor 只写这里；`ui()` 在**下一帧开头**把它转成 `pending_dialog` 的 `ReselectImage`。
    pub image_reselect_request: Option<(usize, String)>,
    /// F-24 · P3b：左栏 Binder 的回收站文件夹节点是否**展开**（`open_trash` 会调出侧栏并展开它；
    /// 它已是 L1 家具，不再作为居中模态浮层进 modal_stack；只有确认态/控件持有键盘焦点时才暂收键盘）
    pub trash_open: bool,
    /// F-24：回收站条目缓存（`None` = 下次画左栏节点时从磁盘重读）
    pub trash_entries: Option<Vec<orditex_store::TrashEntry>>,
    /// F-24：回收站里正在等第二次确认的动作（永久删除一条 / 清空回收站）；只有此时才由 Trash 层暂收键盘
    pub trash_confirm: Option<crate::ui::trash::TrashConfirm>,
    /// F-24：回收站节点里就地显示的错误（同时进 `last_error` → 全局错误提示，不自动消失）
    pub trash_error: Option<String>,
    /// F-24：恢复时撞到同名文件的条目 id（节点据此把「恢复」换成「换个名字恢复」）
    pub trash_conflict: Option<String>,
    /// P3b：最近一次恢复/换名/删除/清空的页内回执（与 toast 同一句话；下次动作/编辑或重开时替换，不自动消失）
    pub trash_notice: Option<String>,
    /// F-24：回收站节点本帧的按钮热区（用例 / 截图脚本用）
    pub trash_hits: crate::ui::trash::TrashHits,
    /// 本帧的 egui 时间（`ui()` 开头更新）：拿不到 ctx 的 App 层动作（回收站恢复等）用它给信息提示计时
    pub ui_now: f64,
    /// 刚在 handle_shortcuts 里用剪贴板位图插入了图片：本帧的文本 Paste 事件要吞掉
    pub paste_image_consumed: bool,
    /// F-10：上一帧系统按键 V 是否按下（边沿检测，防长按连插）
    pub clip_v_down: bool,
    /// 打字机上次居中时的状态 (活动标签, 光标字节, 文档版本, 视口高度 x100)：
    /// 只有变了才重新居中，用户手滚时不被每帧拽回
    pub typewriter_seen: Option<(usize, usize, u64, i32)>,
    /// 正在拖边 resize：(按下点, 按下时的窗口尺寸)
    pub resize_from: Option<(egui::Pos2, egui::Vec2)>,
    /// 拖标题栏时记录起点，用于判断"拖到屏幕顶 = 最大化"
    /// 拆到独立窗口的文档（同进程立即视口）
    pub detached: Vec<DetachedWin>,
    /// 拆窗口的自增序号：保证 ViewportId 不会复用同一个（关掉再拆要能重开）
    pub detach_seq: u64,
    /// 刚被拖出去的窗口：`(视口, 抓点相对窗口左上角的偏移, 松手时指针的屏幕坐标)`。
    /// 只用来在创建那一帧把窗口摆到光标底下（见 `draw_detached_windows`）。
    pub drag_out: Option<(egui::ViewportId, egui::Vec2, egui::Pos2)>,
    /// 已经补过 DWM 圆角/描边的子窗口（只补一次，运行中反复改样式会缩窗口）
    pub polished_children: Vec<egui::ViewportId>,
    /// 主窗口的 hwnd（启动时 `win::polish` 认下来就记住，0 = 还没认到）。
    ///
    /// 为什么必须记住：拆出去的窗口标题也是 `<文档> — orditex`，运行中按标题现查会把
    /// 刚拆出去的那个认成主窗口，于是**真正要补圆角的窗口被排除掉**（UI-26）。
    pub main_hwnd: isize,
    /// 已经认领到原生窗口的子视口：(视口, hwnd)。圆角按 hwnd 补，不按标题猜。
    pub child_hwnd: Vec<(egui::ViewportId, isize)>,
    /// 等待在主线程真正启动的另存为请求（已经捕获发起文档的稳定身份）。
    pub pending_save: Option<SaveRequest>,
    /// 已启动、等待后台对话框返回的那一个保存请求；票据必须与返回结果相等。
    pub inflight_save: Option<InflightSave>,
    /// 下一帧要把哪个子窗口提到前台（外部双击文件、重复打开同一个文件时用）
    pub pending_focus: Option<egui::ViewportId>,
    /// 上次自动保存的时刻（秒，egui 时钟）。`config.autosave_secs > 0` 才用。
    pub last_autosave: f64,
    /// 上次拆出去窗口的几何 `[x, y, w, h]`（点）。甩新窗口时按它摆回原处。
    pub detached_geom: Option<[f32; 4]>,
    /// 编辑区上帧算出的"首个可见行号"（0 基）：切档还原要用它，不能用 scroll/行高 反推
    pub visible_first_line: Option<usize>,
    /// 新拆出去的窗口还要强制重绘几帧。
    ///
    /// 为什么不是"重绘一次"：拖标签甩窗口时，文档是在**主窗口绘制过程中**才挂进
    /// `detached` 的，子窗口的**首帧**往往还是旧内容（真机上表现为"新窗口里是欢迎页"，
    /// 而 `--detach=0` 启动的窗口一切正常）。给几帧把正确的画面画上去。
    pub child_boot: Vec<(egui::ViewportId, u8)>,
    /// 拆出去的窗口**这一帧**的外框（屏幕坐标，点）。只在 `show_viewport_immediate`
    /// 里取得到，所以每帧采一次缓存下来：拖动窗口边框是系统在管，egui 收不到那次拖动，
    /// "子窗口压在标签条上"只能靠外框自己算（UI-41）。
    pub child_rects: Vec<(egui::ViewportId, egui::Rect)>,
    /// 上一帧左键按着吗（边沿检测：**按下 → 松开**那一帧才收回，UI-41）
    pub drag_back_down: bool,
    /// 这一趟按下是从"标签条外面"开始的吗。
    ///
    /// 为什么要有它：窗口已经停在标签条上时，用户点它是想**用它**（点正文、点按钮），
    /// 不是想收回。只有"从外面拖进来"这一趟才允许松手收回。
    pub drag_back_armed: bool,
    /// 有子窗口压在标签条上时，它的外框（**主窗口客户区坐标**）。
    /// `ui/tabs.rs` 拿它画"松手会收回"的高亮（UI-41）。
    pub drag_back_rect: Option<egui::Rect>,
    /// 关主窗时从拆窗收回来的那些文档（按 `serial`）。关窗确认列表据此给它们加
    /// 「（拆出窗口）」标记：用户刚看着那个窗口，得知道它也在未保存清单里（UI-42）。
    pub merged_serials: Vec<u64>,
    /// 编辑区当前的行高（pt）。`record_scroll_anchor` 要用它把像素偏移换算成行号——
    /// 以前这里写死 26.0，而实际行高是 `row_h * 1.66`（15pt 字号下约 31），
    /// 于是记下来的锚点比真实位置偏下 20%，切换显示档位后正文会整体跳一下。
    pub last_line_h: f32,
    /// 行表重建次数（PF-08 的探针：没改动的文档连画多帧，这个数不该涨）
    pub lines_rebuilds: u64,
    /// 甩出来的窗口"该摆在哪"：从松手到窗口真正建出来之间要记着（IX-06）。
    pub pending_child_pos: Option<(egui::ViewportId, egui::Pos2)>,
    /// 这一帧正在画的是**拆出去的子窗口**（`WinMode::Detached`）。
    ///
    /// 有些快捷键在子窗口里语义不同：子窗口没有标签栏，Ctrl+W 该关**窗口**
    /// （文档回到标签栏），而不是把文档从 `docs` 里删掉 —— 删掉之后
    /// `draw_detached_doc` 的"画完再搬回去"就找不回文档，子窗口会永远停在
    /// 空白的 `未命名` 文档上（状态栏 `1:1 0 字 0 字符`，UI-24）。
    pub in_child: bool,
    /// 本帧工具栏**画出来**的按钮 id（IX-08 的探针）
    pub toolbar_shown: Vec<&'static str>,
    /// 关窗确认浮层里「正文最后一行」到「动作行」的间距（IX-11 的探针，单位 pt）
    pub close_confirm_gap: f32,
    /// 关窗确认浮层里有几个动作（保存 / 不保存，UI-28 的探针：取消只留 × 和 Esc）
    pub close_confirm_actions: usize,
    /// 本帧因为窗口太窄而收进「⋯」菜单的按钮 id（IX-08 的探针）
    pub toolbar_overflow: Vec<&'static str>,
    /// 行表缓存（PF-08）。挂在 app 上而不是全局：多实例并行时不会互相顶掉。
    pub(crate) lines_cache: Option<std::sync::Arc<crate::ui::editor::LinesCache>>,
    /// 编辑区上帧算出的总视觉行数（软换行 / 硬切超长行之后）。验收探针：PF-01。
    pub last_total_rows: usize,
    pub drag_start: Option<egui::Pos2>,
    /// 侧栏状态（P9）
    pub sidebar: crate::sidebar::SidebarState,
    /// 打开的工程（有 project.json 才有）
    pub project: Option<orditex_store::Project>,
    /// F-30：保存的搜索 / 收藏的 GUI 运行时（.orditex/saved-searches.json + .orditex/favorites.json）。
    pub saved_rt: crate::ui::saved::SavedRuntime,
    /// 拼接预览离开提示待执行的动作（Some 且 close_confirm == StitchLeave 时有效）。
    pub stitch_pending: Option<crate::stitch::StitchPending>,
    /// 拼接预览保存提示的按钮热区（用例/截图脚本按它点）。
    pub stitch_confirm_hits: crate::stitch::StitchConfirmHits,
    /// 连续预览 R2：上一帧实际画出的拼接分界装饰只读探针（hairline + 上下篇名几何；不是正文）。
    pub stitch_dividers: Vec<crate::stitch::StitchDividerPaint>,
    /// 光标最近一次移动/输入的时刻（秒）。用于「刚动过就先实心显示，再开始闪」
    pub caret_epoch: f64,
    /// 上一帧看到的光标位置，用来检测移动
    pub last_caret: usize,
}

/// 构建时间戳：首次使用才格式化一次
pub(crate) fn build_stamp() -> &'static str {
    use std::sync::OnceLock;
    static S: OnceLock<String> = OnceLock::new();
    S.get_or_init(|| format!("{} · {}", env!("ORDITEX_BUILD_RUSTC"), env!("ORDITEX_BUILD_TARGET"))).as_str()
}


/// 拆列表项：返回 (缩进, 标记, 标记之后的内容)
fn split_list_item(line: &str) -> Option<(String, String, String)> {
    let indent: String = line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let rest = &line[indent.len()..];
    // 无序：- * +
    for m in ["- ", "* ", "+ "] {
        if let Some(r) = rest.strip_prefix(m) {
            return Some((indent, m.to_string(), r.to_string()));
        }
    }
    // 有序：1. / 1)
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() {
        let after = &rest[digits.len()..];
        for m in [". ", ") "] {
            if let Some(r) = after.strip_prefix(m) {
                return Some((indent, format!("{digits}{m}"), r.to_string()));
            }
        }
    }
    None
}

/// 下一个标记：有序列表 +1，无序原样
fn next_marker(marker: &str) -> String {
    let digits: String = marker.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return marker.to_string();
    }
    let n: u64 = digits.parse().unwrap_or(1);
    let tail = &marker[digits.len()..];
    format!("{}{}", n + 1, tail)
}

/// 引用前缀（可以是嵌套 `> > `）
fn quote_prefix(line: &str) -> Option<String> {
    let mut prefix = String::new();
    let mut rest = line;
    loop {
        let t = rest.trim_start_matches([' ', '\t']);
        if let Some(r) = t.strip_prefix('>') {
            let r = r.strip_prefix(' ').unwrap_or(r);
            prefix.push_str("> ");
            rest = r;
        } else {
            break;
        }
    }
    if prefix.is_empty() { None } else { Some(prefix) }
}


/// 命中数上限（渲染层降级，正确性不降级——学 VS Code 的 MATCHES_LIMIT）
pub const FIND_HITS_CAP: usize = 20_000;

/// "全部替换"超过这个数量就先确认（我们是单线程 UI，一口气跑大会僵住）
pub const FIND_CONFIRM_THRESHOLD: usize = 500;

/// 在 `text` 里找 `query` 的全部命中（不重叠，按字节升序）。
///
/// `case_sensitive` 关掉时按小写比较；`whole_word` 要求两侧不是字母数字/下划线。
/// 编译查找用的正则。`whole_word` 用 `\b` 包一层（用户视角的"整个词"）。
///
/// 多行模式是必须的：写作者按行写 Markdown，`^#` 该匹配每一行的行首，
/// "只匹配全文开头"那种行为没人要。
pub fn build_find_regex(
    pattern: &str,
    case_sensitive: bool,
    whole_word: bool,
) -> Result<regex::Regex, String> {
    let pat = if whole_word { format!(r"\b(?:{pattern})\b") } else { pattern.to_string() };
    regex::RegexBuilder::new(&pat)
        .case_insensitive(!case_sensitive)
        .multi_line(true)
        // 上限 4MB：`(a{999}){999}` 这种写法会在编译期把内存吃光，宁可报错也不卡死 UI
        .size_limit(1 << 22)
        .build()
        .map_err(|e| e.to_string().lines().next().unwrap_or("正则语法有误").to_string())
}

/// 正则模式下的全部命中（字节区间，升序）。语法错误 → Err，面板里直接显示。
/// 只有正则模式才编译；返回 `Ok(None)` 表示"按字面量找"。
fn build_find_regex_opt(app: &OrditexApp) -> Result<Option<regex::Regex>, String> {
    if !app.find_regex {
        return Ok(None);
    }
    build_find_regex(&app.find_query, app.find_case, app.find_whole_word).map(Some)
}

pub fn find_all_regex(
    text: &str,
    pattern: &str,
    case_sensitive: bool,
    whole_word: bool,
) -> Result<Vec<(usize, usize)>, String> {
    let re = build_find_regex(pattern, case_sensitive, whole_word)?;
    Ok(re.find_iter(text).take(FIND_HITS_CAP + 1).map(|m| (m.start(), m.end())).collect())
}

pub fn find_all(text: &str, query: &str, case_sensitive: bool, whole_word: bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    if query.is_empty() {
        return out;
    }
    let hay = if case_sensitive { text.to_string() } else { text.to_lowercase() };
    let needle = if case_sensitive { query.to_string() } else { query.to_lowercase() };
    // 注意：小写化后字节长度可能变（土耳其 dotless i 之类），中文/ASCII 不受影响，
    // 这里用 find 循环而不是按索引映射，遇到长度不一致就退回大小写敏感匹配。
    let shifted = hay.len() != text.len();
    let src = if shifted { text } else { hay.as_str() };
    let pat = if shifted { query } else { needle.as_str() };
    let mut from = 0usize;
    while let Some(rel) = src[from..].find(pat) {
        let a = from + rel;
        let b = a + pat.len();
        let ok = if whole_word { is_word_boundary(src, a, b) } else { true };
        if ok {
            out.push((a, b));
        }
        from = (a + pat.len().max(1)).min(src.len());
        if from >= src.len() {
            break;
        }
    }
    out
}

fn is_word_boundary(text: &str, a: usize, b: usize) -> bool {
    let l = text[..a].chars().next_back().map(|c| c.is_alphanumeric() || c == '_').unwrap_or(false);
    let r = text[b..].chars().next().map(|c| c.is_alphanumeric() || c == '_').unwrap_or(false);
    !l && !r
}


/// 超过这个大小的文档不做拼写检查（每次编辑都会全文重查，大文件扛不住）
pub const SPELL_MAX_BYTES: usize = 2 << 20;

/// 目录扫描的字节上限。200MB 的日志文件不该在"打开"这个动作里被复制+扫一遍；
/// 4MB 足够装下一本书的标题，越界就停并告诉用户（`toc_truncated`）。
pub const TOC_MAX_BYTES: usize = 4 << 20;
/// 目录条目上限：再多侧栏也翻不动，前面这些已经够导航了
pub const TOC_MAX_ITEMS: usize = 4_000;

/// 有上限地扫目录：最多读前 `max_bytes`，最多收 `max_items` 条。
///
/// 返回 `(标题列表, 是否被截断)`。**不再把整个文件复制成 String** ——
/// 那是"打开 200MB 文件卡住"的真凶（一次 200MB 分配 + 全量逐行扫描）。
pub fn scan_headings_capped(
    buf: &DocBuffer,
    max_bytes: usize,
    max_items: usize,
) -> (Vec<(usize, String)>, bool) {
    let len = buf.len_bytes();
    let take = len.min(max_bytes);
    let text = buf.slice(0..take).to_string();
    let mut out = scan_headings(&text);
    let mut truncated = len > max_bytes;
    if out.len() > max_items {
        out.truncate(max_items);
        truncated = true;
    }
    (out, truncated)
}

/// 扫 Markdown 的 ATX 标题（`#`），返回 (级别, 文本)。
/// 跳过围栏代码块里的内容——里面写 `# 注释` 不是标题。
pub fn scan_headings(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut fence: Option<&str> = None;
    for line in text.lines() {
        let t = line.trim_start();
        let is_fence = t.starts_with("```") || t.starts_with("~~~");
        if is_fence {
            let mark = if t.starts_with("```") { "```" } else { "~~~" };
            match fence {
                None => fence = Some(mark),
                Some(m) if m == mark => fence = None,
                _ => {}
            }
            continue;
        }
        if fence.is_some() {
            continue;
        }
        let hashes = t.chars().take_while(|c| *c == '#').count();
        if hashes == 0 || hashes > 6 {
            continue;
        }
        let rest = &t[hashes..];
        if !rest.starts_with(' ') {
            continue;
        }
        let title = rest.trim().trim_end_matches('#').trim();
        if !title.is_empty() {
            out.push((hashes, title.to_string()));
        }
    }
    out
}

/// 词表位置：安装后是 `exe目录/dict`，开发时退回源码树里的 dict。
fn load_spell_checker() -> orditex_spell::SpellChecker {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("dict"));
        }
    }
    candidates.push(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("orditex-spell")
            .join("dict"),
    );
    for dir in candidates {
        if dir.join("en_common.dic").exists() {
            let sc = orditex_spell::SpellChecker::load(&dir);
            // 外部/自定义词表优先；读不出来或空文件则回退内置，不让拼写功能变空。
            if sc.word_count() > 0 { return sc; }
        }
    }
    // 发布物只有 exe，无外置 dict：永远回退内嵌 en_common.dic。
    orditex_spell::SpellChecker::from_embedded()
}

/// 报告窗口里显示的文件名
fn doc_title_for_report(path: &std::path::Path) -> String {
    path.file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
}

/// 内容指纹（和 store 里用的是同一套 FNV-1a）
pub fn fnv1a64(text: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// 启动时把"上一次崩溃留下的 WAL"重放落盘（返回给用户的提示，None = 什么都没发生）。
///
/// 为什么要有这一步：`load_text` 只在**打开某篇文档**时重放它的 WAL；如果上次崩溃时
/// 开着的那篇这次没被打开（用户从别处进），它的 WAL 就一直躺着——`replay_all` 本来就是
/// 为这个场景写的，但一直没有调用点（静态审读 ST-07）。
pub fn startup_recover(root: &std::path::Path) -> Option<String> {
    let list = match orditex_store::Wal::new(root).replay_all() {
        Ok(list) => list,
        Err(e) => return Some(format!("启动恢复被阻止：{e}（未写回正文，WAL 已保留）")),
    };
    let applied: usize = list.iter().map(|r| r.applied).sum();
    let dropped: usize = list.iter().map(|r| r.dropped).sum();
    if applied == 0 && dropped == 0 {
        return None;
    }
    Some(if dropped > 0 {
        format!("启动恢复：重放 {applied} 条编辑，另有 {dropped} 条没能重放（WAL 已保留）")
    } else {
        format!("启动恢复：重放 {applied} 条上次崩溃前没落盘的编辑")
    })
}

/// 从文件路径往上找工程根（有 `.orditex/project.json` 的那一层）。
///
/// "双击工程里的一篇文档"不会先打开工程，但 WAL 必须锚在工程根上，
/// 否则 CLI/启动重放都找不到它（真机测出来过）。
pub fn find_project_root(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut cur = path.parent()?;
    loop {
        if cur.join(".orditex").join("project.json").is_file() {
            return Some(cur.to_path_buf());
        }
        cur = cur.parent()?;
    }
}

/// 启动形态：决定窗口大小与侧栏展开与否（用户 2026-12-13 的口径）
///
/// - 单独打开一个 md/txt（不在任何 orditex 工程里）→ **小窗**：几百像素高就够看，
///   侧栏默认收起。多开几个 txt 也不该每个都占一屏。
/// - 工程文件 / docx / epub / 无参数启动 → **大窗**：侧栏展开、全功能。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shell {
    Compact,
    Full,
}

/// 从命令行参数判断启动形态（`main` 决定窗口尺寸、`OrditexApp::new` 决定侧栏都用它）
pub fn startup_shell_of(args: &[String]) -> Shell {
    let mut file: Option<&String> = None;
    for a in args {
        if a.starts_with("--") {
            // `--project=…`（打开工程）、`--prefs`、`--find=` 这些都是"带着活儿来的"
            if a.starts_with("--project=") || a == "--prefs" || a == "--shortcuts" {
                return Shell::Full;
            }
            continue;
        }
        file = Some(a);
        break;
    }
    let Some(f) = file else {
        return Shell::Full; // 无参：欢迎页 + 最近工程，给大窗
    };
    let path = std::path::PathBuf::from(f);
    if path.is_dir() { return Shell::Full; } // S01：目录（含名为 .md 的文件夹）不是文稿
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "md" | "markdown" | "txt") {
        return Shell::Full; // docx / epub / mobi / 其它：只读或转换，给大窗
    }
    if inside_project(&path) {
        Shell::Full
    } else {
        Shell::Compact
    }
}

/// 文件是否落在某个 orditex 工程里：祖先目录里有 `.orditex/project.json`
///
/// **必须看 `project.json`，不能只看 `.orditex/`**：会话草稿会往"文件旁边"写
/// `.orditex/session/`（`session.rs`），于是单独开一个 md 的文件夹里也会冒出 `.orditex`。
/// 只看目录名的话，第一次打开是"小窗的单文件"，第二次就变成"工程文件"——
/// 窗口尺寸跟着跳变，用户会觉得"怎么每次开都不一样大"。
pub fn inside_project(path: &std::path::Path) -> bool {
    let start = if path.is_dir() {
        Some(path)
    } else {
        path.parent()
    };
    let mut cur = start;
    while let Some(dir) = cur {
        if dir.join(".orditex").join("project.json").is_file() {
            return true;
        }
        cur = dir.parent();
    }
    false
}

/// 窗口的默认尺寸（逻辑点）：want = 首次打开大小，min = 允许缩到的最小值。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowLayout {
    pub want: (f32, f32),
    pub min: (f32, f32),
}

/// 文件模式 / 欢迎页的纵向版式：宽 720、高 900，像一页竖放的手稿而不是横向便签。
pub const PORTRAIT_LAYOUT: WindowLayout = WindowLayout { want: (720.0, 900.0), min: (420.0, 520.0) };
/// 工程模式的大窗：Binder + 正文 + 统计需要横向空间。
pub const PROJECT_LAYOUT: WindowLayout = WindowLayout { want: (1280.0, 800.0), min: (720.0, 480.0) };

/// 首次打开的窗口尺寸（纯函数，便于无头验证）：
/// - 欢迎页 / 默认文件模式（无参数）：纵向；
/// - 明确的独立 md/txt 文件：纵向 Compact；
/// - 工程（含配置为启动打开工程、--project、工程内文件）、docx/epub 等：横向大窗。
pub fn startup_window_layout_of(args: &[String], startup: crate::config::StartupMode) -> WindowLayout {
    if args.is_empty() {
        return match startup {
            crate::config::StartupMode::Project => PROJECT_LAYOUT,
            _ => PORTRAIT_LAYOUT,
        };
    }
    match startup_shell_of(args) {
        Shell::Compact => PORTRAIT_LAYOUT,
        Shell::Full => PROJECT_LAYOUT,
    }
}

/// 当前进程（main 首次建窗用）。
pub fn startup_window_layout() -> WindowLayout {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let startup = if args.is_empty() { crate::config::Config::load().startup() } else { crate::config::StartupMode::Welcome };
    startup_window_layout_of(&args, startup)
}

/// 当前进程的启动形态
pub fn startup_shell() -> Shell {
    let args: Vec<String> = std::env::args().skip(1).collect();
    startup_shell_of(&args)
}

impl OrditexApp {
    /// S01：为无法当作文稿的路径走既有可见错误通道；不加载、不写盘。
    fn report_path_arg_ignored(&mut self, path: &std::path::Path, kind: PathArgKind) {
        let zh = self.lang == Lang::Zh;
        self.last_error = Some(match kind {
            PathArgKind::Directory => if zh {
                format!("{} 是个目录，不是文件", path.display())
            } else {
                format!("{} is a folder, not a file", path.display())
            },
            PathArgKind::Metadata => if zh {
                format!("这是 .orditex 元数据目录或其中的路径，不是工程根：{}。没有改动任何文件。", path.display())
            } else {
                format!("That is a .orditex metadata folder or a path inside it, not a project root: {}. Nothing was changed.", path.display())
            },
            PathArgKind::Unavailable => if !path.exists() {
                if zh { format!("文件不存在：{}", path.display()) } else { format!("File not found: {}", path.display()) }
            } else if zh {
                format!("打不开 {}（可能是编码/权限/占用问题）", path.display())
            } else {
                format!("Cannot open {}", path.display())
            },
            _ => if zh { format!("无法打开路径：{}", path.display()) } else { format!("Cannot open path: {}", path.display()) },
        });
    }

    /// S01：冷启动位置参数的唯一入口。先分类全部参数，再恢复/加载；普通位置工程根只走已存在工程安全打开，
    /// 只有显式 --project 保留「无清单时创建工程」的旧行为。
    pub fn apply_startup_path_requests(
        &mut self,
        arg_files: &[std::path::PathBuf],
        explicit_project: Option<&std::path::Path>,
    ) -> StartupPathOutcome {
        use std::path::PathBuf;
        let zh = self.lang == Lang::Zh;
        // ---- 先分类：不进入锁/WAL/会话/最近列表/文档加载 ----
        let mut files: Vec<PathBuf> = Vec::new();
        let mut valid_roots: Vec<PathBuf> = Vec::new();
        let mut broken_roots: Vec<PathBuf> = Vec::new();
        let mut invalid: Vec<(PathBuf, PathArgKind)> = Vec::new();
        for raw in arg_files {
            match classify_path_arg(raw) {
                PathArgKind::File => {
                    if !files.iter().any(|q| same_path_for_args(q, raw)) { files.push(raw.clone()); }
                }
                PathArgKind::ProjectRoot => {
                    if !valid_roots.iter().any(|q| same_path_for_args(q, raw)) { valid_roots.push(raw.clone()); }
                }
                PathArgKind::BrokenProject => {
                    if !broken_roots.iter().any(|q| same_path_for_args(q, raw)) { broken_roots.push(raw.clone()); }
                }
                kind => invalid.push((raw.clone(), kind)),
            }
        }
        let explicit = explicit_project.map(|p| p.to_path_buf());
        let mut effective_project = explicit.clone();
        let mut positional_project = false;
        let mut multiple_positional_roots = false;
        let mut conflict_error: Option<String> = None;
        if explicit.is_none() {
            if valid_roots.len() == 1 {
                effective_project = Some(valid_roots[0].clone());
                positional_project = true;
            } else if valid_roots.len() > 1 {
                multiple_positional_roots = true;
                conflict_error = Some(if zh {
                    format!("同时传入了多个工程目录，无法自动选择要打开哪一个；没有打开或切换任何工程：{}", valid_roots.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("、"))
                } else {
                    format!("Multiple project folders were given; cannot choose one automatically. Nothing was opened or switched: {}", valid_roots.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "))
                });
            }
        } else if let Some(exp) = explicit.as_ref() {
            let diff: Vec<String> = valid_roots.iter().filter(|r| !same_path_for_args(r, exp)).map(|p| p.display().to_string()).collect();
            if !diff.is_empty() {
                conflict_error = Some(if zh {
                    format!("显式工程参数与位置参数中的工程目录不一致；保留显式工程，未打开或切换位置工程：{}", diff.join("、"))
                } else {
                    format!("The explicit project argument conflicts with positional project folder(s); keeping the explicit project and not opening/switching: {}", diff.join(", "))
                });
            }
        }

        // ---- 启动恢复只针对已确认的有效工程/有效文件所属工程；显式坏清单/元数据/普通目录不进入 WAL ----
        let recover_root = if let Some(exp) = explicit.as_ref() {
            if classify_path_arg(exp) == PathArgKind::ProjectRoot { Some(exp.clone()) } else { None }
        } else {
            effective_project.clone().or_else(|| files.first().and_then(|p| find_project_root(p)))
        };
        if let Some(root) = recover_root {
            if let Some(msg) = startup_recover(&root) { self.last_error = Some(msg); }
        }

        // ---- 只加载分类为 File 的参数 ----
        let mut opened = 0usize;
        let mut deferred: Vec<PathBuf> = Vec::new();
        for path in &files {
            let ext = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
            if matches!(ext.as_str(), "epub" | "mobi" | "docx") {
                deferred.push(path.clone());
                continue;
            }
            let gate = size_gate(path, zh);
            if let SizeGate::Refuse(msg) = &gate {
                self.last_error = Some(msg.clone());
                continue;
            }
            if let Some(mut doc) = Document::from_path(path.clone()) {
                self.anchor_doc_to_project(&mut doc);
                if let SizeGate::ReadOnly(msg) = &gate { doc.readonly = true; self.last_error = Some(msg.clone()); }
                if let Some(msg) = doc.io.lock_err.clone() { doc.readonly = true; self.last_error = Some(msg); }
                if let Some(msg) = doc.io.replay_err.clone() { doc.readonly = true; self.last_error = Some(msg); }
                let (toc, truncated) = scan_headings_capped(&doc.buffer, TOC_MAX_BYTES, TOC_MAX_ITEMS);
                doc.toc = toc;
                doc.toc_truncated = truncated;
                let replace_placeholder = opened == 0 && self.docs.len() == 1 && self.docs[0].path.is_none()
                    && !self.docs[0].dirty && !self.docs[0].readonly && !self.docs[0].locked;
                if replace_placeholder { self.docs[0] = doc; } else { self.docs.push(doc); }
                opened += 1;
            }
        }
        if opened > 0 { self.active = self.docs.len().saturating_sub(1); }

        // 无显式/位置工程根时，沿用旧规则：由第一个有效文件向上认工程。
        if effective_project.is_none() && !multiple_positional_roots {
            if let Some(root) = files.first().and_then(|p| find_project_root(p)) { effective_project = Some(root); }
        }
        // ---- 有有效工程才恢复会话；请求列表只含分类为 File 的有效项 ----
        let mut restored_from_session = 0usize;
        if self.hot_exit {
            if let Some(root) = effective_project.as_ref() {
                let n = self.restore_startup_session_with_requests(root, &files);
                restored_from_session = n; // 正常恢复标签是用户预期行为，不弹提示条
            }
        }
        let had_effective_project = effective_project.is_some();
        if let Some(root) = effective_project {
            if has_orditex_metadata_component(&root) {
                self.last_error = Some(if zh { format!("这是 .orditex 元数据目录或其中的路径，不是工程根：{}。没有改动任何文件。", root.display()) } else { format!("That is a .orditex metadata folder or a path inside it, not a project root: {}. Nothing was changed.", root.display()) });
                self.project = None;
            } else {
                let mut p = crate::sidebar::build::open_project(&root);
                // 只有显式 --project 保留旧行为：没有清单的目录可新建工程；位置参数工程根绝不建。
                if p.is_none() && explicit.is_some() && root.is_dir() {
                    let title = root.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| "未命名工程".into());
                    if orditex_store::Project::create(&root, &title).is_ok() { p = crate::sidebar::build::open_project(&root); }
                }
                if p.is_none() && explicit.is_none() {
                    self.last_error = Some(if zh { format!("打开工程失败：{}（未创建或修改任何文件）", root.display()) } else { format!("Could not open project: {} (nothing was created or changed)", root.display()) });
                }
                self.project = p;
                self.refresh_project_lock_bindings();
                self.sidebar.mode = Some(if self.project.is_some() { crate::sidebar::Mode::Binder } else { crate::sidebar::Mode::Files });
                let had_workspace = self.hot_exit && crate::session::load_workspace(&root).is_some();
                if restored_from_session == 0 && !had_workspace { self.sidebar.expanded = Default::default(); }
                self.sidebar.invalidate();
                if self.project.is_some() {
                    self.purge_empty_untitled_placeholders();
                    if self.docs.is_empty() {
                        if had_workspace {
                            self.reset_project_empty();
                        } else {
                            self.sidebar_open = true; self.sidebar.expanded.clear(); self.sidebar.scroll = 0.0;
                            let root_dir = self.project.as_ref().unwrap().root().to_path_buf();
                            let first_doc = self.project.as_ref().unwrap().docs().into_iter().find(|rel| !orditex_store::project::is_archived_path(rel) && root_dir.join(rel).is_file());
                            if let Some(rel) = first_doc { self.open_file_tab_raw(root_dir.join(rel)); } else { self.ensure_blank_editing_doc(); }
                        }
                    }
                }
            }
        }
        let _ = positional_project;

        // 损坏清单工程：走既有安全失败路径（只报错，不创建/修复/改当前状态）。
        for b in &broken_roots { let _ = self.open_existing_project_at(b); }
        // 无效路径：在有效打开之后记录可见错误，不覆盖已打开的文件/工程。
        for (path, kind) in &invalid { self.report_path_arg_ignored(path, *kind); }
        if let Some(msg) = conflict_error { self.last_error = Some(msg); }

        // 命令行明确给了有效文件，停在最后一个有效文件上（无效尾项不抢焦点）。
        if let Some(last) = files.last() {
            if let Some(i) = self.docs.iter().position(|d| d.path.as_deref().map(|p| same_path_for_args(p, last)).unwrap_or(false)) {
                self.active = i;
            }
        }
        StartupPathOutcome {
            opened,
            explicit_start: explicit.is_some() || had_effective_project || opened > 0 || !arg_files.is_empty(),
            deferred,
            last_valid_file: files.last().cloned(),
        }
    }

    /// S01：已有实例转发（WM_COPYDATA 收件箱取出的路径）在这里分类后再打开；绝不把目录当文稿。
    pub fn handle_forwarded_path(&mut self, path: std::path::PathBuf) {
        match classify_path_arg(&path) {
            PathArgKind::ProjectRoot => {
                // 同一工程已经打开：不重开/不扰动当前未保存内容。
                if let Some(p) = self.project.as_ref() {
                    if same_path_for_args(p.root(), &path) { return; }
                }
                let _ = self.open_existing_project_at(&path);
            }
            PathArgKind::BrokenProject => {
                // 不新建/不修复清单；既有失败路径会给出可见错误并保持当前工作区。
                let _ = self.open_existing_project_at(&path);
            }
            PathArgKind::File => self.open_any(path),
            kind => self.report_path_arg_ignored(&path, kind),
        }
    }

    /// 批量处理转发路径（保持收件顺序；测试可直接喂合成路径验证接收路由）。
    pub fn handle_forwarded_paths<I: IntoIterator<Item = std::path::PathBuf>>(&mut self, paths: I) {
        for p in paths { self.handle_forwarded_path(p); }
    }

    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // `--render=hidden|cursorline|all` 便于脚本化验收
        let mut arg_files: Vec<std::path::PathBuf> = Vec::new();
        // 默认「仅当前行」：不编辑的行隐藏标记，光标行露出源码（Typora 那种手感）。
        // 用户上一次的选择存在 config.render_mode 里，下面读出来覆盖。
        let mut start_mode = orditex_syntax::RenderMode::CursorLine;
        let mut render_mode_arg_seen = false;
        let mut project_arg: Option<std::path::PathBuf> = None;
        let mut sidebar_arg: Option<crate::sidebar::Mode> = None;
        let mut prefs_arg = false;
        // `--find=<文本>`：带着查找面板和命中高亮启动（截图验收用，
        // 否则"命中高亮长什么样"只能靠人眼在真机上点）
        let mut find_arg: Option<String> = None;
        // `--theme=dark|light`：命令行临时覆盖配置（截图验收、多人共用一台机器时用）
        let mut theme_arg: Option<crate::theme::Mode> = None;
        // `--project-search=<文本>`：带着项目搜索面板和结果启动（截图验收用）
        let mut project_search_arg: Option<String> = None;
        let mut find_regex_arg = false;
        // `--detach=<下标>`：启动后把那一个标签拆到独立窗口（同进程立即视口）。
        // 手工验收 / 截图要用——私有桌面上敲不了 Ctrl+K。
        let mut detach_arg: Option<usize> = None;
        let mut shortcuts_arg = false;
        // `--about`：带着「关于」浮层启动（截图验收用，和 --prefs/--shortcuts 同族）
        let mut about_arg = false;
        // `--demo=<场景>`：把"用户点了几下"的效果直接摆出来（截图验收用，见 `demo_setup`）。
        // 为什么不靠脚本点鼠标：选区跨几行、光标要落在 `**x**` 的 x 上，都依赖字体度量，
        // 脚本按坐标点会随字号/DPI 漂——而截图要能一key重放。
        let mut demo_arg: Option<String> = None;
        for a in std::env::args().skip(1) {
            if a == "--shortcuts" {
                shortcuts_arg = true;
                continue;
            }
            if a == "--about" {
                about_arg = true;
                continue;
            }
            if let Some(v) = a.strip_prefix("--demo=") {
                demo_arg = Some(v.to_string());
                continue;
            }
            if a == "--prefs" {
                prefs_arg = true;
                continue;
            }
            if let Some(v) = a.strip_prefix("--project-search=") {
                project_search_arg = Some(v.to_string());
                continue;
            }
            if let Some(v) = a.strip_prefix("--theme=") {
                theme_arg = crate::theme::Mode::parse(v);
                continue;
            }
            if a == "--find-regex" {
                find_regex_arg = true;
                continue;
            }
            if let Some(v) = a.strip_prefix("--find=") {
                find_arg = Some(v.to_string());
                continue;
            }
            if let Some(v) = a.strip_prefix("--detach=") {
                detach_arg = v.parse().ok();
                continue;
            }
            if let Some(v) = a.strip_prefix("--sidebar=") {
                sidebar_arg = Some(match v {
                    "toc" => crate::sidebar::Mode::Toc,
                    "binder" => crate::sidebar::Mode::Binder,
                    _ => crate::sidebar::Mode::Files,
                });
                continue;
            }
            if let Some(v) = a.strip_prefix("--project=") {
                project_arg = Some(std::path::PathBuf::from(v));
            } else if let Some(v) = a.strip_prefix("--render=") {
                render_mode_arg_seen = true;
                start_mode = match v {
                    "hidden" => orditex_syntax::RenderMode::Hidden,
                    _ => orditex_syntax::RenderMode::CursorLine,
                };
            } else if a.starts_with("--") {
                // 认不出的开关：忽略，**不要**当成文件打开
                // （`--debug-keys` 曾经开出一个叫 "--debug-keys" 的假标签）
            } else {
                arg_files.push(std::path::PathBuf::from(a));
            }
        }
        // 配置必须**先读**：主题是配置的一部分，apply 之后再设就会先闪一下浅色再变深
        let config = {
            let mut c = crate::config::Config::load();
            c.sanitize();
            // 上次的显示档位（`--render=` 优先级更高，已经在上面设过 start_mode）
            if !render_mode_arg_seen {
                start_mode = match c.render_mode.as_str() {
                    "hidden" => orditex_syntax::RenderMode::Hidden,
                    "all" => orditex_syntax::RenderMode::All,
                    _ => orditex_syntax::RenderMode::CursorLine,
                };
            }
            c
        };
        let cjk = if config.font_cjk.is_empty() { None } else { Some(std::path::Path::new(&config.font_cjk)) };
        let latin = if config.font_latin.is_empty() { None } else { Some(std::path::Path::new(&config.font_latin)) };
        // 单开的 md/txt（小窗）不装粗体字体：省一份 ~19MB 的字体常驻，
        // 代价只是 `**粗体**` 用描边模拟（editor.rs 里早有这条退化路径）
        let shell = startup_shell();
        crate::fonts::install_tuned_weighted(&cc.egui_ctx, cjk, latin, shell != Shell::Compact, config.font_weight);
        theme::set_mode(theme_arg.unwrap_or_else(|| config.theme_mode()));
        // docs/43 P1: apply the configured four-colour preset/custom theme right after the light/dark mode
        theme::apply_config(&config);
        theme::apply(&cc.egui_ctx);
        // `ORDITEX_DEBUG_WIDGETS=1`：把每个控件的**命中矩形**画出来（真机排查坐标/重叠用）。
        // 注意：egui 的 `style.debug` 只在 debug_assertions 下存在，所以这段只在 debug 构建里编。
        #[cfg(debug_assertions)]
        if std::env::var("ORDITEX_DEBUG_WIDGETS").is_ok() {
            cc.egui_ctx.all_styles_mut(|s| {
                s.debug.show_widget_hits = true;
                s.debug.show_interactive_widgets = true;
            });
        }
        let font_missing = crate::fonts::system_fonts().ui_path.is_none();
        // 窗口一出世就把 DWM 圆角/边框样式定好（首帧再改容易被 DWM 缓存）
        // `polish` 顺手把**主窗口的 hwnd** 交回来：拆窗补圆角要靠它排除主窗口
        let main_hwnd = crate::win::polish("Orditex");
        // 原生文件对话框以主窗为 owner（UI-GAP-4）：没有 owner 会被激活的主窗盖住
        crate::dialog::set_owner_hwnd(main_hwnd);
        let polished_at_create = main_hwnd != 0;
        // 界面语言从配置读回来（G-27/G-30）：以前写死 `Lang::Zh`，
        // 首选项里选了 English 重启就变回中文。
        let lang = Lang::from_config(&config.lang).unwrap_or(Lang::Zh);
        let typewriter0 = config.typewriter;
        let page_margins0 = config.page_margins;
        let mut app = Self {
            lang,
            typewriter: typewriter0,
            // 产品批 A：专注模式 UI/快捷键撤除；旧配置 focus_mode 仍可反序列化（底层字段保留）但不再生效。
            focus_mode: false,
            typewriter_seen: None,
            last_editor_rect: egui::Rect::NOTHING,
            image_cache: Default::default(),
            image_widths: Default::default(),
            image_widths_root: None,
            image_epoch: 0,
            image_resize: None,
            image_reselect_request: None,
            paste_image_consumed: false,
            clip_v_down: false,
            trash_open: false,
            trash_entries: None,
            trash_confirm: None,
            trash_error: None,
            trash_conflict: None,
            trash_notice: None,
            trash_hits: crate::ui::trash::TrashHits::default(),
            ui_now: 0.0,
            // F-25：写作统计默认关闭；store 在第一次 stats_tick / 打开面板时按工程载入
            stats_open: false,
            stats_ui: crate::ui::stats::StatsUiState::default(),
            stats_rt: crate::ui::stats::StatsRuntime::default(),
            saved_rt: crate::ui::saved::SavedRuntime::default(),
        stitch_pending: None,
        stitch_confirm_hits: crate::stitch::StitchConfirmHits::default(),
        stitch_dividers: Vec::new(),
            // F-28：工程体检 / 备份默认关闭；状态全在 health_ui 里
            health_open: false,
            health_ui: crate::ui::health::HealthUiState::default(),
            config,
            prefs_open: false,
            shortcuts_open: false,
            spell: load_spell_checker(),
            spawned_mode_windows: Vec::new(),
            spawn_mode_windows_enabled: true,
            spell_on: true,
            spell_stamp: (usize::MAX, u64::MAX),
            crash_open: false,
            crash_info: None,
            import_report: None,
            docs: vec![Document::untitled(lang)],
            active: 0,
            // 小窗（单开的 md/txt）默认不展开侧栏：窗口本来就窄，侧栏一占就没正文了
            sidebar_open: startup_shell() != Shell::Compact,
            sidebar_w: theme::SIDEBAR_W,
            palette_open: false,
            palette_query: String::new(),
            palette_index: 0,
            render_mode: start_mode,
            zoom: 1.0,
            status_right: String::new(),
            maximized: false,
            menu_opened_at: -10.0,
            editor_menu: None,
            toolbar_open: true,
            line_numbers: true,
            margin_guides: false,
            page_margins: page_margins0,
            margin_pane_size: None,
            margin_drag: None,
            margin_drag_origin: None,
            margin_hover_edge: None,
            last_page_layout: crate::ui::editor::PageLayout::default(),
            last_margin_hit_rects: Vec::new(),
            margin_guides_drawn: false,
            last_active: 0,
            style_menu: false,
            sel_memo: None,
            style_menu_at: -10.0,
            fullscreen: false,
            font_missing,
            last_error: None,
            polished: polished_at_create,
            last_size: (0.0, 0.0),
            debug_keys: std::env::args().any(|a| a == "--debug-keys"),
            menu_open: None,
            palette_focus_pending: false,
            title_cache: String::new(),
            about_open: false,
            update_check: crate::ui::update_check::UpdateCheckState::default(),
            toc_sync_key: (0, u64::MAX),
        toc_scan_count: 0,
        toc_scan_bytes: 0,
        toc_pending_key: None,
        toc_refresh_due: 0.0,
        last_timeline_prune: f64::NEG_INFINITY,
            history_open: false,
            timeline_open: false,
            history: crate::ui::history::HistoryState::default(),
            inspector_open: false,
            inspector: crate::ui::inspector::InspectorState::default(),
            collection_open: false,
            collection: crate::ui::collection::CollectionState::default(),
            board_open: false,
            board: crate::ui::corkboard::BoardState::default(),
            view_switch_hits: crate::ui::corkboard::ViewSwitchHits::default(),
            sidebar_toggle_hit: egui::Rect::NOTHING,
            deleted_file_undo: None,
            motion_runtime: true,
            motion_override: None,
            native_dialog_test: None,
            persist_to_disk: true,
            recent_files: Vec::new(),
            fullscreen_restore: None,
            pending_drag_after_fullscreen: false,
            suppress_drag_until_release: false,
            maximize_cmd_grace: 0,
            snap_drag: crate::ui::snap_drag::SnapDrag::default(),
            snap_drag_hint: false,
            titlebar_press_origin: None,
            mentions_open: false,
            mentions_ui: crate::ui::mentions::MentionsUiState::default(),
            replace_open: false,
            replace_ui: crate::ui::replace::ReplaceUiState::default(),
            toasts: Vec::new(),
            tab_scroll: 0.0,
            palette_armed: false,
            find_open: false,
            find_replace_mode: false,
            find_query: String::new(),
            find_replace: String::new(),
            find_case: false,
            find_whole_word: false,
            find_hits: Vec::new(),
            find_index: 0,
            find_focus_pending: false,
            find_origin: 0,
            find_capped: false,
            find_last_refresh: 0.0,
            find_replaced: false,
            find_confirm_all: false,
            find_regex: false,
            find_error: None,
            find_compiled: None,
            project_open: false,
            pending_project_search_open: false,
            pending_find_mode: None,
            project_query: String::new(),
            project_regex: false,
            project_case: false,
            project_results: Vec::new(),
            project_index: 0,
            project_files: 0,
            project_truncated: false,
            project_error: None,
            project_focus_pending: false,
            project_last_search: 0.0,
            project_pending: None,
            project_searching: false,
            recent: Vec::new(),
            status_saved_at: 0.0,
            status_last: String::new(),
            status_hits: Default::default(),
            ime_log_last: String::new(),
            ime_allowed_sent: false,
            ime_report_frames: 0,
            hot_exit: std::env::var("ORDITEX_NO_HOT_EXIT").is_err(),
            win_geom_owner: None,
            win_geom_file_ready: false,
            last_normal_geom: None,
            last_win_maximized: false,
            pending_win_geom: None,
            geom_apply_wait: 0,
            close_approved_for_quit: false,
            clear_confirm_open: false,
            clear_error: None,
            clear_failed: Vec::new(),
            clear_plan: None,
            sidebar_nav_swap: None,
            clear_partial: false,
            clear_done_quit: false,
            exit_on_clear: true,
            clear_writes_disabled: false,
            clear_exe_dir_override: None,
            session_saved_at: 0.0,
            pending_dialog: None,
            new_project_dlg: crate::ui::new_project::NewProjectState::default(),
            new_project_confirm: None,
            close_confirm: None,
            close_victims: Vec::new(),
            save_queue: Vec::new(),
            awaiting_save: None,
            pending_intent: None,
            palette_just_opened: false,
            palette_opened_time: 0.0,
            key_stash: None,
            key_viewport: egui::ViewportId::ROOT,
            last_key_owner: KeyOwner::Editor,
            click_seq: 0,
            click_at: -10.0,
            click_pos: egui::Pos2::ZERO,
            ime_preedit: String::new(),
            ime_preedit_egui: String::new(),
            ime_active_egui: false,
            ime_commit_until: 0.0,
            ime_was_composing: false,
            ime_backspace_until: 0.0,
            ime_os_end_seen: 0,
            ime_consumed_frame: std::collections::VecDeque::new(),
            ime_caret: None,
            scroll_anchor: None,
            wrap: true,
            resize_from: None,
            detached: Vec::new(),
            detach_seq: 0,
            drag_out: None,
            polished_children: Vec::new(),
            main_hwnd: 0,
            child_hwnd: Vec::new(),
            pending_save: None,
            inflight_save: None,
            pending_focus: None,
            last_line_h: 26.0,
            lines_rebuilds: 0,
            pending_child_pos: None,
            in_child: false,
            toolbar_shown: Vec::new(),
            close_confirm_gap: 0.0,
            close_confirm_actions: 0,
            toolbar_overflow: Vec::new(),
            lines_cache: None,
            last_total_rows: 0,
            visible_first_line: None,
            detached_geom: None,
            last_autosave: 0.0,
            child_boot: Vec::new(),
            child_rects: Vec::new(),
            drag_back_down: false,
            drag_back_armed: false,
            drag_back_rect: None,
            merged_serials: Vec::new(),
            drag_start: None,
            sidebar: Default::default(),
            project: None,
            caret_epoch: 0.0,
            welcome: crate::ui::welcome::WelcomeState::default(),
            last_caret: usize::MAX,
        };
        // 主窗口 hwnd 从 `polish` 拿到就记住（拆窗补圆角要靠它排除主窗口）
        app.main_hwnd = main_hwnd;
        // 配置生效：字号 + 会话恢复三态
        app.zoom = app.config.zoom;
        app.hot_exit = app.config.hot_exit != crate::config::HotExit::Off
            && std::env::var("ORDITEX_NO_HOT_EXIT").is_err();
        // S01：冷启动位置参数先分类，再按工程/文件/失败路径处理；不把目录当文稿。
        let startup_paths = app.apply_startup_path_requests(&arg_files, project_arg.as_deref());
        if prefs_arg {
            app.prefs_open = true;
        }
        if shortcuts_arg {
            app.shortcuts_open = true;
        }
        if about_arg {
            app.about_open = true;
        }
        if let Some(m) = sidebar_arg {
            app.sidebar.mode = Some(m);
        }
        if let Some(q) = find_arg {
            app.find_open = true;
            app.find_query = q;
            app.find_regex = find_regex_arg;
            app.find_refresh();
        }

        // 启动行为按配置（欢迎页 / 文件模式 / 工程模式）；命令行显式给文件/工程（含无效路径请求）时以命令行优先。
        app.recent = crate::session::load_recent();
        app.recent_files = crate::recent_files::load_recent();
        let explicit_start = startup_paths.explicit_start || demo_arg.is_some();
        if !explicit_start {
            app.apply_startup_mode_with_ctx(&cc.egui_ctx);
        }
        if app.project.is_some() {
            app.touch_recent();
        }
        if let Some(q) = project_search_arg {
            app.project_open = true;
            app.project_query = q;
            app.project_focus_pending = false;
            app.project_search_refresh();
        }
        for p in startup_paths.deferred {
            app.open_any(p);
        }
        if let Some(n) = detach_arg {
            if n < app.docs.len() {
                app.detach_tab(n);
            }
        }
        if let Some(name) = demo_arg {
            app.demo_setup(&name);
        }
        // 命令行明确给了有效文件，就停在最后一个有效文件上；无效尾项不抢焦点。
        if let Some(last) = startup_paths.last_valid_file.as_ref() {
            let want = std::fs::canonicalize(last).unwrap_or_else(|_| last.clone());
            if let Some(i) = app.docs.iter().position(|d| {
                d.path
                    .as_ref()
                    .map(|p| std::fs::canonicalize(p).map(|c| c == want).unwrap_or(*p == want))
                    .unwrap_or(false)
            }) {
                app.active = i;
            }
        }
        // 按最终启动形态（--project/显式工程内文件/欢迎->工程/文件模式）套用对应组的视图偏好。
        app.apply_view_prefs_for_current_mode();
        if render_mode_arg_seen { app.render_mode = start_mode; } // 显式 --render 临时覆盖，不写回配置
        app
    }

    /// 截图验收用的"摆场景"钩子（`--demo=<名字>`）。
    ///
    /// 每个场景 = 一段固定文本 + 把光标/选区放到确定位置 + 调一次真实命令。
    /// 这样截图证明的是**命令执行的结果**，而不是"脚本点得准不准"。
    pub fn demo_setup(&mut self, name: &str) {
        let put = |app: &mut OrditexApp, text: &str| {
            app.doc_mut().buffer = DocBuffer::from_text(text.to_string());
            app.doc_mut().cursor = 0;
            app.doc_mut().anchor = None;
            app.doc_mut().show_welcome = false;
            app.doc_mut().dirty = false;
        };
        let select_all = |app: &mut OrditexApp| {
            let n = app.doc().buffer.len_bytes();
            app.doc_mut().anchor = Some(0);
            app.doc_mut().cursor = n;
        };
        match name {
            // UI-32：三行选区 → 有序列表（1./2./3.）
            "ol3" => {
                put(self, "alpha\nbeta\ngamma");
                select_all(self);
                self.apply_line_mark(LineMark::Ordered);
            }
            // UI-32：从已有 5. 续编号（5./6./7.）
            "olcont" => {
                put(self, "5. five\nsix\nseven");
                select_all(self);
                self.apply_line_mark(LineMark::Ordered);
            }
            // UI-33：四种组合各点一次，屏幕上只该剩一种标记
            "markers" => {
                put(self, "1. 有序变无序\n- 无序变有序\n## 标题变无序\n- 列表变标题");
                for (line, cmd) in [
                    (1usize, CommandId::FmtListBullet),
                    (2, CommandId::FmtListOrdered),
                    (3, CommandId::FmtListBullet),
                    (4, CommandId::FmtHeading),
                ] {
                    let s = self.doc().buffer.line_to_byte(line).unwrap_or(0);
                    let len = self.doc().buffer.line(line).to_string().len();
                    self.doc_mut().anchor = Some(s);
                    self.doc_mut().cursor = s + len;
                    self.run_command(cmd);
                }
            }
            // UI-34：光标在 `**x**` 里再点 B → 只剩 x
            "boldtoggle" => {
                put(self, "**x**");
                self.doc_mut().cursor = 3;
                self.run_command(CommandId::FmtBold);
            }
            // UI-35：光标在粗+删里 → B 和 S 两个按钮都是激活态
            "boldactive" => {
                put(self, "**~~这一行同时是粗体和删除线~~**\n\n- 下面一行是列表（光标不在这里）");
                self.doc_mut().cursor = 12;
            }
            // UI-36：有未保存改动 → 底栏脏点出现（配合悬停看提示）
            "dirty" => {
                put(self, "# 状态栏脏点\n\n改一个字就会脏：这里是改动。\n");
                self.doc_mut().cursor = 4;
                self.doc_mut().dirty = true;
            }
            // UI-37：底栏热区（悬停脚本按 hits 坐标点上去）
            "status" => {
                put(self, "状态栏四个可点区域：档位 / 编码 / 行尾 / 缩放。\n");
                self.doc_mut().cursor = 2;
            }
            _ => {}
        }
    }

    /// 测试用构造器：不碰 `eframe::CreationContext`、不读命令行、不装字体/主题、不调 DWM。
    ///
    /// 空文档 + 默认档位。字体由测试自己 `crate::fonts::install(&ctx)`（不装也能跑，
    /// 只是中文宽度不对）；主题不 apply —— 布局吃的是 `theme::` 常量，不吃 egui style。
    pub fn new_for_test() -> Self {
        Self {
            lang: Lang::Zh,
            typewriter: false,
            focus_mode: false,
            typewriter_seen: None,
            last_editor_rect: egui::Rect::NOTHING,
            image_cache: Default::default(),
            image_widths: Default::default(),
            image_widths_root: None,
            image_epoch: 0,
            image_resize: None,
            image_reselect_request: None,
            paste_image_consumed: false,
            clip_v_down: false,
            trash_open: false,
            trash_entries: None,
            trash_confirm: None,
            trash_error: None,
            trash_conflict: None,
            trash_notice: None,
            trash_hits: crate::ui::trash::TrashHits::default(),
            ui_now: 0.0,
            // F-25：写作统计默认关闭；store 在第一次 stats_tick / 打开面板时按工程载入
            stats_open: false,
            stats_ui: crate::ui::stats::StatsUiState::default(),
            stats_rt: crate::ui::stats::StatsRuntime::default(),
            saved_rt: crate::ui::saved::SavedRuntime::default(),
        stitch_pending: None,
        stitch_confirm_hits: crate::stitch::StitchConfirmHits::default(),
        stitch_dividers: Vec::new(),
            // F-28：工程体检 / 备份默认关闭；状态全在 health_ui 里
            health_open: false,
            health_ui: crate::ui::health::HealthUiState::default(),
            config: crate::config::Config::default(),
            prefs_open: false,
            shortcuts_open: false,
            spell: load_spell_checker(),
            spawned_mode_windows: Vec::new(),
            spawn_mode_windows_enabled: false,
            spell_on: true,
            spell_stamp: (usize::MAX, u64::MAX),
            crash_open: false,
            crash_info: None,
            import_report: None,
            docs: vec![Document::untitled(Lang::Zh)],
            active: 0,
            sidebar_open: true,
            sidebar_w: theme::SIDEBAR_W,
            palette_open: false,
            palette_query: String::new(),
            palette_index: 0,
            // 默认「仅当前行」：不编辑的行不显示 ** ## 这些标记，光标所在行露出来方便改
            render_mode: orditex_syntax::RenderMode::CursorLine,
            zoom: 1.0,
            status_right: String::new(),
            maximized: false,
            menu_opened_at: -10.0,
            editor_menu: None,
            toolbar_open: true,
            line_numbers: true,
            margin_guides: false,
            page_margins: crate::config::PageMargins::default(),
            margin_pane_size: None,
            margin_drag: None,
            margin_drag_origin: None,
            margin_hover_edge: None,
            last_page_layout: crate::ui::editor::PageLayout::default(),
            last_margin_hit_rects: Vec::new(),
            margin_guides_drawn: false,
            last_active: 0,
            style_menu: false,
            sel_memo: None,
            style_menu_at: -10.0,
            fullscreen: false,
            font_missing: false,
            last_error: None,
            polished: false,
            about_open: false,
            update_check: crate::ui::update_check::UpdateCheckState::default(),
            toc_sync_key: (0, u64::MAX),
        toc_scan_count: 0,
        toc_scan_bytes: 0,
        toc_pending_key: None,
        toc_refresh_due: 0.0,
        last_timeline_prune: f64::NEG_INFINITY,
            history_open: false,
            timeline_open: false,
            history: crate::ui::history::HistoryState::default(),
            inspector_open: false,
            inspector: crate::ui::inspector::InspectorState::default(),
            collection_open: false,
            collection: crate::ui::collection::CollectionState::default(),
            board_open: false,
            board: crate::ui::corkboard::BoardState::default(),
            view_switch_hits: crate::ui::corkboard::ViewSwitchHits::default(),
            sidebar_toggle_hit: egui::Rect::NOTHING,
            deleted_file_undo: None,
            motion_runtime: false,
            motion_override: None,
            native_dialog_test: None,
            persist_to_disk: false,
            recent_files: Vec::new(),
            fullscreen_restore: None,
            pending_drag_after_fullscreen: false,
            suppress_drag_until_release: false,
            maximize_cmd_grace: 0,
            snap_drag: crate::ui::snap_drag::SnapDrag::default(),
            snap_drag_hint: false,
            titlebar_press_origin: None,
            mentions_open: false,
            mentions_ui: crate::ui::mentions::MentionsUiState::default(),
            replace_open: false,
            replace_ui: crate::ui::replace::ReplaceUiState::default(),
            toasts: Vec::new(),
            tab_scroll: 0.0,
            palette_armed: false,
            find_open: false,
            find_replace_mode: false,
            find_query: String::new(),
            find_replace: String::new(),
            find_case: false,
            find_whole_word: false,
            find_hits: Vec::new(),
            find_index: 0,
            find_focus_pending: false,
            find_origin: 0,
            find_capped: false,
            find_last_refresh: 0.0,
            find_replaced: false,
            find_confirm_all: false,
            find_regex: false,
            find_error: None,
            find_compiled: None,
            project_open: false,
            pending_project_search_open: false,
            pending_find_mode: None,
            project_query: String::new(),
            project_regex: false,
            project_case: false,
            project_results: Vec::new(),
            project_index: 0,
            project_files: 0,
            project_truncated: false,
            project_error: None,
            project_focus_pending: false,
            project_last_search: 0.0,
            project_pending: None,
            project_searching: false,
            recent: Vec::new(),
            status_saved_at: 0.0,
            status_last: String::new(),
            status_hits: Default::default(),
            ime_log_last: String::new(),
            ime_allowed_sent: false,
            ime_report_frames: 0,
            hot_exit: false,
            win_geom_owner: None,
            win_geom_file_ready: false,
            last_normal_geom: None,
            last_win_maximized: false,
            pending_win_geom: None,
            geom_apply_wait: 0,
            close_approved_for_quit: false,
            clear_confirm_open: false,
            clear_error: None,
            clear_failed: Vec::new(),
            clear_plan: None,
            sidebar_nav_swap: None,
            clear_partial: false,
            clear_done_quit: false,
            exit_on_clear: false,
            clear_writes_disabled: false,
            clear_exe_dir_override: None,
            session_saved_at: 0.0,
            pending_dialog: None,
            new_project_dlg: crate::ui::new_project::NewProjectState::default(),
            new_project_confirm: None,
            close_confirm: None,
            close_victims: Vec::new(),
            save_queue: Vec::new(),
            awaiting_save: None,
            pending_intent: None,
            palette_just_opened: false,
            palette_opened_time: 0.0,
            key_stash: None,
            key_viewport: egui::ViewportId::ROOT,
            last_key_owner: KeyOwner::Editor,
            click_seq: 0,
            click_at: -10.0,
            click_pos: egui::Pos2::ZERO,
            ime_caret: None,
            last_size: (0.0, 0.0),
            debug_keys: false,
            menu_open: None,
            palette_focus_pending: false,
            title_cache: String::new(),
            ime_preedit: String::new(),
            ime_preedit_egui: String::new(),
            ime_active_egui: false,
            ime_commit_until: 0.0,
            ime_was_composing: false,
            ime_backspace_until: 0.0,
            ime_os_end_seen: 0,
            ime_consumed_frame: std::collections::VecDeque::new(),
            scroll_anchor: None,
            wrap: true,
            resize_from: None,
            detached: Vec::new(),
            detach_seq: 0,
            drag_out: None,
            polished_children: Vec::new(),
            main_hwnd: 0,
            child_hwnd: Vec::new(),
            pending_save: None,
            inflight_save: None,
            pending_focus: None,
            last_line_h: 26.0,
            lines_rebuilds: 0,
            pending_child_pos: None,
            in_child: false,
            toolbar_shown: Vec::new(),
            close_confirm_gap: 0.0,
            close_confirm_actions: 0,
            toolbar_overflow: Vec::new(),
            lines_cache: None,
            last_total_rows: 0,
            visible_first_line: None,
            detached_geom: None,
            last_autosave: 0.0,
            child_boot: Vec::new(),
            child_rects: Vec::new(),
            drag_back_down: false,
            drag_back_armed: false,
            drag_back_rect: None,
            merged_serials: Vec::new(),
            drag_start: None,
            sidebar: Default::default(),
            project: None,
            caret_epoch: 0.0,
            welcome: crate::ui::welcome::WelcomeState::default(),
            last_caret: usize::MAX,
        }
    }

    pub fn doc(&self) -> &Document {
        &self.docs[self.active]
    }

    pub fn doc_mut(&mut self) -> &mut Document {
        &mut self.docs[self.active]
    }

    /// 在 `dir` 里挑一个没被占用的 `未命名.md` / `未命名 2.md` / …
    ///
    /// 抽成纯函数便于单测：新建文件不该覆盖已有文件（用户目录里很可能就叫"未命名.md"）。
    pub fn unique_untitled_path(dir: &std::path::Path, base: &str) -> std::path::PathBuf {
    let first = dir.join(format!("{base}.md"));
    if !first.exists() {
        return first;
    }
    for n in 2..10_000 {
        let p = dir.join(format!("{base} {n}.md"));
        if !p.exists() {
            return p;
        }
    }
    // 极端情况（一万个都占着）：带上时间戳，保证不覆盖
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    dir.join(format!("{base} {stamp}.md"))
}

    

/// 「另存为」对话框里的默认文件名：文档有标题就用标题，否则 `未命名.md`。
///
/// 新建的临时文档必须**带上 .md**（用户："连个格式都没有"），
/// 否则保存出来是个没后缀的文件，双击都不认。
pub fn default_save_name(doc: &Document) -> String {
    let t = doc.title.trim();
    if t.is_empty() {
        return "未命名.md".to_string();
    }
    if t.contains('.') {
        t.to_string()
    } else {
        format!("{t}.md")
    }
}


/// 新建文档：**临时草稿，不落盘**（用户明确要求，也是 A7.1 的原意）。
    ///
    /// "临时"= 内存里这一份；关标签 / 关窗口时弹三选一
    /// （保存 → 选路径才真落盘 / 不保存 / 取消）。
    /// 之前误实现成"直接在目录里写一个 未命名.md"——那不是临时文件，是凭空造了个正式文件。
    /// 丢掉正在进行的输入法组合（切标签 / 新建 / 关标签时用）。
    ///
    /// 组合串是**应用级**状态：以前切标签只改 `active`，拼音还挂在界面上，
    /// 用户按空格上屏，那个字就落进了**新文档**（IX-10）。
    /// 这里同时通知输入法取消组合，免得它还在原处继续画候选窗。
    pub fn open_update_check(&mut self) {
        self.about_open = false;
        self.update_check.open_and_check();
    }

    pub fn clear_ime(&mut self) {
        let was = !self.ime_preedit.is_empty()
            || !self.ime_preedit_egui.is_empty()
            || self.ime_active_egui
            || crate::ime::os_composing();
        self.ime_preedit.clear();
        self.ime_preedit_egui.clear();
        self.ime_active_egui = false;
        self.ime_commit_until = 0.0;
        self.ime_was_composing = false;
        self.ime_backspace_until = 0.0;
        if was {
            crate::ime::cancel_composition();
        }
    }

    /// 当前是否正在输入法组合中（docs/44 J2 / J1 的 IME 守卫唯一口径）。
    ///
    /// 四个来源任一为真即可：IMM32 读到的预编辑串、egui 事件里的预编辑串、winit 组合态、
    /// **OS 级 WM_IME_START/END/COMPOSITION 观察到的组合态**（`ime::os_composing`）。
    /// 后两条专治「搜狗把拼音画在自己的组合窗里、应用读不到串」时 Backspace/Enter 漏进正文；
    /// 全空时返回 false——无组合时 Backspace/Enter/方向键照常编辑，绝不永久禁用。
    pub fn ime_is_composing(&self) -> bool {
        !self.ime_preedit.is_empty()
            || !self.ime_preedit_egui.is_empty()
            || self.ime_active_egui
            || crate::ime::os_composing()
    }

    /// 本次提交是否还在「吞掉同一次回车的 Enter」极短窗口内（无副作用，过期自动为假）。
    pub fn ime_commit_enter_pending(&self, now: f64) -> bool {
        self.ime_commit_until > 0.0 && now <= self.ime_commit_until
    }

    /// 界面层（非编辑器）：这次回车属于输入法（组合中、提交帧/极短窗口、上一帧在组合、或 VK_PROCESSKEY 接管）。
    pub fn ime_enter_blocked(&self, now: f64) -> bool {
        self.ime_is_composing()
            || self.ime_commit_enter_pending(now)
            || self.ime_was_composing
            || self.ime_consumed_frame.iter().any(|&vk| vk == 0x0D)
    }    /// 组合刚结束后，是否还在「吞掉首个 Backspace」的极短窗口内（一次性、过期自动为假）。
    pub fn ime_backspace_pending(&self, now: f64) -> bool {
        self.ime_backspace_until > 0.0 && now <= self.ime_backspace_until
    }

    /// 切到第 `i` 个标签（用户动作入口：标签点击 / Ctrl+Tab / 新建后跳转）。
    pub fn activate_doc(&mut self, i: usize) {
        if i >= self.docs.len() {
            return;
        }
        if i != self.active {
            self.clear_ime();
        }
        self.active = i;
        self.sync_sidebar_selected_to_active();
        self.sync_active_toc();
    }

    /// 进入工程模式前，把所有「只在内存里的空白未命名占位稿」清掉（不管是不是当前标签）。
    /// 它们只是欢迎页/启动占位，没有路径、没写过字、也不脏；若留下来会出现两个同名未命名标签，
    /// 点错旧的还会回到欢迎页。真正的文件模式草稿有内容/脏标记，不会被动。
    fn purge_empty_untitled_placeholders(&mut self) {
        let keep_serial = self.docs.get(self.active).map(|d| d.serial);
        self.docs.retain(|d| {
            !(d.path.is_none() && d.buffer.len_bytes() == 0 && !d.dirty && !d.readonly && !d.locked)
        });
        if let Some(i) = keep_serial.and_then(|s| self.docs.iter().position(|d| d.serial == s)) {
            self.active = i;
        } else {
            self.active = self.active.min(self.docs.len().saturating_sub(1));
        }
    }

    /// Eagerly create a real root-level `未命名.md` and open it. Used only for first-entry/new-project bootstrap
    /// and explicit sidebar "new file" style paths. User-facing new-tab actions use the temp-document flow below.
    fn create_project_untitled_eager(&mut self) {
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else { return; };
        self.clear_ime();
        let path = Self::unique_untitled_path(&root, "未命名");
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(f) => {
                drop(f);
                self.purge_empty_untitled_placeholders();
                crate::sidebar::actions::rescan_project(self);
                self.open_file_tab_raw(path);
                self.sidebar_nav_swap = None;
            }
            Err(e) => {
                if self.docs.is_empty() { self.reset_project_empty(); }
                self.last_error = Some(format!("新建文件失败（{}）：{e}", path.display()));
            }
        }
    }

    /// 新标签统一入口：和文件模式一致，先在内存里创建临时稿（path=None），不立刻写盘。
    /// 工程模式下首次保存（Ctrl+S / 关闭确认选保存）会直接落盘到工程根的唯一 `未命名*.md`，不必再选位置。
    pub fn new_doc(&mut self) {
        if self.project.is_some() {
            // Drop only old virtual placeholders (welcome ghost / empty-project sentinel); keep other real or temp tabs.
            let keep = self.docs.get(self.active).map(|d| d.serial);
            self.docs.retain(|d| !(d.path.is_none() && (d.show_welcome || d.project_empty)));
            self.active = keep.and_then(|s| self.docs.iter().position(|d| d.serial == s)).unwrap_or_else(|| self.active.min(self.docs.len().saturating_sub(1)));
        }
        let n = self.docs.iter().filter(|d| d.path.is_none() && !d.project_empty).count();
        let mut doc = Document::untitled(self.lang);
        doc.show_welcome = false;
        if n > 0 {
            doc.title = format!("{} {}.md", i18n::t(self.lang, Key::Untitled), n);
        }
        self.clear_ime();
        self.docs.push(doc);
        self.active = self.docs.len() - 1;
        self.sidebar_nav_swap = None;
        self.sync_sidebar_selected_to_active();
    }

    /// 编辑菜单 / Ctrl+Z 共用：有文件删除撤销缓冲时先撤销删除，否则撤销当前文稿编辑。
    pub fn undo_last(&mut self) {
        if self.deleted_file_undo.is_some() {
            let _ = self.undo_file_delete();
        } else {
            self.doc_mut().undo();
        }
    }

    /// 撤销最近一次文件模式普通删除：用原字节在原路径 create_new 写回（绝不覆盖同名新文件），成功后重新打开该文件。
    /// 失败保留撤销缓冲并给出可见错误；没有撤销缓冲返回 false。
    pub fn undo_file_delete(&mut self) -> bool {
        let Some(u) = self.deleted_file_undo.take() else { return false };
        let zh = self.lang == Lang::Zh;
        if u.path.exists() {
            self.last_error = Some(if zh { "无法撤销删除：原位置已经有同名文件，没有覆盖它。".into() } else { "Couldn't undo delete: a file with that name already exists; it was not overwritten.".to_string() });
            self.deleted_file_undo = Some(u);
            return false;
        }
        let res = (|| -> std::io::Result<()> {
            if let Some(parent) = u.path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&u.path)?;
            f.write_all(&u.bytes)?;
            f.sync_all().ok();
            Ok(())
        })();
        match res {
            Ok(()) => {
                self.last_error = None;
                self.sidebar.invalidate();
                self.open_path(u.path.clone());
                self.sidebar.toast(if zh { "已撤销删除，文件已恢复".to_string() } else { "Delete undone; file restored".to_string() }, self.ui_now);
                true
            }
            Err(e) => {
                self.last_error = Some(if zh { format!("撤销删除失败：{e}") } else { format!("Couldn't undo delete: {e}") });
                self.deleted_file_undo = Some(u);
                false
            }
        }
    }

    /// 让当前活动文档成为可直接书写的空白未命名稿（清欢迎页）：新建工程成功 / 打开无文档工程后调用。
    /// 当前若就是空白未命名草稿（欢迎起页或文件模式空白页）就原地复用，不再多开标签；否则新开一个并切过去。
    /// Project mode with no open tabs: one hidden in-memory placeholder keeps legacy `doc()` callers safe.
    /// No file is created until the user clicks +, double-clicks the empty editor, or starts typing.
    pub fn is_project_empty(&self) -> bool {
        self.project.is_some() && self.docs.len() == 1 && self.docs[0].project_empty
    }

    pub(crate) fn reset_project_empty(&mut self) {
        self.clear_ime();
        self.purge_empty_untitled_placeholders();
        if self.docs.is_empty() {
            let mut d = Document::untitled(self.lang);
            d.show_welcome = false;
            d.project_empty = true;
            self.docs.push(d);
            self.active = 0;
        }
        self.welcome = crate::ui::welcome::WelcomeState::default();
    }

    pub fn ensure_blank_editing_doc(&mut self) {
        use orditex_core::TextBuffer;
        // 工程模式：保持既有进入行为——直接在工程根创建真实未命名.md并打开（空工作区哨兵只用于用户清空标签后的状态）。
        if let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) {
            self.purge_empty_untitled_placeholders();
            let active_in_project = !self.docs.is_empty() && self.doc().path.as_ref().map(|p| p.starts_with(&root)).unwrap_or(false);
            if !active_in_project { self.create_project_untitled_eager(); }
            self.welcome = crate::ui::welcome::WelcomeState::default();
            return;
        }
        if self.docs.is_empty() {
            self.docs.push(Document::untitled(self.lang));
            self.active = 0;
        }
        let reuse = {
            let d = self.doc();
            d.path.is_none() && d.buffer.len_bytes() == 0 && !d.readonly && !d.locked
        };
        if reuse {
            self.clear_ime();
            let d = self.doc_mut();
            d.show_welcome = false;
            d.save_error = None;
            d.conflict = false;
            d.write_conflict = false;
        } else {
            self.new_doc();
        }
        self.welcome = crate::ui::welcome::WelcomeState::default();
    }

    /// 按配置执行启动行为（真实启动在有 CLI 显式参数时不调用；无头验收可直接调）。
    /// - Welcome：保持初始欢迎起页。
    /// - File：默认文件模式，直接一张空白未命名文档（非欢迎页、无工程）。
    /// - Project：优先打开最近的可读工程（最近列表按时间倒序，取第一个目录与 manifest 仍在的）；没有可用最近工程则打开新建工程对话框。
    pub fn apply_startup_mode(&mut self) {
        self.apply_startup_mode_inner(None);
    }

    /// 带 ctx 的真实启动入口：无最近工程时走原生新建工程目录选择器（不经旧自绘 L4）。
    pub fn apply_startup_mode_with_ctx(&mut self, ctx: &egui::Context) {
        self.apply_startup_mode_inner(Some(ctx));
    }

    fn apply_startup_mode_inner(&mut self, ctx: Option<&egui::Context>) {
        use crate::config::StartupMode;
        match self.config.startup() {
            StartupMode::Welcome | StartupMode::Unknown => {}
            StartupMode::File => {
                use orditex_core::TextBuffer;
                // 文件模式起页默认收起侧栏，像纯文本编辑器一样先给正文。
                self.sidebar_open = false;
                if self.doc().show_welcome && self.doc().buffer.len_bytes() == 0 {
                    self.clear_ime();
                    let d = self.doc_mut();
                    d.show_welcome = false;
                    d.dirty = false;
                } else if self.doc().path.is_some() || !self.doc().show_welcome {
                    // 已有用户文档/已经非欢迎页：不动它。
                } else {
                    self.ensure_blank_editing_doc();
                }
                self.welcome = crate::ui::welcome::WelcomeState::default();
            }
            StartupMode::Project => {
                if self.project.is_none() {
                    let found = self.recent.iter().find_map(|r| {
                        let p = std::path::PathBuf::from(&r.path);
                        if p.is_dir() && orditex_store::project::manifest_path(&p).is_file() { Some(p) } else { None }
                    });
                    if let Some(root) = found {
                        self.open_folder_path(&root);
                    } else if let Some(ctx) = ctx {
                        self.new_project(ctx);
                    } else {
                        // 兼容旧无 ctx 调用（仅个别旧单元夹具）；真实生产 new() 始终走上面的原生选择器。
                        self.open_new_project_dialog();
                    }
                } else {
                    self.ensure_blank_editing_doc();
                }
            }
        }
    }

    /// F-31：用内置模板新建一份可写的稿子。
    ///
    /// - 当前就是欢迎页那张空白草稿（`show_welcome` 且没有路径、没有内容）时**直接用它**，
    ///   不再多开一个标签；否则走 `new_doc()` 新开一个可编辑的未命名标签并切过去。
    /// - 文档 buffer 换成模板正文；`show_welcome = false`，滚动归零，撤销栈清空，
    ///   选区落在 H1 的占位词上（如「第一章 标题」的「标题」，见 `templates::caret_for`），
    ///   直接打字就换成你的题目；空白模板停在开头 0、无选区。
    /// - 标签名仍是「未命名.md」、`path` 仍是 `None`：还没有落盘，不伪装成某个文件；
    ///   `dirty = false` 是因为模板刚装入、还没有用户的改动；`disk_hash` 记的是模板正文的指纹，
    ///   所以编辑后再撤销回模板，脏点会灭（和保存过的文档同一套判定）。
    /// 欢迎页选择「新建文本」/ 直接在欢迎页键入：进入纯文件模式，丢掉任何残留的工程上下文
    /// （最近工程启动时可能还挂着 project），只保留一张新的未命名临时稿，不再落进工程。
    pub fn welcome_begin_file_mode(&mut self) {
        if self.stitch_dirty() {
            return;
        }
        self.stitch_reset_soft();
        let leaving_project = self.project.is_some();
        if leaving_project { self.save_session(); }
        self.project = None;
        if leaving_project { self.apply_view_prefs_for_current_mode(); }
        // 文件模式默认收起侧栏（标签栏最左的 › 按钮、Ctrl+B 或菜单仍可展开）。
        self.sidebar_open = false;
        self.clear_ime();
        self.docs = vec![Document::untitled(self.lang)];
        self.active = 0;
        self.sidebar.mode = Some(crate::sidebar::Mode::Files);
        self.sidebar.browse = None;
        self.sidebar.forward.clear();
        self.sidebar.expanded.clear();
        self.sidebar.invalidate();
        self.board.was_open = false;
        self.trash_confirm = None;
        self.welcome = crate::ui::welcome::WelcomeState::default();
    }

    pub fn new_doc_from_template(&mut self, kind: crate::templates::TemplateKind) {
        use crate::templates::TemplateKind;
        let lang = self.lang;
        let body = kind.body(lang);
        self.clear_ime();
        // 欢迎页那张空白草稿：直接续用；别的任何情况都新开一个标签（不动已有文档）
        let reuse = {
            let d = self.doc();
            d.show_welcome && d.path.is_none() && d.buffer.len_bytes() == 0 && !d.readonly && !d.locked
        };
        if !reuse {
            self.new_doc();
        }
        let (cursor, anchor) = kind.caret(lang);
        {
            let d = self.doc_mut();
            d.show_welcome = false;
            d.anchor = anchor;
            d.cursor = cursor.min(body.len());
            d.scroll = 0.0;
            d.dirty = false;
            d.save_error = None;
            d.conflict = false;
            d.write_conflict = false;
            d.spell_hits.clear();
            if kind != TemplateKind::Blank {
                d.buffer = DocBuffer::from_text(body.to_string());
                d.disk_hash = orditex_store::fnv1a64(body.as_bytes());
                d.disk_text_hash = None;
                d.undo = UndoStack::default();
            }
        }
        if kind != TemplateKind::Blank {
            // 模板里的 H1/H2 立刻进侧栏目录，不用等切一次标签
            self.refresh_toc();
        }
        // 欢迎页的滚动与热区属于上一份画面，离开就清掉
        self.welcome = crate::ui::welcome::WelcomeState::default();
    }

    pub fn close_active(&mut self) {
        self.clear_ime();
        // 走统一关闭流程：有未保存内容就先问（保存 / 不保存 / 取消）。
        // 以前这里是直接 `docs.remove`，最后一个标签还会被换成空白文档 —— 内容悄悄没了。
        self.close_tab_indices(&[self.active]);
    }

    /// Clear every tab through the normal dirty-document confirmation/save path.
    /// In project mode the final empty state stays on the project blank lobby (never falls back to Welcome).
    pub fn clear_tabs(&mut self) {
        if self.is_project_empty() || self.docs.is_empty() { return; }
        let victims: Vec<usize> = (0..self.docs.len()).collect();
        self.close_tab_indices(&victims);
    }

    /// 标签右键菜单：除 `keep` 之外全关（脏文档先落盘，落不下就留着）。
    pub fn close_tabs_except(&mut self, keep: usize) {
        let n = self.docs.len();
        if n < 2 {
            return;
        }
        let keep = keep.min(n - 1);
        let victims: Vec<usize> = (0..n).filter(|i| *i != keep).collect();
        self.close_tab_indices(&victims);
    }

    /// 标签右键菜单：关掉 `from` 右边的所有标签（含脏文档处理）。返回关了几个。
    pub fn close_tabs_right(&mut self, from: usize) -> usize {
        let n = self.docs.len();
        if from + 1 >= n {
            return 0;
        }
        let victims: Vec<usize> = ((from + 1)..n).collect();
        let before = n;
        self.close_tab_indices(&victims);
        before - self.docs.len()
    }

    /// 一批标签的关闭流程。**脏文档先保存**，保存失败（比如未命名）就留下，
    /// 绝不静默丢内容——右键菜单最容易误触，这里必须保守。
    pub(crate) fn close_tab_indices(&mut self, victims: &[usize]) {
        // 连续预览：待关的标签里有拼接预览时走专用闸门——脏则弹「保存写回来源 / 不保存丢弃 / 取消」，
        // 不脏则先摘掉预览再继续关其它普通标签（绝不走另存为，也不把合成缓冲当普通草稿保存）。
        if let Some(si) = victims.iter().copied().find(|&i| self.docs.get(i).map(|d| d.stitch.is_some()).unwrap_or(false)) {
            let others: Vec<u64> = victims
                .iter()
                .copied()
                .filter(|&i| i != si)
                .filter_map(|i| self.docs.get(i).map(|d| d.serial))
                .collect();
            if self.docs[si].dirty {
                self.stitch_pending = Some(crate::stitch::StitchPending::CloseDocs(others));
                self.close_confirm = Some(CloseIntent::StitchLeave);
                self.stitch_confirm_hits = crate::stitch::StitchConfirmHits::default();
                return;
            }
            self.stitch_remove_doc();
            self.stitch_clear_choice_state();
            let rest: Vec<usize> = others
                .iter()
                .filter_map(|s| self.docs.iter().position(|d| d.serial == *s))
                .collect();
            if !rest.is_empty() {
                self.close_tab_indices(&rest);
            }
            return;
        }
        // 有没保存的修改 → **先问**（保存 / 不保存 / 取消），别默默写盘也别默默丢。
        let dirty: Vec<usize> = victims
            .iter()
            .copied()
            .filter(|&i| self.docs.get(i).map(|d| d.dirty && !d.readonly).unwrap_or(false))
            .collect();
        if !dirty.is_empty() {
            self.close_victims = victims.to_vec();
            self.save_queue.clear();
            self.awaiting_save = None;
            self.close_confirm = Some(CloseIntent::Tabs);
            return;
        }
        self.remove_tabs(victims);
    }

    /// 真正把标签摘掉（关闭流程的最后一步，也可能是"不保存"的路径）
    fn remove_tabs(&mut self, victims: &[usize]) {
        let mut remove: Vec<usize> = Vec::new();
        let mut settle_err: Option<String> = None;
        for &i in victims {
            let Some(d) = self.docs.get_mut(i) else { continue };
            let unsaved = d.dirty && !d.save();
            if unsaved { continue; }
            // 正常关闭（含撤销回磁盘一致状态）也要收掉本次会话的 WAL 后缀；显式放弃走同一个入口。
            match d.io.discard_wal_session() {
                Ok(_) => remove.push(i),
                Err(e) => settle_err = Some(e),
            }
        }
        for &i in remove.iter().rev() {
            if i >= self.docs.len() { continue; }
            self.docs.remove(i);
            if self.active > i { self.active -= 1; }
            else if self.active == i { self.active = self.active.min(self.docs.len().saturating_sub(1)); }
        }
        if self.docs.is_empty() {
            if self.project.is_some() { self.reset_project_empty(); self.save_session(); }
            else { self.docs.push(Document::untitled(self.lang)); self.active = 0; }
        } else if self.project.is_some() { self.save_session(); }
        if let Some(e) = settle_err { self.last_error = Some(format!("有标签未关闭：{e}")); }
        self.sidebar_nav_swap = None;
    }

    /// 用户在关闭确认里明确选「不保存」：按文档收尾本次会话 WAL，成功才丢对象。
    /// 失败时保留该标签并走既有错误通道，不能把仍有恢复价值的记录删掉。
    pub fn discard_tabs_after_confirm(&mut self, victims: &[usize], quitting: bool, ctx: &egui::Context) -> bool {
        let mut remove: Vec<usize> = Vec::new();
        let mut settle_err: Option<String> = None;
        for &i in victims {
            let Some(d) = self.docs.get_mut(i) else { continue };
            match d.io.discard_wal_session() {
                Ok(_) => remove.push(i),
                Err(e) => settle_err = Some(e),
            }
        }
        for &i in remove.iter().rev() {
            if i >= self.docs.len() { continue; }
            self.docs.remove(i);
            if self.active > i { self.active -= 1; }
            else if self.active == i { self.active = self.active.min(self.docs.len().saturating_sub(1)); }
        }
        if self.docs.is_empty() {
            if self.project.is_some() { self.reset_project_empty(); }
            else { self.docs.push(Document::untitled(self.lang)); self.active = 0; }
        }
        // 明确放弃的标签不能继续躺在 workspace/session 的草稿里复活（即使还有其它标签保留）。
        if self.project.is_some() && self.hot_exit && !self.clear_writes_disabled { self.save_session(); }
        if let Some(e) = settle_err {
            self.last_error = Some(format!("有标签没有关闭：{e}"));
            return false;
        }
        if quitting { ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
        true
    }

    /// 退出前收尾所有不脏的文档：撤销回磁盘一致后的净零 WAL 不该留到下次启动。
    fn settle_clean_docs_for_quit(&mut self) -> bool {
        let mut err: Option<String> = None;
        for d in self.docs.iter_mut() {
            if !d.dirty { if let Err(e) = d.io.discard_wal_session() { err = Some(e); } }
        }
        for w in self.detached.iter_mut() {
            if !w.doc.dirty { if let Err(e) = w.doc.io.discard_wal_session() { err = Some(e); } }
        }
        if let Some(e) = err {
            self.last_error = Some(format!("退出前整理草稿日志失败：{e}"));
            return false;
        }
        true
    }

    /// 「要不要保存」的确认窗：保存 / 不保存（UI-28 删掉了「取消」）。
    ///
    /// 需求 A7.1：新建的是**临时**文档，真落盘只发生在用户明确保存（并选了路径）的时候。
    /// 所以关标签、关窗口都必须先问一次，绝不替用户决定。
    ///
    /// 画法在 `dialog.rs::draw_close_confirm`：它和原生文件对话框同属"关之前先问"，
    /// 但浮层本身是自绘的（不用 `egui::Window`，那套系统灰底和纸面配色不搭）。
    pub fn draw_close_confirm(&mut self, ctx: &egui::Context) {
        // 确认框在最高层：本帧键盘事件只交给它（Esc=取消关闭；IME 组合期间不响应）。
        self.replay_keys_for(ModalLayer::CloseConfirm, ctx);
        crate::dialog::draw_close_confirm(ctx, self);
    }

    /// 获准真正关闭主窗（仅供确认框的「不保存」等明确批准路径使用；一次性令牌）。
    pub fn approve_close_once(&mut self) { self.close_approved_for_quit = true; }

    /// 保存队列：有路径的直接存，没路径的切到它再弹「另存为」，队列空了才执行关闭动作。
    pub fn process_save_queue(&mut self, ctx: &egui::Context) {
        if self.close_confirm.is_some() || self.awaiting_save.is_some() {
            return;
        }
        let Some(intent) = self.pending_intent else { return };
        let Some(&i) = self.save_queue.last() else {
            // 队列跑完 → 真正关闭
            self.pending_intent = None;
            let victims = self.close_victims.clone();
            self.close_victims.clear();
            match intent {
                CloseIntent::Tabs => self.remove_tabs(&victims),
                CloseIntent::Quit => { self.close_approved_for_quit = true; ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
                // 拆窗那条路不走保存队列（见 `save_then_close_detached`）
                CloseIntent::Detached(vid) => self.close_detached_windows(ctx, &[vid]),
                // 拼接预览有自己的保存写回流程（stitch_prompt_save/discard），不进通用保存队列。
                CloseIntent::StitchLeave => {}
            }
            return;
        };
        if i >= self.docs.len() {
            self.save_queue.pop();
            return;
        }
        if self.docs[i].stitch.is_some() {
            if self.stitch_save_to_sources() {
                self.save_queue.pop();
            } else {
                self.pending_intent = None;
                self.save_queue.clear();
                if self.last_error.is_none() {
                    self.last_error = Some(if self.lang == Lang::Zh { "保存拼接预览失败，已取消关闭".into() } else { "Saving the stitched preview failed; close cancelled".to_string() });
                }
            }
        } else if self.docs[i].path.is_some() {
            let serial = self.docs[i].serial;
            if self.docs[i].save() {
                // 关闭队列里的保存也是正式保存入口：正文落盘后同步清单/侧栏字数，不能漏掉再关标签。
                self.sync_saved_doc_word_count_for(serial);
                self.save_queue.pop();
            } else {
                // 存不下来就别再往下走（否则用户以为保住了）
                self.pending_intent = None;
                self.save_queue.clear();
                self.last_error = Some(if self.lang == Lang::Zh {
                    "保存失败，已取消关闭".into()
                } else {
                    "Save failed; close cancelled".to_string()
                });
            }
        } else {
            // 临时稿：工程模式直接落盘到工程根的唯一未命名.md（不弹另存为）；文件模式仍让用户选保存位置。
            self.active = i;
            let serial = self.docs[i].serial;
            if let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) {
                self.awaiting_save = Some(i);
                let path = self.untitled_project_path(&root);
                if self.save_serial_as(serial, path) {
                    self.finish_main_queue_save(serial);
                } else {
                    self.cancel_main_close_queue();
                    if self.last_error.is_none() { self.last_error = Some("保存失败，已取消关闭".to_string()); }
                }
            } else {
                let name = Self::default_save_name(&self.docs[i]);
                if self.request_save_as(serial, SaveRequestPurpose::CloseMainQueue, name) {
                    self.awaiting_save = Some(i);
                    self.pending_dialog = Some(crate::dialog::Kind::SaveAs);
                }
            }
        }
    }

    /// 原生窗口标题：有工程时带上工程名，方便任务栏 / Alt+Tab 区分；始终以 `Orditex` 结尾以兼容单实例查找。
    pub fn window_title_for(&self, doc: &Document) -> String {
        let proj = self
            .project
            .as_ref()
            .map(|p| p.manifest().title.trim().to_string())
            .filter(|t| !t.is_empty());
        let doc_part = doc
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| if doc.stitch.is_some() { Some(doc.title.clone()) } else { None });
        match (doc_part, proj) {
            (Some(d), Some(pr)) => format!("{d} — {pr} — Orditex"),
            (None, Some(pr)) => format!("{pr} — Orditex"),
            (Some(d), None) => format!("{d} — Orditex"),
            (None, None) => "Orditex".to_string(),
        }
    }

    /// 第 `i` 个标签对应的磁盘路径（未命名 → None）
    pub fn tab_path_of(&self, i: usize) -> Option<std::path::PathBuf> {
        self.docs.get(i).and_then(|d| d.path.clone())
    }

    /// 在资源管理器里定位第 `i` 个标签的文件。返回是否成功拉起。
    pub fn reveal_tab(&mut self, i: usize) -> bool {
        let Some(p) = self.tab_path_of(i) else {
            self.last_error = Some(if self.lang == Lang::Zh {
                "这个标签还没保存过，没有文件可以定位".into()
            } else {
                "This tab has no file on disk yet".to_string()
            });
            return false;
        };
        let ok = std::process::Command::new("explorer")
            .arg(format!("/select,{}", p.display()))
            .spawn()
            .is_ok();
        if !ok {
            self.last_error = Some(format!("打不开资源管理器：{}", p.display()));
        }
        ok
    }

    /// 把第 `from` 个标签移到第 `to` 位（拖拽排序用）。
    /// 顺序计算交给 `ui::tabs::reorder`（纯函数，可单测），越界自动夹住。
    /// `active` **跟着文档走**：拖的若是当前标签，active 指到新位置；
    /// 拖的是别的标签，当前文档不变（索引按位移调整）——否则松手瞬间编辑器会跳到别人的文档上。
    pub fn move_tab(&mut self, from: usize, to: usize) {
        let len = self.docs.len();
        if len < 2 {
            return;
        }
        let order = crate::ui::tabs::reorder(len, from, to);
        if order.iter().copied().eq(0..len) {
            return; // 原地：什么都不用做
        }
        let active_new = order.iter().position(|&old| old == self.active).unwrap_or(0);
        let mut slots: Vec<Option<Document>> = self.docs.drain(..).map(Some).collect();
        for old in order {
            if let Some(d) = slots[old].take() {
                self.docs.push(d);
            }
        }
        self.active = active_new.min(self.docs.len().saturating_sub(1));
    }

    /// 导出当前文档为 docx / html / plain（弹框走后台线程，见 `dialog` 模块）
    pub fn export_as(&mut self, target: orditex_convert::Target, ctx: &egui::Context) {
        let kind = match target {
            orditex_convert::Target::Docx => crate::dialog::Kind::ExportWord,
            orditex_convert::Target::Html => crate::dialog::Kind::ExportHtml,
            _ => crate::dialog::Kind::ExportPlain,
        };
        crate::dialog::spawn(kind, ctx.clone());
    }

    /// 导出到指定路径（对话框回来之后走这里）
    pub fn export_to(&mut self, target: orditex_convert::Target, path: &std::path::Path) {
        // F-14：导出前先确保宽度覆盖是按当前工程读的（`.orditex/images.json`）
        self.sync_image_widths();
        let doc = self.doc();
        let md = doc.buffer.slice(0..doc.buffer.len_bytes()).to_string();
        // 有 docx 来源就用它当模板（导出后字体/字号/页面跟原文档一致）
        let opts = orditex_convert::DocxOptions {
            reference: doc.docx_source.clone(),
            base_dir: path.parent().map(|p| p.to_path_buf()),
            ..Default::default()
        };
        // F-14：图片按文档所在目录找；宽度覆盖用工程的；上限取正文列宽默认 640
        let images = orditex_convert::ImageExport::new(self.doc_base_dir())
            .with_widths(self.image_widths.clone())
            .with_max_width(640.0);
        match orditex_convert::export_with_images(&md, target, &opts, Some(&images)) {
            Ok(out) => {
                let bytes = match out {
                    orditex_convert::Exported::Docx(d) => d.bytes,
                    orditex_convert::Exported::Text(t) => t.into_bytes(),
                };
                match orditex_store::write_atomic(path, &bytes) {
                    Ok(_) => self.last_error = None,
                    Err(e) => self.last_error = Some(format!("写入失败：{e}")),
                }
            }
            Err(e) => self.last_error = Some(format!("导出失败：{e}")),
        }
    }

    /// 导入 docx → 新标签（弹框）
    pub fn import_docx(&mut self, ctx: &egui::Context) {
        crate::dialog::spawn(crate::dialog::Kind::ImportDocx, ctx.clone());
    }

    /// 导入指定 docx

    /// 「保存为项目」：把当前临时文档落到选定目录，然后把该目录当工程打开（A7.1 的第三个选项）。
    /// 侧栏重命名的唯一入口（UI 和测试都走这里）。
    ///
    /// 里面会改磁盘 + 改 manifest，并把「清单落盘失败」明确告诉用户（ST-17）。
    pub fn rename_entry(&mut self, key: &str, new_name: &str) {
        crate::sidebar::view::commit_rename(self, key, new_name);
    }

    pub fn save_into_project(&mut self, dir: &std::path::Path) {
        // STITCH-M03：菜单/命令「保存为项目」对拼接预览必须在任何写盘/切页前拒绝，保持 dirty 与可见引导。
        if self.stitch_refuse_foreign_save("保存为项目") { return; }
        let name = {
            let t = self.doc().title.trim().to_string();
            if t.contains('.') { t } else { format!("{t}.md") }
        };
        let name = if name.is_empty() { "未命名.md".to_string() } else { name };
        let path = dir.join(&name);
        let text = {
            use orditex_core::TextBuffer;
            self.doc().buffer.slice(0..self.doc().buffer.len_bytes()).to_string()
        };
        // 落盘走 `DocIo::save`：保编码（GBK 文档别悄悄转成 UTF-8）、保换行、原子替换、带空文件守卫。
        // 以前是 `std::fs::write(text.as_bytes())`：非原子、强制 UTF-8、无守卫（ST-12）。
        match self.doc_mut().io.save(&path, &text) {
            Ok(()) => {
                self.doc_mut().path = Some(path.clone());
                self.doc_mut().dirty = false;
                self.sidebar.browse = None;
                self.open_folder_path(dir);
                self.open_file_at(path);
                // 已打开到工程侧栏，结果直接可见，不再弹提示条。
            }
            Err(e) => self.last_error = Some(format!("{}", e)),
        }
    }

    pub fn import_docx_at(&mut self, path: &std::path::Path) {
        let path = path.to_path_buf();
        match orditex_convert::open(&path) {
            Ok(orditex_convert::Opened::Markdown(imported)) => {
                let mut doc = Document::untitled(self.lang);
                doc.title = path
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| doc.title.clone());
                doc.buffer = DocBuffer::from_text(imported.markdown);
                doc.recovered = true;
                // 记住来源：保存时写回这个 .docx（而不是在旁边生成同名 .md）。
                // 这就是"打开 docx → 改 → 存回 docx"的最小闭环：
                // 编辑的仍是 markdown（格式子集由转换器决定，超出的进降级报告）。
                doc.path = Some(path.clone());
                doc.docx_source = Some(path.clone());
                doc.io.refresh_stamp(&path);
                self.docs.push(doc);
                self.active = self.docs.len() - 1;
                // 导入降级报告：一行摘要进提示条，全文进"导入报告"窗口。
                // 之前报告算出来了却没人展示，用户看到的是"格式莫名其妙丢了"。
                if !imported.report.is_empty() {
                    let summary = imported.report.summary(if self.lang == Lang::Zh { "zh" } else { "en" });
                    self.import_report = Some((
                        doc_title_for_report(&path),
                        summary.clone(),
                        imported.report.to_text(),
                    ));
                    self.last_error = Some(summary);
                } else {
                    self.import_report = None;
                }
            }
            Ok(_) => self.last_error = Some("暂不支持该格式导入".into()),
            Err(e) => self.last_error = Some(format!("导入失败：{e}")),
        }
    }

    /// 侧栏扫盘用：工程根优先，其次当前文档所在目录
    pub fn sidebar_root(&self) -> Option<std::path::PathBuf> {
        if let Some(p) = &self.project {
            return Some(p.root().to_path_buf());
        }
        self.doc()
            .path
            .as_ref()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
    }

    /// 打开一个文件夹作为工作根。
    /// 有 `project.json` 就直接打开；**没有就建一个**——
    /// 用户验收 I-12 的原话是"不知道怎么用它当工程打开"，那就别让他知道。
    pub fn open_folder(&mut self, ctx: &egui::Context) {
        crate::dialog::spawn(crate::dialog::Kind::OpenFolder, ctx.clone());
    }

    /// 同上，但路径给定（菜单和测试都走这里）
    pub fn open_folder_path(&mut self, dir: &std::path::Path) {
        if has_orditex_metadata_component(dir) {
            let zh = self.lang == Lang::Zh;
            self.last_error = Some(if zh { format!("这是 .orditex 元数据目录或其中的路径，不是工程根：{}。没有改动任何文件。", dir.display()) } else { format!("That is a .orditex metadata folder or a path inside it, not a project root: {}. Nothing was changed.", dir.display()) });
            return;
        }
        if self.stitch_dirty() {
            self.last_error = Some(if self.lang == Lang::Zh {
                "拼接预览有未保存修改：请先保存（Ctrl+S）或关闭预览，再切换工程。".into()
            } else {
                "The stitched preview has unsaved changes. Save (Ctrl+S) or close it before switching projects.".to_string()
            });
            return;
        }
        let dir = dir.to_path_buf();
        let mut project = crate::sidebar::build::open_project(&dir);
        if project.is_none() {
            let title = dir
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "未命名工程".into());
            match orditex_store::Project::create(&dir, &title) {
                Ok(_) => project = crate::sidebar::build::open_project(&dir),
                Err(e) => self.last_error = Some(format!("建工程失败：{e}")),
            }
        }
        if let Some(p) = project.as_ref() {
            let new_root = p.root().to_path_buf();
            if !self.prepare_project_switch(&new_root) { return; }
        }
        self.stitch_reset_soft();
        let was_project = self.project.is_some();
        self.project = project;
        if self.project.is_some() != was_project || self.project.is_some() { self.apply_view_prefs_for_current_mode(); }
        if self.project.is_some() {
            // 工程主页从最近工程启动时会先带着欢迎占位稿进来：打开真实工程文档前把内存占位稿清掉，
            // 否则会是「幽灵未命名.md + 真实文件」两个同名标签。
            self.purge_empty_untitled_placeholders();
        }
        self.sidebar.mode = Some(if self.project.is_some() {
            crate::sidebar::Mode::Binder
        } else {
            crate::sidebar::Mode::Files
        });
        self.sidebar.expanded.clear();
        self.sidebar.invalidate();
        if self.project.is_some() {
            // Restore this project's own last workspace (tabs/active position/sidebar expansion).
            let had_workspace = self.hot_exit && crate::session::load_workspace(&dir).is_some();
            let restored = if self.hot_exit { self.restore_session(&dir) } else { 0 };
            if restored == 0 {
                if had_workspace {
                    self.reset_project_empty();
                } else {
                    self.sidebar_open = true;
                    self.sidebar.expanded.clear();
                    self.sidebar.scroll = 0.0;
                    let first_doc = self.project.as_ref().and_then(|p| {
                        let root_dir = p.root().to_path_buf();
                        p.docs().into_iter().find(|rel| !orditex_store::project::is_archived_path(rel) && root_dir.join(rel).is_file()).map(|rel| (root_dir, rel))
                    });
                    if let Some((root_dir, rel)) = first_doc { self.open_file_tab_raw(root_dir.join(rel)); } else { self.ensure_blank_editing_doc(); }
                }
            }
        } else if let Ok(rd) = std::fs::read_dir(&dir) {
            // Folder failed to become a project: keep old plain-folder fallback of opening its first text file.
            let mut files: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
            files.sort();
            if let Some(f) = files.into_iter().find(|p| matches!(p.extension().and_then(|e| e.to_str()), Some("md") | Some("markdown") | Some("txt"))) { self.open_file_tab_raw(f); }
        }
        self.refresh_project_lock_bindings();
        self.touch_recent();
        if self.project.is_some() && self.hot_exit { self.save_session(); }
    }

    /// 启动一个原生文件对话框（生产走后台 rfd 线程；无头可用 `native_dialog_test` 注入同路径结果）。
    pub fn launch_native_dialog(&mut self, kind: crate::dialog::Kind, ctx: &egui::Context) {
        if let Some((k, picked)) = self.native_dialog_test.take() {
            if k == kind {
                // 注入结果直接走与 poll 相同的业务落点；不写进程全局 SLOT，避免同进程并行测试互相串结果。
                match &kind {
                    crate::dialog::Kind::NewProjectParent { .. } => {
                        if let Some(parent) = picked { self.begin_new_project_in_parent(&parent); }
                        return;
                    }
                    crate::dialog::Kind::OpenProjectFolder { .. } => {
                        if let Some(path) = picked { self.open_existing_project_at(&path); }
                        return;
                    }
                    _ => { crate::dialog::inject_result(kind, picked, ctx); return; }
                }
            }
            self.native_dialog_test = Some((k, picked));
        }
        crate::dialog::spawn(kind, ctx.clone());
    }

    /// 新建工程（r2 精致自绘回归）：菜单/palette/欢迎/启动无最近统一打开单层 L4 `open_new_project_dialog`。
    /// 建一个需验证命名/不能嵌套的 Orditex 工程由软件自己完成，不再先调原生 pick_folder/Save；
    /// 原生对话框只负责「打开已存在对象」与 L4 内次级「选择其他位置…」仅选父目录。
    pub fn new_project(&mut self, ctx: &egui::Context) {
        self.open_new_project_dialog();
        ctx.request_repaint();
    }

    /// 打开已有工程：原生选文件夹。必须真的含 `.orditex/project.json`；否则明确提示不是工程，绝不走 create、不碰磁盘。
    pub fn open_project_prompt(&mut self, ctx: &egui::Context) {
        let zh = self.lang == Lang::Zh;
        self.launch_native_dialog(crate::dialog::Kind::OpenProjectFolder { zh }, ctx);
    }

    /// 原生选中目录后的「打开已有工程」落点（不新建、不破坏）。返回是否成功。
    pub fn open_existing_project_at(&mut self, dir: &std::path::Path) -> bool {
        let zh = self.lang == Lang::Zh;
        if has_orditex_metadata_component(dir) {
            self.last_error = Some(if zh { format!("这是 .orditex 元数据目录或其中的路径，不是工程根：{}。没有改动任何文件。", dir.display()) } else { format!("That is a .orditex metadata folder or a path inside it, not a project root: {}. Nothing was changed.", dir.display()) });
            return false;
        }
        if !orditex_store::project::manifest_path(dir).exists() {
            self.last_error = Some(if zh {
                format!("这不是 Orditex 工程：{} 里没有 .orditex/project.json。没有新建或改动任何文件。", dir.display())
            } else {
                format!("This isn't a Orditex project: no .orditex/project.json in {}. Nothing was created or changed.", dir.display())
            });
            return false;
        }
        match orditex_store::Project::open(dir) {
            Ok(mut p) => {
                // 重开工程是明确的同步点：外部/CLI 已改过正文时，manifest 里的旧字数不能继续冒充当前值。
                // 只从磁盘重算元数据，不写正文、不建快照；缺失/超大文件保留未知旧值。
                let mut words_err: Option<String> = None;
                if p.refresh_word_counts() > 0 {
                    if let Err(e) = p.save_if_dirty() {
                        words_err = Some(if zh { format!("工程已打开，但刷新字数索引失败：{e}") } else { format!("Project opened, but refreshing word-count metadata failed: {e}") });
                    }
                }
                let ok = self.attach_opened_project(p);
                if ok { if let Some(e) = words_err { self.last_error = Some(e); } }
                ok
            }
            Err(e) => {
                self.last_error = Some(if zh { format!("打开工程失败：{e}") } else { format!("Could not open project: {e}") });
                false
            }
        }
    }

    /// PROJ-M05：切入另一个工程前的事务性准备。新工程根之外的干净旧标签关闭；有未保存修改的旧稿或拆窗则拒绝切换并保留原状。
    /// 同工程重开不清理。返回 true 才允许替换 `self.project`。同时清空侧栏 Files 浏览/前进历史/菜单/重命名/拖拽/确认等跨工程投影状态。
    fn prepare_project_switch(&mut self, new_root: &std::path::Path) -> bool {
        let same = self.project.as_ref().map(|p| p.root() == new_root).unwrap_or(false);
        if same { return true; }
        let zh = self.lang == Lang::Zh;
        if !self.detached.is_empty() {
            self.last_error = Some(if zh { "还有拆出的独立窗口：请先保存并关闭它们，再切换工程。当前工程与标签保持不变。".to_string() } else { "There are detached windows. Save and close them before switching projects; nothing was changed.".to_string() });
            return false;
        }
        let dirty_foreign: Vec<String> = self.docs.iter().filter(|d| d.dirty && d.path.as_deref().map(|p| Self::rel_in_project(new_root, p).is_none()).unwrap_or(true)).map(|d| if d.title.is_empty() { if zh { "未命名".into() } else { "Untitled".into() } } else { d.title.clone() }).collect();
        if !dirty_foreign.is_empty() {
            self.last_error = Some(if zh { format!("无法切换工程：还有未保存的旧稿/草稿（{}）。请先保存或关闭它们；当前工程、标签与磁盘均未改动。", dirty_foreign.join("、")) } else { format!("Cannot switch projects while these old drafts have unsaved changes: {}. Save or close them first; nothing was changed.", dirty_foreign.join(", ")) });
            return false;
        }
        // Persist the outgoing project (tabs + its window geometry) before switching away.
        self.save_session();
        // 事务前置全部通过：关闭不属于新工程根的干净旧标签/预览；只保留新根内的有效已开本。
        self.docs.retain(|d| d.stitch.is_none() && d.path.as_deref().map(|p| Self::rel_in_project(new_root, p).is_some()).unwrap_or(false));
        // attach/视觉偏好应用期间必须始终有活动 Document；空工程随后由 ensure_blank_editing_doc 换成工程内真实空白稿。
        if self.docs.is_empty() { self.docs.push(Document::untitled(self.lang)); self.active = 0; } else { self.active = self.active.min(self.docs.len() - 1); }
        self.last_active = usize::MAX;
        self.sidebar.selected = None; self.sidebar.renaming = None; self.sidebar.rename_blurred = false; self.sidebar.rename_focused = false;
        self.sidebar.last_click_key.clear(); self.sidebar.last_click_at = -10.0; self.sidebar.drag = None; self.sidebar.drag_ghost_rect = None;
        self.sidebar.row_bar_hit = None; self.sidebar.row_icon_hit = None; self.sidebar.tail_pressed = None; self.sidebar.toast = None;
        self.sidebar.scroll = 0.0; self.sidebar.menu = None; self.sidebar.menu_hits = None; self.sidebar.confirm = None; self.sidebar.confirm_hits = None;
        self.sidebar.stitch_selected.clear(); self.sidebar.stitch_base = None; self.sidebar.stitch_badges.clear(); self.sidebar.stitch_notice = None;
        self.sidebar.pending_rows = None; self.sidebar.rows.clear(); self.sidebar.row_hits.clear(); self.sidebar.tail_hits.clear();
        self.sidebar.browse = None; self.sidebar.forward.clear();
        true
    }

    fn attach_opened_project(&mut self, p: orditex_store::Project) -> bool {
        if self.stitch_dirty() {
            self.last_error = Some(if self.lang == Lang::Zh {
                "拼接预览有未保存修改：请先保存（Ctrl+S）或关闭预览，再切换工程。".into()
            } else {
                "The stitched preview has unsaved changes. Save (Ctrl+S) or close it before switching projects.".to_string()
            });
            return false;
        }
        let root_dir = p.root().to_path_buf();
        if !self.prepare_project_switch(&root_dir) { return false; }
        self.stitch_reset_soft();
        let first_doc = p.docs().into_iter().find(|rel| !orditex_store::project::is_archived_path(rel) && root_dir.join(rel).is_file());
        let entering_project = self.project.is_none();
        self.project = Some(p);
        if entering_project { self.apply_view_prefs_for_current_mode(); }
        // 从欢迎页/最近工程/原生打开进入工程时，先清掉内存里的空白欢迎占位稿；
        // 否则打开首个真实文档后会留下「幽灵未命名.md」在第一格（用户反馈复现）。
        self.purge_empty_untitled_placeholders();
        self.last_error = None;
        self.sidebar.browse = None;
        self.sidebar.forward.clear();
        self.sidebar.selected = None;
        self.sidebar.mode = Some(crate::sidebar::Mode::Binder);
        self.sidebar.expanded.clear();
        self.sidebar.invalidate();
        self.sidebar_open = true; // default for a project with no saved workspace yet
        self.board.was_open = false;
        self.sidebar.trash_reveal = false;
        self.trash_confirm = None;
        // Entering/creating a project restores its last workspace if present; otherwise it starts as an
        // empty workspace (tab bar with +, blank editor; double-click blank editor to create 未命名.md).
        let had_workspace = self.hot_exit && crate::session::load_workspace(&root_dir).is_some();
        let restored = if self.hot_exit { self.restore_session(&root_dir) } else { 0 };
        if restored == 0 {
            if had_workspace {
                // The user's last saved project workspace was explicitly empty: stay in empty project lobby.
                self.reset_project_empty();
            } else {
                // First open / legacy project: keep established first-doc or real untitled.md behavior.
                self.sidebar_open = true;
                self.sidebar.expanded.clear();
                self.sidebar.scroll = 0.0;
                if let Some(rel) = first_doc { self.open_file_tab_raw(root_dir.join(rel)); } else { self.ensure_blank_editing_doc(); }
            }
        }
        self.refresh_project_lock_bindings();
        self.touch_recent();
        if self.hot_exit { self.save_session(); }
        true
    }

    /// 批 C：原生 pick_folder 返回父目录 P 后的入口。只校验父目录，自动命名/冲突确认均由应用处理，零误入旧目录。
    pub fn begin_new_project_in_parent(&mut self, parent: &std::path::Path) {
        let zh = self.lang == Lang::Zh;
        if !parent.is_dir() {
            self.last_error = Some(if zh { format!("保存位置不存在或不是文件夹：{}。没有创建任何文件。", parent.display()) } else { format!("The save location doesn't exist or isn't a folder: {}. Nothing was created.", parent.display()) });
            return;
        }
        if has_orditex_metadata_component(parent) {
            self.last_error = Some(if zh { format!("不能在 .orditex 元数据目录里新建工程：{}。没有创建或改动任何文件。", parent.display()) } else { format!("Can't create a project inside a .orditex metadata folder: {}. Nothing was created or changed.", parent.display()) });
            return;
        }
        let enclosing = if orditex_store::project::manifest_path(parent).exists() { Some(parent.to_path_buf()) } else { enclosing_project_root_for_target(parent) };
        if let Some(root) = enclosing {
            self.last_error = Some(if zh { format!("所选位置已经在工程 {} 内部（不能把工程根或它的子目录当成新工程保存位置）。请选工程外的文件夹。", root.display()) } else { format!("The chosen location is already inside the project {} (neither its root nor a subfolder can hold a new project). Choose a folder outside it.", root.display()) });
            return;
        }
        let default_name = crate::dialog::new_project_default_basename(zh).to_string();
        let direct = parent.join(&default_name);
        if std::fs::symlink_metadata(&direct).is_err() {
            match self.create_named_project_in(parent, &default_name) {
                Ok(true) => { self.new_project_confirm = None; return; }
                Ok(false) => {} // 竞争：刚被占用，进入冲突确认
                Err(e) => { self.last_error = Some(e); return; }
            }
        }
        self.offer_new_project_collision(parent, &default_name);
    }

    /// 第一个可用编号候选：中文（1）（2）…全角，英文 (1)(2)… 半角；文件或目录占用都跳过。
    fn next_numbered_project_candidate(parent: &std::path::Path, zh: bool) -> Option<String> {
        for n in 1..=9999u32 {
            let name = crate::ui::new_project::numbered_project_basename(zh, n);
            if std::fs::symlink_metadata(parent.join(&name)).is_err() { return Some(name); }
        }
        None
    }

    fn offer_new_project_collision(&mut self, parent: &std::path::Path, blocked: &str) {
        let zh = self.lang == Lang::Zh;
        let Some(candidate) = Self::next_numbered_project_candidate(parent, zh) else {
            self.last_error = Some(if zh { "同名工程太多，找不到可用编号。没有创建任何文件。".into() } else { "Too many same-named projects; no free numbered name was found. Nothing was created.".to_string() });
            return;
        };
        self.new_project_confirm = Some(crate::ui::new_project::NewProjectConfirm { parent: parent.to_path_buf(), blocked_name: blocked.to_string(), candidate_name: candidate, notice: None, panel: egui::Rect::NOTHING, ok_hit: egui::Rect::NOTHING, cancel_hit: egui::Rect::NOTHING, x_hit: egui::Rect::NOTHING, open_existing_hit: egui::Rect::NOTHING });
    }

    /// 原子 reservation：create_dir Ok 才 Project::create 并 attach；Ok(false)=候选刚被占用（竞争），Err=可见错误且清掉半截空目录。
    fn create_named_project_in(&mut self, parent: &std::path::Path, name: &str) -> Result<bool, String> {
        let zh = self.lang == Lang::Zh;
        let path = parent.join(name);
        match std::fs::create_dir(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(false),
            Err(e) => {
                // 可能是父目录在确认期间消失/只读：明确报错零文件残留（create_dir 失败本身没建东西）。
                return Err(if zh { format!("新建工程失败：{}", if path.parent().map(|p| p.is_dir()).unwrap_or(false) { format!("{e}") } else { "所选文件夹已不存在".into() }) } else { format!("Could not create project: {e}") });
            }
        }
        let title = project_title_from_folder(&path);
        let title = if title.is_empty() { if zh { "未命名工程".into() } else { "Untitled project".into() } } else { title };
        match orditex_store::Project::create(&path, &title) {
            Ok(p) => { if self.attach_opened_project(p) { Ok(true) } else { let _ = std::fs::remove_dir_all(&path); Ok(false) } }
            Err(e) => { let _ = std::fs::remove_dir(&path); Err(if zh { format!("新建工程失败：{e}") } else { format!("Could not create project: {e}") }) }
        }
    }

    /// L4 确认「新建为 候选」：重新检查占用；如果候选刚被占，不覆盖，更新为下一个编号并让用户再次确认。
    pub fn confirm_new_project_candidate(&mut self) {
        let zh = self.lang == Lang::Zh;
        let Some(mut st) = self.new_project_confirm.clone() else { return };
        let Some(cand) = Self::next_numbered_project_candidate(&st.parent, zh) else {
            self.new_project_confirm = None;
            self.last_error = Some(if zh { "同名工程太多，找不到可用编号。没有新建任何工程。".into() } else { "Too many same-named projects; no free numbered name was found. Nothing was created.".to_string() });
            return;
        };
        if cand != st.candidate_name {
            st.notice = Some(if zh { format!("刚才建议的名称刚被占用，已更新为 {cand}；旧工程和文件夹没有被改动，请再次确认。") } else { format!("The suggested name was just taken. Updated to {cand}; the existing folder was left untouched. Please confirm again.") });
            st.candidate_name = cand;
            self.new_project_confirm = Some(st);
            return;
        }
        match self.create_named_project_in(&st.parent, &cand) {
            Ok(true) => { self.new_project_confirm = None; }
            Ok(false) => {
                // 计算与 create_dir 之间被抢：立即更新下一个候选，保持确认框不覆盖。
                let Some(next) = Self::next_numbered_project_candidate(&st.parent, zh) else { self.new_project_confirm = None; self.last_error = Some(if zh { "候选名称刚被占用，且找不到下一个可用编号。没有新建任何工程。".into() } else { "The candidate was just taken and no next free name exists. Nothing was created.".to_string() }); return; };
                st.notice = Some(if zh { format!("刚才建议的名称刚被占用，已更新为 {next}；旧工程和文件夹没有被改动，请再次确认。") } else { format!("The suggested name was just taken. Updated to {next}; the existing folder was left untouched. Please confirm again.") });
                st.candidate_name = next;
                self.new_project_confirm = Some(st);
            }
            Err(e) => { self.new_project_confirm = None; self.last_error = Some(e); }
        }
    }

    /// 新建工程底层落点（原生 Save File 返回值经 `normalize_new_project_target` 后进来）：
    /// - 无 `.orditex` 后缀自动补；目标目录标题去掉 `.orditex`；
    /// - 目标不存在才 `create_dir` + `Project::create`；绝不把已有 manifest/普通目录暗地打开或转换；
    /// - `.orditex` 元数据目录/其中路径、任一工程祖先内部、父目录为 `.orditex` → 明确错误且零副作用。
    pub fn new_project_at(&mut self, selected: &std::path::Path) {
        let zh = self.lang == Lang::Zh;
        let dir = normalize_new_project_target(selected);
        let err = |app: &mut Self, msg: String| { app.last_error = Some(msg); };
        if has_orditex_metadata_component(selected) || has_orditex_metadata_component(&dir) {
            err(self, if zh { format!("不能在 .orditex 元数据目录里新建工程：{}。没有创建或改动任何文件。", dir.display()) } else { format!("Can't create a project inside a .orditex metadata folder: {}. Nothing was created or changed.", dir.display()) });
            return;
        }
        if orditex_store::project::manifest_path(&dir).exists() {
            err(self, if zh { format!("这里已经是一个 Orditex 工程：{}。不会覆盖或重复新建；要打开请用「打开工程…」。", dir.display()) } else { format!("A Orditex project already exists here: {}. It was not overwritten; use Open project to open it.", dir.display()) });
            return;
        }
        if dir.exists() {
            err(self, if zh { format!("目标已存在：{}。不会覆盖或把已有目录暗地转换成工程，请换个名字。", dir.display()) } else { format!("The target already exists: {}. Nothing was overwritten or converted into a project; choose another name.", dir.display()) });
            return;
        }
        if let Some(root) = enclosing_project_root_for_target(&dir) {
            err(self, if zh { format!("所选位置已经在工程 {} 内部，不能在工程里再新建工程。请选工程外的文件夹。", root.display()) } else { format!("The chosen location is inside the project {}. Projects can't be nested inside another project; choose a folder outside it.", root.display()) });
            return;
        }
        let mut title = project_title_from_folder(&dir);
        if title.is_empty() { title = if zh { "未命名工程".into() } else { "Untitled project".into() }; }
        if let Err(e) = std::fs::create_dir(&dir) {
            err(self, if zh { format!("新建工程失败：没能创建 {}（{e}）。没有改动任何已有文件。", dir.display()) } else { format!("Could not create the project folder {}: {e}. Nothing else was changed.", dir.display()) });
            return;
        }
        match orditex_store::Project::create(&dir, &title) {
            Ok(p) => { if !self.attach_opened_project(p) { let _ = std::fs::remove_dir_all(&dir); } },
            Err(e) => {
                // 目标目录是本次 create_dir 成功新建的，创建失败时连同可能的半截 .orditex 元数据一并回滚，绝不碰旧目录。
                let _ = std::fs::remove_dir_all(&dir);
                err(self, if zh { format!("新建工程失败：{e}") } else { format!("Could not create project: {e}") });
            }
        }
    }

    pub fn open_path(&mut self, path: std::path::PathBuf) {
        self.open_file_tab_raw(path);
    }

    /// 窗口边缘热区：改光标，按下时把 resize 交给系统（ViewportCommand::BeginResize）
    fn handle_resize(&mut self, ctx: &egui::Context) {
        let screen = ctx.screen_rect();
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
        if self.menu_open.is_some() || !self.sidebar_open && pos.x < 16.0 {
            return;
        }
        let e = 8.0;
        let left = pos.x < screen.left() + e;
        let right = pos.x > screen.right() - e;
        let top = pos.y < screen.top() + e;
        let bottom = pos.y > screen.bottom() - e;

        use egui::viewport::ResizeDirection as D;
        let dir = match (left, right, top, bottom) {
            (true, _, true, _) => Some(D::NorthWest),
            (_, true, true, _) => Some(D::NorthEast),
            (true, _, _, true) => Some(D::SouthWest),
            (_, true, _, true) => Some(D::SouthEast),
            (true, _, _, _) => Some(D::West),
            (_, true, _, _) => Some(D::East),
            (_, _, true, _) => Some(D::North),
            (_, _, _, true) => Some(D::South),
            _ => None,
        };
        if std::env::var("ORDITEX_RESIZE_LOG").is_ok() {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-resize.log") {
                let _ = writeln!(f, "hot pos={:?} screen={:?} dir={:?}", pos, screen, dir);
            }
        }
        let Some(dir) = dir else { return };

        ctx.set_cursor_icon(match dir {
            D::NorthWest | D::SouthEast => egui::CursorIcon::ResizeNwSe,
            D::NorthEast | D::SouthWest => egui::CursorIcon::ResizeNeSw,
            D::West | D::East => egui::CursorIcon::ResizeHorizontal,
            D::North | D::South => egui::CursorIcon::ResizeVertical,
        });

        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
        }
    }

    /// 把刚打开的文档收进 app 之前，先把它的 WAL 锚到工程根（见 `DocIo::anchor_to_project`）。
    ///
    /// 不在工程里（单独打开一个 md/txt）：保持原样，WAL 就在文件旁边。
    fn anchor_doc_to_project(&self, doc: &mut Document) {
        let Some(path) = doc.path.clone() else { return };
        // 先认 app 打开着的工程；没有就从文件往上找 `.orditex/project.json`
        // （"双击工程里的一篇文档"这条路不会先打开工程）
        let root = self
            .project
            .as_ref()
            .map(|p| p.root().to_path_buf())
            .or_else(|| find_project_root(&path));
        let Some(root) = root else { return };
        if let Ok(rel) = path.strip_prefix(&root) {
            let rel = rel.to_string_lossy().replace('\\', "/");
            doc.io.anchor_to_project(&root, &rel);
        }
        // PROJ-M02：打开即按持久 manifest 回填锁定态（不依赖本次是否点过锁定）。
        let _ = self.bind_persisted_lock_to_doc(doc);
    }

    /// 路径相对工程根（`/` 分隔）；直接前缀失败时对两侧 canonicalize 再试，处理大小写/短长路径。
    pub(crate) fn rel_in_project(root: &std::path::Path, path: &std::path::Path) -> Option<String> {
        if let Ok(rel) = path.strip_prefix(root) { return Some(rel.to_string_lossy().replace('\\', "/")); }
        let cr = std::fs::canonicalize(root).ok()?; let cp = std::fs::canonicalize(path).ok()?;
        cp.strip_prefix(&cr).ok().map(|r| r.to_string_lossy().replace('\\', "/"))
    }

    /// 当前活动文档在侧栏里的 key：工程模式=工程相对路径（如 `设定/政府.md`）；
    /// 文件模式=相对当前浏览根（`sidebar.browse` / `sidebar_root`）的路径。
    /// 临时未落盘标签（`path == None`）返回 `None`——侧栏不存在它的行，不应残留选中项。
    pub fn sidebar_active_doc_key(&self) -> Option<String> {
        let doc = self.docs.get(self.active)?;
        let path = doc.path.as_deref()?;
        let root = match self.project.as_ref() {
            Some(p) => p.root().to_path_buf(),
            None => self.sidebar.browse.clone().or_else(|| self.sidebar_root())?,
        };
        Self::rel_in_project(&root, path)
    }

    /// 标签切换 / 新建临时标签后，把侧栏 `selected` 与活动文档对齐；活动标签未落盘则清空选中。
    pub fn sync_sidebar_selected_to_active(&mut self) {
        self.sidebar.selected = self.sidebar_active_doc_key();
    }

    /// PROJ-M02：给单个新打开/恢复的 Document 回填持久锁。工程已打开且路径在根内直接用内存 manifest；
    /// 纯文件模式或拆出恢复没有 project 时，从该文件所属工程磁盘 manifest 读取（不创建工程）。
    pub fn bind_persisted_lock_to_doc(&self, doc: &mut Document) -> bool {
        let Some(path) = doc.path.clone() else { return false };
        if let Some(p) = self.project.as_ref() {
            if let Some(rel) = Self::rel_in_project(p.root(), &path) { doc.locked = p.is_locked(&rel); return true; }
        }
        if let Some(root) = find_project_root(&path) {
            if let Some(rel) = Self::rel_in_project(&root, &path) {
                if let Ok(p) = orditex_store::Project::open(&root) { doc.locked = p.is_locked(&rel); return true; }
            }
        }
        false
    }

    /// 按当前工程 manifest 重新同步所有 doc/detached 的持久锁（会话恢复、工程切换后调用）。
    pub fn refresh_project_lock_bindings(&mut self) {
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else { return };
        for d in self.docs.iter_mut() {
            if let Some(rel) = d.path.as_deref().and_then(|p| Self::rel_in_project(&root, p)) {
                if let Some(p) = self.project.as_ref() { d.locked = p.is_locked(&rel); }
            }
        }
        for w in self.detached.iter_mut() {
            if let Some(rel) = w.doc.path.as_deref().and_then(|p| Self::rel_in_project(&root, p)) {
                if let Some(p) = self.project.as_ref() { w.doc.locked = p.is_locked(&rel); }
            }
        }
    }

    pub fn record_scroll_anchor(&mut self) {
        // 首选：编辑区上帧记下的**首个可见行号**（软换行下才准）。
        // 兜底：没画过正文（比如刚启动）时，按真实行高估一个。
        let line_no = match self.visible_first_line {
            Some(li) => li + 1,
            None => {
                let line_h = self.last_line_h.max(1.0);
                (self.doc().scroll / line_h).floor().max(0.0) as usize + 1
            }
        };
        let byte = self.doc().buffer.line_to_byte(line_no);
        self.scroll_anchor = byte;
    }

    /// 切显示档位（**唯一入口**）：先记锚点再切，保证还原时停在同一行。
    ///
    /// 以前状态栏 / 视图菜单 / 命令面板三个入口各写各的，其中两个连锚点都不记，
    /// 于是"从菜单切档视图乱跳"（审计报告的 A05/A06b）。
    pub fn cycle_render_mode(&mut self) {
        self.record_scroll_anchor();
        self.render_mode = self.render_mode.next();
        // 按当前工作模式（工程/文件）记住这一档并持久化。
        self.store_current_view_prefs();
    }

    /// 当前应使用哪一组视图偏好：有打开的工程 = 工程模式，其余（欢迎/文件/单开文档）= 文件模式。
    pub fn view_mode_project(&self) -> bool { self.project.is_some() }
    pub fn view_prefs_snapshot(&self) -> crate::config::ViewPrefs {
        crate::config::ViewPrefs { toolbar_open: self.toolbar_open, line_numbers: self.line_numbers, margin_guides: self.margin_guides, render_mode: match self.render_mode { orditex_syntax::RenderMode::Hidden => "hidden", orditex_syntax::RenderMode::All => "all", orditex_syntax::RenderMode::CursorLine => "cursor" }.to_string(), typewriter: self.typewriter, spell_on: self.spell_on }
    }
    /// 按当前模式套用独立视图偏好（不写盘）；切入工程/回到文件时调用。
    pub fn apply_view_prefs_for_current_mode(&mut self) {
        let p = self.config.effective_view_prefs(self.view_mode_project());
        self.toolbar_open = p.toolbar_open; self.line_numbers = p.line_numbers;
        self.margin_guides = p.margin_guides;
        self.render_mode = match p.normalized_render() { "hidden" => orditex_syntax::RenderMode::Hidden, "all" => orditex_syntax::RenderMode::All, _ => orditex_syntax::RenderMode::CursorLine };
        self.typewriter = p.typewriter; self.typewriter_seen = None;
        self.spell_on = p.spell_on; self.spell_stamp = (usize::MAX, u64::MAX);
        if !self.spell_on { self.doc_mut().spell_hits.clear(); }
    }
    /// 把当前运行时视图开关写回当前模式组并镜像旧字段；另一组不动。new_for_test persist_to_disk=false 仅改内存。
    pub fn store_current_view_prefs(&mut self) {
        let p = self.view_prefs_snapshot();
        self.config.store_view_prefs(self.view_mode_project(), p);
        self.persist_config();
    }
    pub fn toggle_toolbar_view(&mut self) { self.toolbar_open = !self.toolbar_open; self.store_current_view_prefs(); }
    pub fn toggle_line_number_view(&mut self) { self.line_numbers = !self.line_numbers; self.store_current_view_prefs(); }
    pub fn toggle_margin_guides_view(&mut self) { self.margin_guides = !self.margin_guides; self.store_current_view_prefs(); }
    /// 恢复默认页边距——**按当前编辑区（窗格）尺寸取对应档位的默认值**，不能一律写大窗默认：
    /// - 小窗（编辑区宽 `< 1200pt`，如 720×900 或内宽 1044 的日常窗）：`top = 0`、左右自动居中、`bottom = 100`；
    /// - 大窗（编辑区宽 `>= 1200pt`，如 1280×800/最大化）：`top = 35`、左右按断点自动居中、`bottom = 100`。
    /// 写回的 `config.page_margins` 是当前窗格这一档的默认（auto_x/auto_top 仍为 true，窗口再变会重新适配），
    /// 同时立即把运行时 `page_margins` 设为同一值，因此小窗里点重置不会闪成/存成大窗的 `top=35`。
    pub fn reset_page_margins(&mut self) {
        let d = crate::config::PageMargins::default();
        let r = self.last_editor_rect;
        let pane = if r.width() > 1.0 && r.height() > 1.0 {
            Some([r.width(), r.height()])
        } else {
            self.margin_pane_size.filter(|[w, h]| *w > 1.0 && *h > 1.0)
        };
        if let Some([pw, ph]) = pane {
            let m = d.fitted_for_pane(pw, ph);
            self.config.page_margins = m;
            self.page_margins = m;
            self.margin_pane_size = Some([pw, ph]);
        } else {
            // 还没画过编辑区（拿不到窗格尺寸）：先落默认基线，下一帧 sync 会按真实窗格重新取档。
            self.config.page_margins = d;
            self.page_margins = d;
            self.margin_pane_size = None;
        }
        self.persist_config();
    }

    /// 立即按给定窗格尺寸重算运行时显示边距（来自 `config.page_margins`），不回写配置、不写盘。
    pub fn refit_runtime_page_margins(&mut self, pane_w: f32, pane_h: f32) {
        if pane_w <= 1.0 || pane_h <= 1.0 { return; }
        self.page_margins = self.config.page_margins.fitted_for_pane(pane_w, pane_h);
        self.margin_pane_size = Some([pane_w, pane_h]);
    }

    /// 编辑器每帧开头同步：窗口尺寸 / 侧栏宽度变化（全屏↔小窗、最大化↔还原等）时按 `config.page_margins`
    /// 重新做被动适配（空间不足才向内挤压边距、保住正文版心大小）；拖动期间不打断手柄。
    /// 关键：只改 `self.page_margins`（运行时显示值），不改 `self.config.page_margins`（持久化设定值），
    /// 因此回到全屏/大窗时原设定自动恢复，也不会因窗口缩放污染 config.json。
    pub fn sync_page_margins_for_pane(&mut self, pane_w: f32, pane_h: f32) {
        if pane_w <= 1.0 || pane_h <= 1.0 { return; }
        if self.margin_drag.is_some() {
            self.margin_pane_size = Some([pane_w, pane_h]);
            return;
        }
        let changed_pane = match self.margin_pane_size {
            Some([pw, ph]) => (pw - pane_w).abs() > 0.5 || (ph - pane_h).abs() > 0.5,
            None => true,
        };
        if changed_pane {
            self.refit_runtime_page_margins(pane_w, pane_h);
        }
    }

    /// 首选项滑条手动改某条边的 px 参数：以当前屏幕显示值为基准改这一条（其余三边显示不跳变），
    /// 左/右改动会把 `auto_x` 切为 false（固定 px 模式）；上边距改动会把 `auto_top` 切为 false
    /// （固定手调上边距，不再随小窗/大窗取 0/35）；下边距改动不冻结上边距。立即同步运行时并持久化到 config.json。
    pub fn set_page_margin_manual(&mut self, edge: crate::ui::editor::MarginEdge, value: f32) {
        use crate::ui::editor::MarginEdge;
        let mut m = self.page_margins;
        let [pw, ph] = if self.last_editor_rect.width() > 1.0 && self.last_editor_rect.height() > 1.0 {
            [self.last_editor_rect.width(), self.last_editor_rect.height()]
        } else {
            self.margin_pane_size.unwrap_or([1280.0, 800.0])
        };
        match edge {
            MarginEdge::Left => { m.left = value; m.auto_x = false; }
            MarginEdge::Right => { m.right = value; m.auto_x = false; }
            MarginEdge::Top => { m.top = value; m.auto_top = false; }
            MarginEdge::Bottom => { m.bottom = value; }
        }
        m = m.clamped_hard_for_pane(pw.max(1.0), ph.max(1.0));
        self.page_margins = m;
        self.config.page_margins = m;
        if pw > 1.0 && ph > 1.0 { self.margin_pane_size = Some([pw, ph]); }
        self.persist_config();
    }

    /// 首选项切换「自动居中（Typora）」：开启时左右恢复 Typora 自动对称边距；关闭时回到手动 px 模式。
    pub fn set_page_margin_auto_x(&mut self, auto: bool) {
        self.config.page_margins.auto_x = auto;
        if self.last_editor_rect.width() > 1.0 && self.last_editor_rect.height() > 1.0 {
            self.refit_runtime_page_margins(self.last_editor_rect.width(), self.last_editor_rect.height());
        } else {
            self.page_margins.auto_x = auto;
            self.margin_pane_size = None;
        }
        self.config.page_margins.auto_x = auto;
        self.page_margins.auto_x = auto;
        self.persist_config();
    }
    pub fn toggle_spell_view(&mut self) {
        self.spell_on = !self.spell_on;
        if !self.spell_on { self.doc_mut().spell_hits.clear(); } else { self.spell_stamp = (usize::MAX, u64::MAX); }
        self.store_current_view_prefs();
    }

    /// 选中文本。隐藏标记档位下只返回可见文字（设计清单 U12）'
    pub fn selection_text(&self) -> Option<String> {
        let doc = self.doc();
        let (a, b) = doc.selection()?;
        if !matches!(self.render_mode, orditex_syntax::RenderMode::Hidden) {
            return Some(doc.buffer.slice(a..b).to_string());
        }
        let mut out = String::new();
        let start_line = doc.buffer.byte_to_line_col(a).map(|(l, _)| l).unwrap_or(1);
        let end_line = doc.buffer.byte_to_line_col(b).map(|(l, _)| l).unwrap_or(1);
        let mut st = orditex_syntax::highlight::State::default();
        let lines: Vec<String> = (start_line..=end_line).map(|n| doc.buffer.line(n).to_string()).collect();
        let refs: Vec<&str> = lines.iter().map(|s| s.as_str()).collect();
        // 跨行强调：与屏幕上同一套（隐藏档下复制的就是看到的字）
        let chain = orditex_syntax::emph::EmphChain::build(&refs, &vec![false; refs.len()]);
        for (idx, line_no) in (start_line..=end_line).enumerate() {
            let line = &lines[idx];
            let segs = orditex_syntax::segments::render_segments_link(
                line,
                true,
                false,
                orditex_syntax::highlight::Lang::Markdown,
                &mut st,
                chain.link(idx),
            );
            for seg in segs {
                out.push_str(&seg.text);
            }
            if line_no < end_line {
                out.push('\n');
            }
        }
        Some(out)
    }

    /// 拼写检查：内容变了才重扫（1MB 约 4ms，但没必要每帧跑）
    pub fn refresh_spell(&mut self) {
        if !self.spell_on {
            return;
        }
        // 大文件不查拼写：这一步要把全文复制成 String 再逐词查，
        // 20MB 的稿子每敲一个字都重来一次，卡顿就是这么来的。
        // 而且几十万行的日志上标红也没有任何意义。
        if self.doc().buffer.len_bytes() > SPELL_MAX_BYTES {
            if !self.doc().spell_hits.is_empty() {
                self.doc_mut().spell_hits.clear();
            }
            return;
        }
        let (len, stamp, text) = {
            let d = self.doc();
            let len = d.buffer.len_bytes();
            let stamp = (len, d.undo.depth() as u64);
            if stamp == self.spell_stamp {
                return;
            }
            (len, stamp, d.buffer.slice(0..len).to_string())
        };
        self.spell_stamp = stamp;
        let _ = len;
        let hits: Vec<(usize, usize)> = self
            .spell
            .check(&text)
            .into_iter()
            .map(|m| (m.start, m.end))
            .collect();
        self.doc_mut().spell_hits = hits;
    }

    // ---------------------------------------------------------------- 会话恢复

    /// 会话根目录：只有有效工程才写会话/工作区；纯文件模式不写会话（窗口几何在 config.json）。
    pub fn session_root(&self) -> Option<std::path::PathBuf> {
        self.project.as_ref().map(|p| p.root().to_path_buf())
    }

    /// Per-project window geometry. When a project becomes the active one, restore the geometry
    /// stored in its workspace (only when the preference is "save session and window layout").
    /// While a project is active, remember its last normal (non-maximized) main-window geometry.
    /// File-mode window geometry is global (any file / welcome window uses the same layout) and
    /// lives in config.json. Persist it only when the preference is "save session and window layout".
    pub fn persist_file_window_geometry(&mut self) {
        if !self.win_geom_file_ready || self.win_geom_owner.is_some() { return; }
        if !self.hot_exit || self.config.hot_exit != crate::config::HotExit::OnExitAndWindowClose { return; }
        let Some(g) = self.last_normal_geom else { return };
        let max = self.last_win_maximized;
        if self.config.file_window_geom == Some(g) && self.config.file_window_maximized == max { return; }
        self.config.file_window_geom = Some(g);
        self.config.file_window_maximized = max;
        self.persist_config();
    }

    /// Main-window layout: one geometry per project (stored in its workspace.json) and one global
    /// geometry for file mode (stored in config.json). Restored on entering the mode/project, only
    /// when the preference is "save session and window layout"; while active, its last normal
    /// (non-maximized) geometry is remembered every frame.
    pub fn track_project_window(&mut self, ctx: &egui::Context) {
        let root = self.project.as_ref().map(|p| p.root().to_path_buf());
        match root {
            Some(root) => {
                if self.win_geom_file_ready && self.win_geom_owner.is_none() {
                    // Leaving file mode for a project: keep the file-mode layout in config first.
                    self.persist_file_window_geometry();
                }
                if self.win_geom_owner.as_deref() != Some(root.as_path()) || self.win_geom_file_ready {
                    self.win_geom_file_ready = false;
                    self.win_geom_owner = Some(root.clone());
                    self.last_normal_geom = None;
                    self.last_win_maximized = false;
                    self.geom_apply_wait = 0;
                    self.pending_win_geom = None;
                    if self.hot_exit && self.config.hot_exit == crate::config::HotExit::OnExitAndWindowClose {
                        if let Some(sess) = crate::session::load_workspace(&root) {
                            if let Some(g) = sess.window_geom {
                                self.last_normal_geom = Some(g);
                                let max = sess.window_maximized.unwrap_or(false);
                                self.pending_win_geom = Some((g, max));
                                self.geom_apply_wait = 6;
                            }
                        }
                    }
                }
            }
            None => {
                if !self.win_geom_file_ready || self.win_geom_owner.is_some() {
                    // Leaving a project (or starting in file/welcome mode): switch to the global
                    // file-mode geometry stored in config.
                    self.win_geom_owner = None;
                    self.win_geom_file_ready = true;
                    self.last_normal_geom = None;
                    self.last_win_maximized = false;
                    self.geom_apply_wait = 0;
                    self.pending_win_geom = None;
                    if self.hot_exit && self.config.hot_exit == crate::config::HotExit::OnExitAndWindowClose {
                        if let Some(g) = self.config.file_window_geom {
                            self.last_normal_geom = Some(g);
                            let max = self.config.file_window_maximized;
                            self.pending_win_geom = Some((g, max));
                            self.geom_apply_wait = 6;
                        }
                    }
                }
            }
        }
        if let Some((g, max)) = self.pending_win_geom.take() {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(g[2].max(420.0), g[3].max(300.0))));
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(g[0], g[1])));
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(max));
            if max { self.maximized = true; self.maximize_cmd_grace = 4; }
        }
        if self.geom_apply_wait > 0 {
            self.geom_apply_wait -= 1;
            // Still record whether the restored window is maximized, but don't capture the
            // pre-restore geometry while the resize command is still in flight.
            if let Some(m) = ctx.input(|i| i.viewport().maximized) { self.last_win_maximized = m; }
            return;
        }
        let (inner, outer, vp_max) = ctx.input(|i| {
            let v = i.viewport();
            (v.inner_rect, v.outer_rect, v.maximized)
        });
        let max = vp_max.unwrap_or(self.maximized);
        self.last_win_maximized = max;
        if !max {
            if let (Some(inner), Some(outer)) = (inner, outer) {
                if inner.width().is_finite() && inner.height().is_finite() && inner.width() >= 420.0 && inner.height() >= 300.0 && inner.width() <= 20000.0 && inner.height() <= 20000.0 {
                    self.last_normal_geom = Some([outer.min.x, outer.min.y, inner.width(), inner.height()]);
                }
            }
        }
    }
    /// 把当前状态写成会话文件
    pub fn save_session(&mut self) {
        if self.clear_writes_disabled { return; }
        if !self.hot_exit {
            return;
        }
        let Some(root) = self.session_root() else { return };
        let mut tabs = Vec::with_capacity(self.docs.len() + self.detached.len());
        // 拆出去的文档也得存：不然关掉程序，那些窗口里的内容就没了
        for d in self.docs.iter().filter(|d| d.stitch.is_none()).chain(self.detached.iter().map(|w| &w.doc)) {
            if d.stitch.is_some() {
                continue;
            }
            // PROJ-M05：会话只能记录属于当前工程根的有效本；旧工程/外部标签与无路径孤稿绝不写进新工程会话。
            let Some(dpath) = d.path.as_ref() else { continue; };
            if Self::rel_in_project(&root, dpath).is_none() { continue; }
            let len = d.buffer.len_bytes();
            let dirty = d.dirty;
            // 草稿只在 dirty 且不太大时存（会话文件不能爆）
            let draft = if dirty && len <= crate::session::DRAFT_MAX_BYTES {
                Some(d.buffer.slice(0..len).to_string())
            } else {
                None
            };
            // **不要每 2 秒重读整篇**：10MB 的文档闲置 12 秒实测读盘 60MB（PF-03）。
            // 打开/保存时算一次、存在 Document 上，之后直接用。
            let base_hash = match (&d.path, d.disk_text_hash) {
                (Some(_), Some(h)) => Some(h),
                (Some(p), None) => std::fs::read(p).ok().map(|b| {
                    let t = orditex_store::encoding::decode(&b).text;
                    fnv1a64(&t)
                }),
                (None, _) => None,
            };
            tabs.push(crate::session::TabSnapshot {
                path: d
                    .path
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default(),
                title: d.title.clone(),
                cursor: d.cursor,
                scroll: d.scroll,
                dirty,
                draft,
                base_hash,
            });
        }
        // 拼接预览是临时标签、不进会话；活动下标折算成普通标签里的位置。
        let active_plain = self.docs.iter().take(self.active + 1).filter(|d| d.stitch.is_none()).count().saturating_sub(1).min(tabs.len().saturating_sub(1));
        let mut sidebar_expanded: Vec<String> = self.sidebar.expanded.iter().cloned().collect();
        sidebar_expanded.sort();
        // Window geometry is per project and only saved when the preference asks for layout.
        let geom_ok = self.config.hot_exit == crate::config::HotExit::OnExitAndWindowClose
            && self.win_geom_owner.as_deref() == Some(root.as_path());
        let (window_geom, window_maximized) = if self.project.is_some() {
            if geom_ok {
                (self.last_normal_geom, Some(self.last_win_maximized))
            } else {
                // Preserve whatever this project already stored.
                let old = crate::session::load_workspace(&root);
                (old.as_ref().and_then(|s| s.window_geom), old.as_ref().and_then(|s| s.window_maximized))
            }
        } else { (None, None) };
        let sess = crate::session::Session {
            tabs,
            active: active_plain,
            detached_geom: self.detached_geom,
            version: 1,
            sidebar_expanded,
            sidebar_open: Some(self.sidebar_open),
            sidebar_width: Some(self.sidebar_w),
            sidebar_scroll: Some(self.sidebar.scroll),
            window_geom,
            window_maximized,
        };
        let _ = crate::session::save(&root, std::process::id(), &sess, self.hot_exit);
        if self.project.is_some() {
            let _ = crate::session::save_workspace(&root, &sess);
        }
    }

    /// 启动时尝试恢复上次会话。返回恢复了几个标签。
    /// PROJ-M06：启动时先按旧会话恢复，再把显式请求的文件逐个补开（已在恢复集合里则复用），
    /// 返回恢复的会话标签数。调用方之后仍以请求文件为最终焦点，旧会话不可能覆盖它。
    pub fn restore_startup_session_with_requests(&mut self, root: &std::path::Path, requested: &[std::path::PathBuf]) -> usize {
        let n = self.restore_session(root);
        if n == 0 { return n; }
        for p in requested {
            let ext = p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
            if matches!(ext.as_str(), "epub" | "mobi" | "docx") { continue; } // 非文本由启动后的 open_any 专路处理
            let want = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
            let already = self.docs.iter().position(|d| d.path.as_ref().map(|q| std::fs::canonicalize(q).map(|c| c == want).unwrap_or(*q == want)).unwrap_or(false));
            if already.is_none() && p.is_file() { self.open_file_tab_raw(p.clone()); }
            if let Some(i) = self.docs.iter().position(|d| d.path.as_ref().map(|q| std::fs::canonicalize(q).map(|c| c == want).unwrap_or(*q == want)).unwrap_or(false)) { self.active = i; }
        }
        self.refresh_project_lock_bindings();
        n
    }

    pub fn restore_session(&mut self, root: &std::path::Path) -> usize {
        // Prefer the canonical last workspace snapshot stored with this project; fall back to
        // merging old per-pid crash-recovery sessions only when no canonical snapshot exists yet.
        let Some(sess) = crate::session::load_workspace(root).or_else(|| crate::session::load(root, std::process::id())) else { return 0 };
        if let Some(g) = sess.detached_geom {
            self.detached_geom = Some(g);
        }
        self.sidebar.expanded = sess.sidebar_expanded.iter().cloned().collect();
        if let Some(open) = sess.sidebar_open { self.sidebar_open = open; }
        if let Some(w) = sess.sidebar_width { self.sidebar_w = w.clamp(crate::sidebar::WIDTH_MIN, crate::sidebar::WIDTH_MAX); }
        if let Some(y) = sess.sidebar_scroll { self.sidebar.scroll = y.max(0.0); }
        if sess.tabs.is_empty() {
            return 0;
        }
        let mut docs: Vec<Document> = Vec::new();
        let mut restored_drafts = 0usize;
        let ghosts_up_to = sess.tabs.iter().take(sess.active + 1).filter(|t| t.path.is_empty()).count();
        let active_was_ghost = sess.tabs.get(sess.active).map(|t| t.path.is_empty()).unwrap_or(false);
        for t in &sess.tabs {
            let path = std::path::PathBuf::from(&t.path);
            // 旧会话可能保存了空的欢迎占位稿：工程恢复时跳过，避免同名幽灵标签回到欢迎页。
            if t.path.is_empty() { continue; }
            // PROJ-M05：旧版本可能把别的工程/外部路径写进本工程会话；恢复时按当前根校验，不属于的有效本不注回。
            if Self::rel_in_project(root, &path).is_none() { continue; }
            let mut doc = if false {
                Document::untitled(self.lang)
            } else {
                match Document::from_path(path.clone()) {
                    Some(mut d) => {
                        // 工程里的文档：WAL 要和 CLI 锚在同一个地方
                        if let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) {
                            if let Ok(rel) = path.strip_prefix(&root) {
                                let rel = rel.to_string_lossy().replace('\\', "/");
                                d.io.anchor_to_project(&root, &rel);
                            }
                        }
                        d
                    }
                    None => continue,
                }
            };
            // 会话恢复也必须继承文件打开路径的只读保护；否则锁冲突/重放错误会被自动保存覆盖。
            if let Some(msg) = doc.io.lock_err.clone() {
                doc.readonly = true;
                self.last_error = Some(msg);
            }
            if let Some(msg) = doc.io.replay_err.clone() {
                doc.readonly = true;
                self.last_error = Some(msg);
            }
            doc.title = t.title.clone();
            // **夹到字符边界**：只 min 长度的话，光标可能落在中文/emoji 中间，
            // 之后所有输入都会被 replace 拒绝并静默吞掉（"打字没反应"，ST-18）。
            // 顺带改成 `snap_byte`：老写法每次都 `slice(0..len)` 拷一遍全文再判边界，太浪费。
            doc.cursor = Document::snap_byte(&doc.buffer, t.cursor);
            doc.scroll = t.scroll;
            // 有草稿就恢复成 dirty；但磁盘被外部改过时不能直接盖，标成冲突让用户决定。
            //
            // 两个额外的判断（2026-12-14 踩到过：草稿把磁盘内容顶掉了，用户一脸问号）：
            // 1. 草稿和磁盘**内容一样** → 不恢复、不标 dirty（否则白标一个"未保存"）
            // 2. 真的恢复了 → 给一句提示，别让人猜"我文件里怎么多了个字符"
            if let Some(draft) = &t.draft {
                let disk_now = std::fs::read(&path).ok().map(|b| orditex_store::encoding::decode(&b).text);
                if disk_now.as_deref() == Some(draft.as_str()) {
                    docs.push(doc);
                    continue;
                }
                let disk_still_same = t.base_hash.map(|h| {
                    std::fs::read(&path)
                        .ok()
                        .map(|b| {
                            let txt = orditex_store::encoding::decode(&b).text;
                            fnv1a64(&txt) == h
                        })
                        .unwrap_or(false)
                });
                match disk_still_same {
                    Some(true) => {
                        doc.buffer = DocBuffer::from_text(draft.clone());
                        doc.dirty = true;
                    }
                    _ => {
                        // 磁盘变了，或旧会话没有基准哈希（无法证明没变）：保留草稿，但锁住写入直到明确选择。
                        doc.buffer = DocBuffer::from_text(draft.clone());
                        doc.dirty = true;
                        doc.conflict = true;
                        doc.write_conflict = true;
                        // 二次保存会话时仍必须拿**旧草稿的基准**作 base_hash，不能写成当前外部版本。
                        doc.disk_text_hash = t.base_hash;
                    }
                }
                restored_drafts += 1;
            }
            docs.push(doc);
        }
        if docs.is_empty() {
            return 0;
        }
        let n = docs.len();
        self.docs = docs;
        let ghosts_before = ghosts_up_to.saturating_sub(usize::from(active_was_ghost));
        let mapped = if active_was_ghost { sess.active.saturating_sub(ghosts_up_to) } else { sess.active.saturating_sub(ghosts_before) };
        self.active = mapped.min(n - 1);
        if restored_drafts > 0 {
            self.notify_info(if self.lang == crate::i18n::Lang::Zh {
                format!("已恢复 {restored_drafts} 份未保存的修改")
            } else {
                format!("Restored unsaved changes in {restored_drafts} tab(s)")
            });
        }
        self.refresh_project_lock_bindings();
        n
    }

    // ---------------------------------------------------------------- 查找 / 替换

    /// 重新算命中。查询为空就清空。
    pub fn find_refresh(&mut self) {
        self.find_hits.clear();
        self.find_index = 0;
        self.find_capped = false;
        self.find_error = None;
        self.find_compiled = None;
        if self.find_query.is_empty() {
            return;
        }
        // 大文件按窗口扫：不再把整份正文复制成一个 String（200MB 那样是几个 GB/s 的浪费）。
        // 小文件仍然走"整份取一次"的原路径——窗口切分对它们只是多一层壳。
        let mut hits = match build_find_regex_opt(self) {
            Ok(None) => crate::findscan::scan_windows(
                &self.doc().buffer,
                &self.find_query,
                self.find_case,
                self.find_whole_word,
                None,
            ),
            Ok(Some(re)) => {
                let h = crate::findscan::scan_windows(
                    &self.doc().buffer,
                    &self.find_query,
                    self.find_case,
                    self.find_whole_word,
                    Some(&re),
                );
                // 编译好的留着：替换时要靠它把 `$1` 展开成这一处的分组内容
                self.find_compiled = Some(re);
                h
            }
            Err(e) => {
                self.find_error = Some(e.to_string());
                return;
            }
        };
        // 上限只影响"画多少/数多少"，查找和替换本身仍作用于全文
        if hits.len() > FIND_HITS_CAP {
            hits.truncate(FIND_HITS_CAP);
            self.find_capped = true;
        }
        self.find_hits = hits;
        // 从光标位置往后挑第一个命中
        if !self.find_hits.is_empty() {
            let cur = self.doc().cursor;
            self.find_index = self
                .find_hits
                .iter()
                .position(|(s, _)| *s >= cur)
                .unwrap_or(0);
        }
    }

    /// 跳到下一个/上一个命中并选中它
    pub fn find_step(&mut self, forward: bool) {
        if self.find_hits.is_empty() {
            return;
        }
        let n = self.find_hits.len();
        self.find_index = if forward {
            (self.find_index + 1) % n
        } else {
            (self.find_index + n - 1) % n
        };
        let (a, b) = self.find_hits[self.find_index];
        let d = self.doc_mut();
        d.cursor = b;
        d.anchor = Some(a);
        d.scroll_to_cursor();
    }

    /// 定位到当前命中（打开面板 / 改了查询之后）
    pub fn find_goto_current(&mut self) {
        if let Some((a, b)) = self.find_hits.get(self.find_index).copied() {
            let d = self.doc_mut();
            d.cursor = b;
            d.anchor = Some(a);
            d.scroll_to_cursor();
        }
    }

    /// 这一处命中该替换成什么。
    ///
    /// 正则模式下用 `regex::Captures::expand`，所以 `$1` / `${name}` / `$0` 都是活的；
    /// 字面量模式原样替换。分组内容只能从**这一处**重新抓，不能拿第一条的。
    fn replacement_for(&self, text: &str, hit: (usize, usize)) -> String {
        if !self.find_regex {
            return self.find_replace.clone();
        }
        let Some(re) = self.find_compiled.as_ref() else { return self.find_replace.clone() };
        let Some(caps) = re.captures_at(text, hit.0) else { return self.find_replace.clone() };
        match caps.get(0) {
            Some(m) if m.start() == hit.0 && m.end() == hit.1 => {
                let mut out = String::new();
                caps.expand(&self.find_replace, &mut out);
                out
            }
            _ => self.find_replace.clone(),
        }
    }

    /// 替换当前命中
    pub fn find_replace_current(&mut self) {
        let Some((a, b)) = self.find_hits.get(self.find_index).copied() else { return };
        let text = self.doc().buffer.slice(0..self.doc().buffer.len_bytes()).to_string();
        let rep = self.replacement_for(&text, (a, b));
        let d = self.doc_mut();
        let removed = d.buffer.slice(a..b).to_string();
        if d.buffer.replace(a..b, &rep).is_ok() {
            d.io.append_wal(a, b - a, &rep);
            // 用户验收 V06：替换也要能撤销
            d.undo.record(a, &removed, &rep);
            d.cursor = a + rep.len();
            d.anchor = None;
            d.dirty = true;
        }
        self.find_replaced = true;
        self.find_refresh();
    }

    /// 全部替换。返回替换了几处。
    pub fn find_replace_all(&mut self) -> usize {
        if self.find_query.is_empty() || self.find_hits.is_empty() {
            return 0;
        }
        let hits = self.find_hits.clone();
        // 先把每一处的替换文本算好（正则要重新抓分组），再动缓冲区——
        // 边改边算会让后面的字节偏移全部失效
        let text = self.doc().buffer.slice(0..self.doc().buffer.len_bytes()).to_string();
        let reps: Vec<(usize, usize, String)> =
            hits.into_iter().map(|(a, b)| (a, b, self.replacement_for(&text, (a, b)))).collect();
        let mut n = 0;
        // 从后往前换，前面命中的偏移不受影响
        for (a, b, rep) in reps.into_iter().rev() {
            let d = self.doc_mut();
            let removed = d.buffer.slice(a..b).to_string();
            if d.buffer.replace(a..b, &rep).is_ok() {
                d.io.append_wal(a, b - a, &rep);
                // 全部替换也逐条进撤销栈（从后往前换，撤销时顺序天然正确）
                d.undo.record(a, &removed, &rep);
                d.dirty = true;
                n += 1;
            }
        }
        self.find_replaced = true;
        self.find_refresh();
        n
    }

    // ---------------------------------------------------------------- 项目级搜索

    /// 重扫工程目录。查询为空只清结果，不扫盘。
    pub fn project_search_refresh(&mut self) {
        // F-30：用户改了查询/开关，正在展示的已保存搜索标记失效（结果不再属于那条保存的搜索）。
        self.saved_rt.active_search = None;
        self.project_results.clear();
        self.project_index = 0;
        self.project_truncated = false;
        self.project_error = None;
        self.project_files = 0;
        self.project_pending = None;
        self.project_searching = false;
        if self.project_query.trim().is_empty() {
            return;
        }
        let Some(root) = self.sidebar_root() else {
            self.project_error = Some(if self.lang == Lang::Zh {
                "还没有打开工程目录（文件 → 打开文件夹…）".into()
            } else {
                "No project folder open (File → Open folder…)".to_string()
            });
            return;
        };
        // 扫盘丢到后台（PF-07）：以前 1000 个文件要 1 秒，整段时间 UI 线程完全堵死。
        // 这里立刻返回，结果由 `project_search_poll` 每帧来收。
        let (query, regex_mode, case) = (
            self.project_query.clone(),
            self.project_regex,
            self.project_case,
        );
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let out = crate::ui::project_search::search(&root, &query, regex_mode, case);
            let _ = tx.send(out);
        });
        self.project_pending = Some(rx);
        self.project_searching = true;
    }

    /// 每帧收一次后台搜索结果（不阻塞）。
    pub fn project_search_poll(&mut self) {
        let Some(rx) = self.project_pending.as_ref() else {
            return;
        };
        use std::sync::mpsc::TryRecvError;
        match rx.try_recv() {
            Ok(Ok(out)) => {
                self.project_results = out.hits;
                self.project_files = out.files;
                self.project_truncated = out.truncated;
                self.project_pending = None;
                self.project_searching = false;
            }
            Ok(Err(e)) => {
                self.project_error = Some(e);
                self.project_pending = None;
                self.project_searching = false;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.project_pending = None;
                self.project_searching = false;
            }
        }
    }

    /// 打开第 `i` 条项目搜索结果：开文件 → 选中命中 → 滚到光标。
    pub fn project_open_hit(&mut self, i: usize) {
        let Some(h) = self.project_results.get(i).cloned() else { return };
        self.open_file_tab_raw(h.path.clone());
        let len = self.doc().buffer.len_bytes();
        let d = self.doc_mut();
        d.cursor = h.offset.min(len);
        // 0 宽命中（正则的 `^`）没有可选区间，只放光标
        d.anchor = if h.len > 0 { Some((h.offset + h.len).min(len)) } else { None };
        d.scroll_to_cursor();
        self.project_open = false;
    }

    // ---------------------------------------------------------------- 最近工程

    /// 记一次"最近打开的工程"，并刷新内存里的列表。
    ///
    /// 写索引失败**不影响打开工程**——索引是锦上添花，不能因为它把主流程搞挂。
    pub fn touch_recent(&mut self) {
        if let Some(p) = &self.project {
            let root = p.root().to_path_buf();
            let title = p.manifest().title.clone();
            let tabs = self.docs.len();
            if self.persist_to_disk {
                if let Some(list) = crate::session::record_project(&root, &title, tabs) {
                    self.recent = list;
                    return;
                }
            } else {
                // 无头测试默认只更新内存态，绝不写真实 appdata。
                let key = root.to_string_lossy().replace('/', "\\").to_lowercase();
                self.recent.retain(|r| r.path.replace('/', "\\").to_lowercase() != key);
                self.recent.insert(0, crate::session::RecentProject { path: root.to_string_lossy().into_owned(), title: if title.trim().is_empty() { "未命名工程".into() } else { title }, opened_at: 0, tabs });
                self.recent.truncate(crate::session::RECENT_MAX);
                return;
            }
        }
        if self.persist_to_disk { self.recent = crate::session::load_recent(); }
    }

    /// 记录最近文件（仅文件模式独立普通文档；工程内部文件/非工程模式不记）。new_for_test 不写盘，只维护内存列表。
    pub fn touch_recent_file(&mut self, path: &std::path::Path) {
        if self.project.is_some() { return; }
        let ext = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
        if !matches!(ext.as_str(), "md" | "markdown" | "txt") { return; }
        if self.persist_to_disk {
            if let Some(list) = crate::recent_files::record_file(path, crate::session::unix_now_pub()) { self.recent_files = list; return; }
        }
        let ps = path.to_string_lossy().into_owned();
        let key = ps.replace('/', "\\").to_lowercase();
        self.recent_files.retain(|r| r.path.replace('/', "\\").to_lowercase() != key);
        let title = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| ps.clone());
        let dir = path.parent().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        self.recent_files.insert(0, crate::recent_files::RecentFile { path: ps, title, dir, opened_at: 0 });
        self.recent_files.truncate(crate::recent_files::RECENT_FILES_MAX);
    }

    /// 打开最近工程（欢迎页里点一条）
    pub fn open_recent(&mut self, path: &str) {
        let p = std::path::PathBuf::from(path);
        if !p.is_dir() {
            self.last_error = Some(format!(
                "{} 已经不在了（可能被移动或删除）",
                p.display()
            ));
            // 顺手把它从索引里清掉，别让死链一直挂在欢迎页（测试无盘模式只清内存，不碰真实 appdata）
            if self.persist_to_disk {
                crate::session::prune_missing();
                self.recent = crate::session::load_recent();
            } else {
                let key = p.to_string_lossy().to_lowercase();
                self.recent.retain(|r| r.path.to_lowercase() != key);
            }
            return;
        }
        self.open_folder_path(&p);
    }

    /// 把当前状态写到 `%LOCALAPPDATA%\orditex\gui-status.json`，供
    /// `orditex-cli gui.status` 读（agent 靠它知道"人正在编辑哪个文件、光标在哪"）。
    ///
    /// 节流 1 秒 + 内容没变不写：既让外部拿到的信息够新，又不至于每秒磨盘。
    pub fn write_gui_status(&mut self, now: f64) {
        if self.clear_writes_disabled { return; }
        if std::env::var("ORDITEX_IPC_LOG").is_ok() && now - self.status_saved_at >= 1.0 {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ipc.log") {
                let _ = writeln!(f, "status tick now={now:.1} dir={:?}", crate::config::appdata_dir());
            }
        }
        if now - self.status_saved_at < 1.0 {
            return;
        }
        self.status_saved_at = now;
        let Some(dir) = crate::config::appdata_dir() else { return };
        let path = dir.join("gui-status.json");
        let (line, col) = self.doc().line_col();
        let json = serde_json::json!({
            "pid": std::process::id(),
            "doc_path": self.doc().path.as_ref().map(|p| p.to_string_lossy().to_string()),
            "title": self.doc().title,
            "cursor": self.doc().cursor,
            "line": line,
            "col": col,
            "dirty": self.doc().dirty,
            "tabs": self.docs.len(),
            "updated_unix": std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0),
        })
        .to_string();
        if json == self.status_last {
            return;
        }
        self.status_last = json.clone();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = orditex_store::write_atomic(&path, json.as_bytes());
    }

    /// 切换明暗主题：改色板 → 重设 egui style → 重设 DWM 描边 → 记进配置。
    ///
    /// DWM 那圈 1px 描边是 Windows 画的，不跟着我们的色板走，所以每次换主题
    /// 都要把颜色重新灌一次，否则深色正文配浅色窗框。
    /// 落盘配置的唯一入口。
    ///
    /// 失败**必须让人看见**：以前三处调用都是 `let _ = self.config.save()`，写不进去时
    /// 用户以为改动生效了，下次启动主题/字号/字体/自动保存全部静默回默认（ST-11）。
    pub fn persist_config(&mut self) -> bool {
        // 测试/截图会把配置来回改：别因此改写用户真实的 config.json（原有约定）
        if self.clear_writes_disabled || std::env::var("ORDITEX_NO_CONFIG_WRITE").is_ok() || !self.persist_to_disk {
            return true;
        }
        match self.config.save() {
            Ok(()) => true,
            Err(e) => {
                self.last_error = Some(format!("配置没写进磁盘（{e}）：这次改动只在本次运行有效"));
                false
            }
        }
    }

    /// F-01：切换打字机模式（菜单 / 快捷键 / 命令面板共用）。写回 config。
    pub fn toggle_typewriter(&mut self) {
        self.typewriter = !self.typewriter;
        self.typewriter_seen = None;
        self.store_current_view_prefs();
    }

    /// F-02 专注模式已从产品撤除：底层 `focus_mode` 字段仅保留 serde 兼容，本方法不再启用任何效果。
    pub fn toggle_focus_mode(&mut self) {
        self.focus_mode = false;
    }

    /// 进入全屏：记录进入前视口几何（正常窗口用原 size/pos；最大化/缺失用默认小窗），再请求原生全屏。
    pub fn enter_fullscreen(&mut self, ctx: &egui::Context) {
        if self.fullscreen { return; }
        let (inner, outer, vp_max) = ctx.input(|i| {
            let vp = i.viewport();
            (vp.inner_rect, vp.outer_rect, vp.maximized.unwrap_or(false))
        });
        self.fullscreen_restore = Some(fullscreen_restore_from(inner, outer, self.maximized || vp_max));
        self.fullscreen = true;
        self.pending_drag_after_fullscreen = false;
        self.suppress_drag_until_release = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
    }

    /// 正常退出全屏（F11/菜单/退出按钮）：交回系统恢复普通窗口；清拖动 pending，不发 StartDrag。
    pub fn exit_fullscreen(&mut self, ctx: &egui::Context) {
        if !self.fullscreen { return; }
        self.fullscreen = false;
        self.fullscreen_restore = None;
        self.pending_drag_after_fullscreen = false;
        self.suppress_drag_until_release = false;
        self.snap_drag.cancel();
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
    }

    /// F11 / 菜单切换全屏。
    pub fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        if self.fullscreen { self.exit_fullscreen(ctx); } else { self.enter_fullscreen(ctx); }
    }

    /// 全屏时标题栏出现真实拖动意图（移动超阈值）后：退出全屏、取消最大化、恢复进入前 size/pos，
    /// 由 `pump_fullscreen_drag` 等窗口普通化且指针仍按住后通过 `ViewportCommand::StartDrag` 移动。
    pub fn leave_fullscreen_for_drag(&mut self, ctx: &egui::Context) {
        if !self.fullscreen { return; }
        self.fullscreen = false;
        self.maximized = false;
        let plan = fullscreen_drag_restore_plan(self.fullscreen_restore.take().as_ref());
        for cmd in plan { ctx.send_viewport_cmd(cmd); }
        self.pending_drag_after_fullscreen = true;
        self.suppress_drag_until_release = true;
        self.maximize_cmd_grace = 4;
        self.snap_drag.enter_waiting(crate::ui::snap_drag::DragKind::Fullscreen);
    }

    /// 自绘最大化按钮/双击：统一发命令并给 OS 状态同步留短暂宽限，避免旧视口值把图标闪回。
    pub fn set_maximized(&mut self, ctx: &egui::Context, on: bool) {
        self.maximized = on;
        self.maximize_cmd_grace = 4;
        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(on));
    }

    /// 读取真实 OS/viewport 最大化状态（系统 Snap、Win+Up、Aero Snap 等），不只信自绘按钮；宽限帧后接受系统真相。
    fn sync_viewport_maximized(&mut self, ctx: &egui::Context) {
        // 仅生产窗口有真实 winit 视口；new_for_test 的合成 RawInput 不应覆盖测试手动设定的最大化状态。
        if !self.motion_runtime { return; }
        // 批 C：恢复等待/StartDrag 重试期间，真实视口可能还缓存旧的 maximized=true；绝不回写覆盖已还原的 app 状态。
        if self.snap_drag.is_busy() { return; }
        let real = ctx.input(|i| i.viewport().maximized);
        self.apply_viewport_maximized(real);
    }

    /// 纯状态落地（可单测）：宽限帧内不信旧视口值；之后 OS 说最大化就同步，系统 Snap/Win+Up 也显示 restore 图标。
    pub fn apply_viewport_maximized(&mut self, real: Option<bool>) {
        if self.maximize_cmd_grace > 0 {
            self.maximize_cmd_grace -= 1;
            return;
        }
        if let Some(m) = real { self.maximized = m; }
    }

    /// 每帧开头驱动全屏恢复后的原生移动：只等视口报告已退出全屏/最大化（或有限超时），
    /// 通过 `ViewportCommand::StartDrag` 走 winit `drag_window()`（置 `state.dragging` 并在退出模态循环时补发 WM_LBUTTONUP），不重试。
    fn pump_fullscreen_drag(&mut self, ctx: &egui::Context) {
        use crate::ui::snap_drag::{SnapAction, SnapFrame};
        let (down, any, pos, real_max, real_fs) = ctx.input(|i| (i.pointer.primary_down(), i.pointer.any_down(), i.pointer.interact_pos(), i.viewport().maximized, i.viewport().fullscreen));
        let f = SnapFrame { pointer_down: down, pointer_pos: pos, drag_started: std::mem::take(&mut self.snap_drag_hint), viewport_maximized: if self.motion_runtime { real_max } else { None }, viewport_fullscreen: if self.motion_runtime { real_fs } else { None } };
        let actions = self.snap_drag.step(f);
        for a in actions {
            match a {
                SnapAction::RestoreMaximized => {
                    self.maximized = false;
                    self.maximize_cmd_grace = 4;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
                }
                SnapAction::NativeMove => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
            }
        }
        if !any && self.snap_drag.is_busy() { self.snap_drag.cancel(); }
        self.pending_drag_after_fullscreen = self.snap_drag.is_waiting();
        self.suppress_drag_until_release = self.snap_drag.is_busy();
    }

    /// F-04：整理当前文档的中文排版（菜单 / 命令面板入口）。反馈走 toast。
    pub fn tidy_typography(&mut self) {
        let zh = self.lang == Lang::Zh;
        match self.doc_mut().normalize_cjk() {
            Some(0) => {
                self.notify_info(if zh {
                    "排版已经很整齐，没有需要改的地方".to_string()
                } else {
                    "Nothing to tidy".to_string()
                })
            }
            Some(n) => {
                self.notify_info(if zh {
                    format!("已整理排版（{n} 处），Ctrl+Z 可撤销")
                } else {
                    format!("Tidied typography ({n} changes), Ctrl+Z to undo")
                })
            }
            None => {
                self.last_error = Some(if zh {
                    "这份文档现在不能改（只读或已锁定）".into()
                } else {
                    "This document is read-only or locked".to_string()
                })
            }
        }
    }

    // ---------------------------------------------------------------- F-10..F-13 图片

    /// 当前文档解析相对图片路径的基准目录：文档所在目录；没有路径就用工程根 / 当前目录。
    pub fn doc_base_dir(&self) -> std::path::PathBuf {
        self.doc()
            .path
            .as_ref()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .or_else(|| self.project.as_ref().map(|p| p.root().to_path_buf()))
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from(".")))
    }

    /// 工程切换时读 `.orditex/images.json`（根没变就什么都不做）。
    pub fn sync_image_widths(&mut self) {
        let root = self.project.as_ref().map(|p| p.root().to_path_buf());
        if self.image_widths_root == root {
            return;
        }
        let mut map = std::collections::HashMap::new();
        if let Some(r) = &root {
            if let Ok(text) = std::fs::read_to_string(r.join(".orditex").join("images.json")) {
                if let Ok(m) = serde_json::from_str::<std::collections::HashMap<String, f32>>(&text) {
                    map = m;
                }
            }
        }
        self.image_widths = map;
        self.image_widths_root = root;
        self.image_epoch = self.image_epoch.wrapping_add(1);
        self.typewriter_seen = None;
    }

    /// 把宽度覆盖写回工程 `.orditex/images.json`（非工程模式只在内存里生效）。
    pub fn save_image_widths(&mut self) {
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else {
            return;
        };
        let dir = root.join(".orditex");
        let path = dir.join("images.json");
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        if let Ok(text) = serde_json::to_string_pretty(&self.image_widths) {
            if let Err(e) = std::fs::write(&path, text) {
                self.last_error = Some(format!("图片宽度没保存：{e}"));
            }
        }
    }

    /// F-10：把已编码的图片（png/jpeg）存进 `assets/images/` 或文档旁的 `images/`，
    /// 并在光标处插入一行 `![图片](相对路径)`。返回是否插入。
    pub fn insert_image_encoded(&mut self, bytes: &[u8], ext: &str) -> bool {
        use orditex_core::TextBuffer;
        let zh = self.lang == Lang::Zh;
        let Some(rel) = self.store_image_bytes(bytes, ext) else {
            return false;
        };
        let alt = if zh { "图片" } else { "image" };
        let line = self.doc().line_col().0;
        let line_start = self.doc().buffer.line_to_byte(line).unwrap_or(0);
        let at = self.doc().cursor.min(self.doc().buffer.len_bytes());
        let before_is_blank = self.doc().buffer.slice(line_start..at).trim().is_empty();
        let mut md = String::new();
        if !before_is_blank {
            md.push('\n');
        }
        md.push_str(&format!("![{alt}]({rel})\n"));
        self.doc_mut().insert_text(&md);
        true
    }

    /// F-10 / F-15：把图片字节（只收 png / jpg / jpeg，且必须解得开）按内容哈希存进
    /// 工程 `assets/images/` 或文档旁的 `images/`，返回 markdown 里该写的相对路径。
    ///
    /// 插入（`insert_image_encoded`）与重选（`reselect_image_at`）共用这一份落盘逻辑：
    /// 目录、哈希命名、去重（同名已存在就不重写）与失败文案都和原先的插入路径一致。
    /// 不能改文档、格式不收、解不开、目录建不出来、写盘失败：原因写进 `last_error`，返回 None。
    fn store_image_bytes(&mut self, bytes: &[u8], ext: &str) -> Option<String> {
        let zh = self.lang == Lang::Zh;
        if !self.doc().editable() {
            self.last_error = Some(if zh { "这份文档现在不能改（只读或已锁定）".into() } else { "This document is read-only or locked".to_string() });
            return None;
        }
        let ext = ext.to_ascii_lowercase();
        if !matches!(ext.as_str(), "png" | "jpg" | "jpeg") {
            self.last_error = Some(format!("不支持的图片格式：{ext}（只支持 png / jpg）"));
            return None;
        }
        if image::load_from_memory(bytes).is_err() {
            self.last_error = Some(if zh { "这张图片解不开（文件损坏或格式不支持）".into() } else { "Could not decode this image".to_string() });
            return None;
        }
        let base_dir = self.doc_base_dir();
        let dir = match self.project.as_ref() {
            Some(p) => p.root().join("assets").join("images"),
            None => base_dir.join("images"),
        };
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.last_error = Some(format!("图片目录建不出来（{}）：{e}", dir.display()));
            return None;
        }
        let hash = orditex_store::fnv1a64(bytes);
        let name = format!("{hash:016x}.{ext}");
        let target = dir.join(&name);
        if !target.exists() {
            if let Err(e) = std::fs::write(&target, bytes) {
                self.last_error = Some(format!("图片没写进磁盘（{}）：{e}", target.display()));
                return None;
            }
        }
        Some(crate::ui::imageblock::relative_path(&base_dir, &target))
    }

    /// F-15 第二半：把文档里某一行图片引用换成用户刚选中的本地图片（png / jpg）。
    ///
    /// - `line`：点占位块时那一行的逻辑行号（0 起，和编辑器里的一致）；`old_src`：当时行里的 src 原文。
    /// - 对话框开着的时候文档可能被改过：先看第 `line` 行还是不是那张图；不是就按 `old_src`
    ///   在全文找第一处同一引用的图片行；都找不到就报错返回 false（不动文档、不复制文件）。
    /// - 新行沿用旧行的 alt（旧 alt 为空就写 `![](rel)`），只替换那一行的内容，不碰换行符与别的行。
    /// - 成功后记入 WAL / 撤销栈（一次 Ctrl+Z 回到旧引用），版本 +1 让纹理与行表重算。
    /// - 光标：原本不在被替换行就留在原处（后面的偏移随新行长度调整），下一帧这张图就以图片块显示；
    ///   原本就在这一行（直接调 API 的情况）则移到替换后该行换行符之后的行首，同样为了立刻显示成图。
    pub fn reselect_image_at(&mut self, line: usize, old_src: &str, picked: &std::path::Path) -> bool {
        let zh = self.lang == Lang::Zh;
        if !self.doc().editable() {
            self.last_error = Some(if zh { "这份文档现在不能改（只读或已锁定）".into() } else { "This document is read-only or locked".to_string() });
            return false;
        }
        let ext = picked
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "png" | "jpg" | "jpeg") {
            self.last_error = Some(format!("不支持的图片格式：{}（只支持 png / jpg）", picked.display()));
            return false;
        }
        let bytes = match std::fs::read(picked) {
            Ok(b) => b,
            Err(e) => {
                self.last_error = Some(format!("图片读不了（{}）：{e}", picked.display()));
                return false;
            }
        };
        if image::load_from_memory(&bytes).is_err() {
            self.last_error = Some(if zh { "这张图片解不开（文件损坏或格式不支持）".into() } else { "Could not decode this image".to_string() });
            return false;
        }
        // 逻辑行表：(行首字节, 行尾字节（不含 \n / \r）, 行内容（去掉行尾换行）)。
        // 口径和 DocBuffer 一致：按 \n 分行，行尾的 \r 属于换行符，不属于行内容。
        let len = self.doc().buffer.len_bytes();
        let text = self.doc().buffer.slice(0..len).to_string();
        let mut rows: Vec<(usize, usize, &str)> = Vec::new();
        let mut start = 0usize;
        for part in text.split('\n') {
            let content = part.trim_end_matches('\r');
            rows.push((start, start + content.len(), content));
            start += part.len() + 1;
        }
        // 优先认行号；行号对不上（文档在对话框开着时被改过）就按旧 src 找第一处同引用的图片行。
        let alt_at = |idx: usize| -> Option<String> {
            let (_, _, content) = rows.get(idx)?;
            let parsed = crate::ui::imageblock::parse_image_line(content)?;
            if parsed.src == old_src {
                Some(parsed.alt)
            } else {
                None
            }
        };
        let target = if let Some(alt) = alt_at(line) {
            Some((line, alt))
        } else {
            (0..rows.len()).find_map(|i| alt_at(i).map(|alt| (i, alt)))
        };
        let Some((idx, alt)) = target else {
            self.last_error = Some("图片引用已经变了，找不到要替换的那张图".to_string());
            return false;
        };
        let (from, to) = (rows[idx].0, rows[idx].1);
        drop(rows);
        let Some(rel) = self.store_image_bytes(&bytes, &ext) else {
            return false;
        };
        let new_line = if alt.is_empty() {
            format!("![]({rel})")
        } else {
            format!("![{alt}]({rel})")
        };
        let applied = {
            let doc = self.doc_mut();
            let old_line = doc.buffer.slice(from..to).to_string();
            let old_cursor = doc.cursor.min(doc.buffer.len_bytes());
            let delta = new_line.len() as isize - old_line.len() as isize;
            match doc.buffer.replace(from..to, &new_line) {
                Ok(_) => {
                    doc.io.append_wal(from, old_line.len(), &new_line);
                    doc.undo.record(from, &old_line, &new_line);
                    let new_len = doc.buffer.len_bytes();
                    // 光标落点见函数说明：不在被替换行里就不动它；在该行里才挪到行尾换行符之后。
                    let cur = if old_cursor < from {
                        old_cursor
                    } else if old_cursor > to {
                        (old_cursor as isize + delta).max(from as isize) as usize
                    } else {
                        let mut c = from + new_line.len();
                        while c < new_len
                            && matches!(doc.buffer.slice(c..c + 1).as_bytes().first().copied(), Some(b'\r') | Some(b'\n'))
                        {
                            c += 1;
                        }
                        c
                    };
                    doc.cursor = cur.min(new_len);
                    doc.anchor = None;
                    doc.dirty = true;
                    true
                }
                Err(e) => {
                    doc.save_error = Some(format!("重新选择图片失败：{e}"));
                    false
                }
            }
        };
        if !applied {
            return false;
        }
        // 旧引用的宽度覆盖作废；新路径按自身尺寸显示（版本 +1 让换行缓存与纹理重算）。
        self.image_widths.remove(old_src);
        self.image_widths.remove(&rel);
        self.image_epoch = self.image_epoch.wrapping_add(1);
        self.typewriter_seen = None;
        true
    }

    /// F-10：插入磁盘上的图片文件（拖入 / 菜单选文件）。
    pub fn insert_image_file(&mut self, path: &std::path::Path) -> bool {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "png" | "jpg" | "jpeg") {
            self.last_error = Some(format!("不支持的图片格式：{}（只支持 png / jpg）", path.display()));
            return false;
        }
        match std::fs::read(path) {
            Ok(bytes) => self.insert_image_encoded(&bytes, &ext),
            Err(e) => {
                self.last_error = Some(format!("图片读不了（{}）：{e}", path.display()));
                false
            }
        }
    }

    /// F-10：剪贴板里有位图就粘贴成图片（Ctrl+V 时先试它，失败再走文本粘贴）。
    pub fn paste_clipboard_image(&mut self) -> bool {
        let Some((bytes, ext)) = crate::ui::imageblock::clipboard_image() else {
            return false;
        };
        let ok = self.insert_image_encoded(&bytes, ext);
        self.paste_image_consumed = true;
        ok
    }

    pub fn set_theme(&mut self, mode: crate::theme::Mode, ctx: &egui::Context) {
        crate::theme::set_mode(mode);
        crate::theme::apply(ctx);
        // 只改边框色，**不要**再 polish（重设窗口样式会把窗口缩成 16×16）
        crate::win::set_border_color("orditex");
        self.config.theme = mode.as_str().to_string();
        // 测试/截图会把主题来回切：`persist_config` 自己认 `ORDITEX_NO_CONFIG_WRITE`
        self.persist_config();
        ctx.request_repaint();
    }

    /// 只读文档上禁止一切格式命令（`readonly` 以前只挡打字，工具照样改，用户当场发现）。
    fn format_guarded(&mut self) -> bool {
        if self.doc().readonly {
            self.last_error = Some(if self.lang == Lang::Zh {
                "这份文档是只读的（可能被另一个窗口/进程占着），改不了".to_string()
            } else {
                "This document is read-only".to_string()
            });
            return false;
        }
        // 用户锁定：禁用一切格式命令（和 `readonly` 同一道闸，提示语不同）
        if self.doc().locked {
            let msg = self.doc().locked_reason(self.lang == Lang::Zh);
            self.last_error = Some(msg);
            return false;
        }
        true
    }

    /// After a managed document body is written, refresh its Binder word-count metadata and persist the manifest.
    /// Saving the .md alone used to leave `meta.words` at the value from the last project scan (often 0 for a new
    /// file), so the sidebar showed no count until restart/rescan.
    pub fn sync_saved_doc_word_count(&mut self) {
        let serial = self.doc().serial;
        self.sync_saved_doc_word_count_for(serial);
    }

    fn sync_saved_doc_word_count_for(&mut self, serial: u64) {
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else { return };
        let Some((in_main, idx)) = self.locate_doc_serial(serial) else { return };
        let path = if in_main { self.docs[idx].path.clone() } else { self.detached[idx].doc.path.clone() };
        let Some(path) = path else { return };
        let Some(rel) = Self::rel_in_project(&root, &path) else { return };
        let zh = self.lang == Lang::Zh;
        let mut aux_errors: Vec<String> = Vec::new();
        let words = {
            use orditex_core::TextBuffer;
            let d = if in_main { &self.docs[idx] } else { &self.detached[idx].doc };
            orditex_store::count_words(&d.buffer.slice(0..d.buffer.len_bytes()))
        };
        let changed = self.project.as_mut().map(|p| p.set_word_count(&rel, words)).unwrap_or(false);
        if changed {
            if let Err(e) = self.project.as_mut().expect("project").save_if_dirty() {
                aux_errors.push(if zh {
                    format!("字数索引写入工程清单失败：{e}")
                } else { format!("word-count manifest update failed: {e}") });
            }
            self.sidebar.invalidate();
        }
        // Project timeline: every successful real save appends a logical revision. Content is
        // SHA-256 addressed and chunked; unchanged paragraphs are shared across revisions.
        // 正文此时已经成功落盘；快照/清理失败必须各自报告，既不回滚正文，也不假称历史成功。
        if self.config.timeline_enabled {
            let history = orditex_store::timeline::HistoryStore::new(&root);
            match std::fs::read(&path) {
                Ok(bytes) => {
                    if let Err(e) = history.create_file_snapshot(&rel, &bytes, false, None) {
                        aux_errors.push(if zh {
                            format!("自动快照创建失败：{e}")
                        } else { format!("automatic snapshot failed: {e}") });
                    }
                }
                Err(e) => aux_errors.push(if zh {
                    format!("自动快照读取已保存正文失败：{e}")
                } else { format!("could not read saved document for automatic snapshot: {e}") }),
            }
            let policy = orditex_store::TimelinePolicy {
                max_bytes: u64::from(self.config.timeline_max_mb.clamp(16, 8192)) * 1024 * 1024,
                keep_days: u64::from(self.config.timeline_keep_days.clamp(1, 3650)),
                keep_recent: self.config.timeline_keep_recent.clamp(1, 1000) as usize,
                protect_manual: true,
            };
            // 清理只是维护，不是正文/快照可靠性的一部分：不随每次保存同步跑，最多每 60s 触发一次。
            // 失败不更新时间戳，下一次保存仍会重试并通过同一错误通道报告；首次保存必做一次。
            if self.ui_now - self.last_timeline_prune >= 60.0 {
                match history.prune(&policy) {
                    Ok(_) => self.last_timeline_prune = self.ui_now,
                    Err(e) => aux_errors.push(if zh {
                        format!("历史清理失败：{e}")
                    } else { format!("history cleanup failed: {e}") }),
                }
            }
        }
        if !aux_errors.is_empty() {
            let prefix = if zh { "正文已保存，但" } else { "Document saved, but " };
            self.last_error = Some(format!("{prefix}{}", aux_errors.join(if zh { "；" } else { "; " })));
        }
    }

    fn locate_doc_serial(&self, serial: u64) -> Option<(bool, usize)> {
        if let Some(i) = self.docs.iter().position(|d| d.serial == serial) { return Some((true, i)); }
        if let Some(i) = self.detached.iter().position(|w| w.doc.serial == serial) { return Some((false, i)); }
        None
    }

    /// 大段编辑（>64KiB）强制落盘只保护已命名、可写、无冲突、无重放错误的文档，
    /// 覆盖主窗后台标签与拆窗，不依赖 active；定时自动保存仍只作用于主窗当前活动稿。
    /// 只处理 ST-08 已承诺的立即落盘，不扩大普通定时自动保存范围。
    fn flush_large_edits_all_docs(&mut self) {
        if self.close_confirm.is_some() || self.pending_intent.is_some() || self.awaiting_save.is_some()
            || self.pending_save.is_some() || self.inflight_save.is_some() {
            return;
        }
        let mut serials: Vec<u64> = Vec::new();
        for d in &self.docs {
            if d.io.flush_required && d.dirty && d.path.is_some() && !d.readonly && !d.locked
                && !d.write_conflict && d.stitch.is_none() && d.io.replay_err.is_none() {
                serials.push(d.serial);
            }
        }
        for w in &self.detached {
            let d = &w.doc;
            if d.io.flush_required && d.dirty && d.path.is_some() && !d.readonly && !d.locked
                && !d.write_conflict && d.stitch.is_none() && d.io.replay_err.is_none() {
                serials.push(d.serial);
            }
        }
        let mut errors: Vec<String> = Vec::new();
        for serial in serials {
            let Some((in_main, idx)) = self.locate_doc_serial(serial) else { continue };
            let res = {
                let d = if in_main { &mut self.docs[idx] } else { &mut self.detached[idx].doc };
                if !d.io.flush_required { None } else if d.save() {
                    d.io.flush_required = false;
                    Some(Ok(d.title.clone()))
                } else {
                    Some(Err(format!("{}：{}", d.title, d.save_error.clone().unwrap_or_else(|| "未知原因".to_string()))))
                }
            };
            match res {
                Some(Ok(_)) => self.sync_saved_doc_word_count_for(serial),
                Some(Err(e)) => errors.push(e),
                None => {}
            }
        }
        if !errors.is_empty() {
            self.last_error = Some(format!("大段编辑落盘失败：{}", errors.join("；")));
        }
    }

    fn save_busy_message(&mut self) {
        self.last_error = Some(if self.lang == Lang::Zh {
            "另一个对话框正在处理，请完成后再另存为。".to_string()
        } else { "Another dialog is already open; finish it before saving as.".to_string() });
    }

    /// 捕获另存为发起者；已有待启动/在途请求时拒绝后来者，不能覆盖第一请求。
    fn request_save_as(&mut self, serial: u64, purpose: SaveRequestPurpose, default_name: String) -> bool {
        if self.pending_save.is_some() || self.inflight_save.is_some() || crate::dialog::busy() {
            self.save_busy_message();
            return false;
        }
        self.pending_save = Some(SaveRequest { serial, purpose, default_name });
        true
    }

    fn save_dialog_dir_for(&self, serial: u64) -> Option<std::path::PathBuf> {
        let (is_main, idx) = self.locate_doc_serial(serial)?;
        let d = if is_main { &self.docs[idx] } else { &self.detached[idx].doc };
        d.path.as_ref().and_then(|p| p.parent().map(|x| x.to_path_buf())).filter(|x| x.is_dir())
            .or_else(|| self.project.as_ref().map(|p| p.root().to_path_buf()).filter(|x| x.is_dir()))
    }
    fn save_request_target_exists(&self, req: &SaveRequest) -> bool {
        match req.purpose {
            SaveRequestPurpose::Ordinary => self.locate_doc_serial(req.serial).is_some(),
            SaveRequestPurpose::CloseMainQueue => matches!(self.locate_doc_serial(req.serial), Some((true, _))),
            SaveRequestPurpose::CloseDetached(vid) => self.detached.iter().any(|w| w.id == vid && w.doc.serial == req.serial),
        }
    }

    fn invalidate_save_request(&mut self, req: &SaveRequest) {
        match req.purpose {
            SaveRequestPurpose::CloseMainQueue => {
                self.awaiting_save = None;
                self.pending_intent = None;
                self.save_queue.clear();
                self.close_victims.clear();
                self.last_error = Some("要保存的文档已关闭，已取消关闭".to_string());
            }
            SaveRequestPurpose::CloseDetached(_) => {
                self.last_error = Some("保存目标窗口已关闭，未保存".to_string());
            }
            SaveRequestPurpose::Ordinary => {
                self.last_error = Some("要保存的文档已关闭，未保存".to_string());
            }
        }
    }

    fn start_pending_save(&mut self, ctx: &egui::Context) {
        if self.inflight_save.is_some() { return; }
        let Some(req) = self.pending_save.as_ref() else { return; };
        if !self.save_request_target_exists(req) {
            let req = self.pending_save.take().unwrap();
            self.invalidate_save_request(&req);
            return;
        }
        if crate::dialog::busy() { ctx.request_repaint_after(std::time::Duration::from_millis(20)); return; }
        let req = self.pending_save.take().unwrap();
        let dir = self.save_dialog_dir_for(req.serial);
        crate::dialog::set_save_as_dir(dir);
        if let Some((k, picked)) = self.native_dialog_test.take() {
            if k == crate::dialog::Kind::SaveAs {
                let ticket = crate::dialog::inject_save_as_tracked(picked, ctx);
                self.inflight_save = Some(InflightSave { ticket, request: req });
                return;
            }
            self.native_dialog_test = Some((k, picked));
        }
        match crate::dialog::spawn_save_as_tracked(ctx.clone(), Some(req.default_name.clone())) {
            Some(ticket) => self.inflight_save = Some(InflightSave { ticket, request: req }),
            None => { self.save_busy_message(); self.pending_save = Some(req); ctx.request_repaint_after(std::time::Duration::from_millis(20)); }
        }
    }
    /// 对稳定文档身份执行另存为；成功后才做工程元数据/最近文件等外围工作。
    fn save_serial_as(&mut self, serial: u64, path: std::path::PathBuf) -> bool {
        let Some((is_main, idx)) = self.locate_doc_serial(serial) else {
            self.last_error = Some("要保存的文档已关闭，未保存".to_string());
            return false;
        };
        let err = {
            let doc = if is_main { &mut self.docs[idx] } else { &mut self.detached[idx].doc };
            if doc.stitch.is_some() {
                self.last_error = Some("拼接预览不能另存为新文件；Ctrl+S 会写回来源文档。".to_string());
                return false;
            }
            doc.save_as_commit(&path).err().map(|e| (e.to_string(), e.code))
        };
        if let Some((msg, code)) = err {
            let hint = if code == orditex_core::ErrCode::PermissionDenied {
                if self.lang == Lang::Zh { "\n没有权限写入这个位置：请改存到「文档」或工程目录（菜单：另存为…），或检查文件是否只读。" } else { "\nNo permission to write here. Choose Documents or the project folder via Save As, or check whether the file is read-only." }
            } else { "" };
            if let Some((m, i)) = self.locate_doc_serial(serial) {
                let d = if m { &mut self.docs[i] } else { &mut self.detached[i].doc };
                d.save_error = Some(msg.clone());
            }
            self.last_error = Some(format!("{}保存失败（{}）：{msg}{hint}", if self.lang == Lang::Zh { "" } else { "Save failed: " }, path.display()));
            return false;
        }
        if self.project.is_none() { self.touch_recent_file(&path); }
        else { crate::sidebar::actions::rescan_project(self); self.sync_saved_doc_word_count_for(serial); }
        self.last_error = None;
        true
    }
    fn cancel_close_save_for_detached(&mut self, vid: egui::ViewportId) {
        let matches = |r: &SaveRequest| matches!(r.purpose, SaveRequestPurpose::CloseDetached(v) if v == vid);
        if self.pending_save.as_ref().map(&matches).unwrap_or(false) { self.pending_save = None; }
        if self.inflight_save.as_ref().map(|x| matches(&x.request)).unwrap_or(false) { self.inflight_save = None; }
    }

    fn cancel_main_close_queue(&mut self) {
        self.awaiting_save = None;
        self.pending_intent = None;
        self.save_queue.clear();
        self.close_victims.clear();
    }

    fn finish_main_queue_save(&mut self, serial: u64) {
        let old = self.awaiting_save.take();
        if let Some((true, idx)) = self.locate_doc_serial(serial) {
            if let Some(old) = old {
                if self.save_queue.last() == Some(&old) {
                    if let Some(last) = self.save_queue.last_mut() { *last = idx; }
                }
            }
            if self.save_queue.last() == Some(&idx) { self.save_queue.pop(); }
        } else {
            self.pending_intent = None;
            self.save_queue.clear();
            self.close_victims.clear();
        }
    }

    fn handle_save_as_result(&mut self, req: SaveRequest, picked: Option<std::path::PathBuf>, ctx: &egui::Context) {
        match req.purpose {
            SaveRequestPurpose::Ordinary => {
                if let Some(path) = picked { let _ = self.save_serial_as(req.serial, path); }
            }
            SaveRequestPurpose::CloseMainQueue => {
                match picked {
                    Some(path) => {
                        if matches!(self.locate_doc_serial(req.serial), Some((true, _))) {
                            if self.save_serial_as(req.serial, path) { self.finish_main_queue_save(req.serial); }
                            else { self.cancel_main_close_queue(); }
                        } else { self.invalidate_save_request(&req); }
                    }
                    None => { self.cancel_main_close_queue(); self.notify_info(if self.lang == Lang::Zh { "未选择保存位置，已取消关闭".to_string() } else { "Save location not chosen; close cancelled".to_string() }); }
                }
            }
            SaveRequestPurpose::CloseDetached(vid) => {
                let still = self.detached.iter().any(|w| w.id == vid && w.doc.serial == req.serial);
                match picked {
                    Some(path) => {
                        if still {
                            if self.save_serial_as(req.serial, path) { self.close_detached_windows(ctx, &[vid]); }
                            else if self.last_error.is_none() { self.last_error = Some("保存失败，窗口没有关".to_string()); }
                        } else { self.last_error = Some("保存目标窗口已关闭，未保存".to_string()); }
                    }
                    None => { if still { self.notify_info(if self.lang == Lang::Zh { "未选择保存位置，窗口保留打开".to_string() } else { "Save location not chosen; window kept open".to_string() }); } }
                }
            }
        }
    }
    pub fn run_command(&mut self, id: CommandId) {
        match id {
            CommandId::DocSave => {
                // 连续预览换路径：拼接预览没有自己的磁盘文件，Ctrl+S = 把编辑分摊回各来源并写盘。
                if self.doc().stitch.is_some() {
                    let _ = self.stitch_save_to_sources();
                    return;
                }
                if self.doc().path.is_none() {
                    // 工程里新建的草稿：Ctrl+S 应直接落进工程根目录，而不是弹系统另存为
                    // （用户实机反馈：另存为默认落在运行账户目录，选别处还报没权限）。
                    if let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) {
                        let path = self.untitled_project_path(&root);
                        let serial = self.doc().serial;
                        let _ = self.save_serial_as(serial, path);
                    } else {
                        let serial = self.doc().serial;
                        let name = Self::default_save_name(self.doc());
                        if self.request_save_as(serial, SaveRequestPurpose::Ordinary, name) {
                            self.arm_save_as();
                            self.pending_dialog = Some(crate::dialog::Kind::SaveAs);
                        }
                    }
                } else if !self.doc_mut().save() {
                    // 已有路径写失败（只读/被占用/磁盘等）：保留原文件并显示带路径的错误，
                    // 不再自动弹另存为；需要换位置时用户可显式「另存为…」。
                    if self.last_error.is_none() {
                        if let Some(e) = self.doc().save_error.clone() {
                            let zh = self.lang == Lang::Zh;
                            let hint = if e.contains("permission_denied") || e.contains("只读") || e.contains("拒绝") {
                                if zh { "\n请检查文件/目录是否只读或被占用；可用「另存为…」改存到「文档」或工程目录。" }
                                else { "\nCheck whether the file/folder is read-only or locked; use Save As to write to Documents or the project folder." }
                            } else { "" };
                            self.last_error = Some(format!("{e}{hint}"));
                        }
                    }
                } else {
                    // Body saved successfully: keep Binder metadata in lock-step even before any rescan/restart.
                    self.sync_saved_doc_word_count();
                    if self.project.is_none() {
                        if let Some(path) = self.doc().path.clone() { self.touch_recent_file(&path); }
                    }
                }
            }
            CommandId::DocSaveAs => {
                if self.doc().stitch.is_some() {
                    let zh = self.lang == Lang::Zh;
                    let msg = if zh {
                        "拼接预览不另存为新文件：按 Ctrl+S 会把修改写回各自的来源文档。".to_string()
                    } else {
                        "A stitched preview is not saved as a new file: Ctrl+S writes changes back to each source document.".to_string()
                    };
                    self.sidebar.stitch_notice = Some(msg.clone());
                    self.last_error = Some(msg);
                    return;
                }
                let serial = self.doc().serial;
                let name = Self::default_save_name(self.doc());
                if self.request_save_as(serial, SaveRequestPurpose::Ordinary, name) {
                    self.arm_save_as();
                    self.pending_dialog = Some(crate::dialog::Kind::SaveAs);
                }
            }
            CommandId::DocClose => self.close_active(),
            CommandId::FmtBold => {
                if self.format_guarded() {
                    self.wrap_selection("**")
                }
            }
            CommandId::FmtItalic => {
                if self.format_guarded() {
                    self.wrap_selection("*")
                }
            },
            CommandId::FmtStrike => {
                if self.format_guarded() {
                    self.wrap_selection("~~")
                }
            },
            CommandId::FmtInlineCode => {
                if self.format_guarded() {
                    self.wrap_selection("`")
                }
            },
            // 段落级标记全走 `apply_line_mark`：它负责"先拆旧标记、再按行加新的"，
            // 并让有序列表**按行递增**（UI-32/33）。以前四个分支各自 `prefix_lines("… ")`，
            // 于是多行选区全是 `1.`、`1. x` 上点列表会变成 `- 1. x`。
            CommandId::FmtQuote => self.apply_line_mark(LineMark::Quote),
            CommandId::FmtListBullet => self.apply_line_mark(LineMark::Bullet),
            CommandId::FmtListOrdered => self.apply_line_mark(LineMark::Ordered),
            CommandId::FmtHeading => self.apply_line_mark(LineMark::Heading(1)),
            _ => {}
        }
    }

    /// 另存为的起始目录：当前文件所在目录 → 工程根。优先把用户带回能写的地方，而不是管理员账户主目录。
    fn save_dialog_dir(&self) -> Option<std::path::PathBuf> {
        self.doc()
            .path
            .as_ref()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .filter(|d| d.is_dir())
            .or_else(|| self.project.as_ref().map(|p| p.root().to_path_buf()).filter(|d| d.is_dir()))
    }

    fn arm_save_as(&mut self) {
        let dir = self.save_dialog_dir();
        crate::dialog::set_save_as_dir(dir);
    }

    fn save_as(&mut self, ctx: &egui::Context) {
        // STITCH-M03：任何普通另存为入口都先拒绝拼接预览，不弹另存对话框、不改路径、不写文件、不清脏。
        if self.stitch_refuse_foreign_save("另存为") { return; }
        let name = Self::default_save_name(self.doc());
        let serial = self.doc().serial;
        if self.request_save_as(serial, SaveRequestPurpose::Ordinary, name) {
            self.arm_save_as();
            self.pending_dialog = Some(crate::dialog::Kind::SaveAs);
        }
        let _ = ctx;
    }

    /// 工程内未落盘草稿的默认保存路径：工程根 + 文档标题（.md），重名自动加 -2/-3，绝不覆盖。
    fn untitled_project_path(&self, root: &std::path::Path) -> std::path::PathBuf {
        let raw = Self::default_save_name(self.doc());
        let clean: String = raw
            .chars()
            .map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c })
            .collect();
        let name = if clean.trim().is_empty() { "未命名.md".to_string() } else { clean };
        let first = root.join(&name);
        if !first.exists() {
            return first;
        }
        let p = std::path::Path::new(&name);
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("未命名");
        let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("md");
        for n in 2..10_000u32 {
            let cand = root.join(format!("{stem}-{n}.{ext}"));
            if !cand.exists() {
                return cand;
            }
        }
        root.join(format!("{stem}-new.{ext}"))
    }

    pub fn open_file_public(&mut self, ctx: &egui::Context) {
        self.open_file(ctx);
    }

    fn open_file(&mut self, ctx: &egui::Context) {
        crate::dialog::spawn(crate::dialog::Kind::OpenFile, ctx.clone());
    }

    /// 打开指定文件为新标签
    /// 扫 Markdown 标题填 `toc`（侧栏「目录」模式用）。
    /// 只认 ATX 标题（`#` 开头），跳过代码块里的 `#`。
    pub fn refresh_toc(&mut self) {
        let scanned = self.doc().buffer.len_bytes().min(TOC_MAX_BYTES) as u64;
        self.toc_scan_count = self.toc_scan_count.saturating_add(1);
        self.toc_scan_bytes = self.toc_scan_bytes.saturating_add(scanned);
        let key = (self.doc().serial, self.doc().buffer.version());
        let d = self.doc_mut();
        let (toc, truncated) = scan_headings_capped(&d.buffer, TOC_MAX_BYTES, TOC_MAX_ITEMS);
        d.toc = toc;
        d.toc_truncated = truncated;
        self.toc_sync_key = key;
        self.toc_pending_key = None;
        self.toc_refresh_due = 0.0;
    }

    /// 普通连续输入不再每个按键都复制并扫描整段正文：
    /// 切文档（serial 变化）立即扫；同一文档的普通编辑只记脏，停手 200ms 后扫一次（尾随防抖）。
    /// 标题/代码围栏/撤销/切标签后仍由同一扫描函数得到正确结果；跳转前可调 ensure_toc_fresh 立即校准。
    pub fn sync_active_toc(&mut self) {
        let key = (self.doc().serial, self.doc().buffer.version());
        if self.toc_sync_key == key {
            self.toc_pending_key = None;
            return;
        }
        if self.toc_sync_key.0 != key.0 {
            self.refresh_toc();
            self.sidebar.invalidate();
            return;
        }
        if self.toc_pending_key != Some(key) {
            self.toc_pending_key = Some(key);
            self.toc_refresh_due = self.ui_now + 0.20;
            return;
        }
        if self.ui_now >= self.toc_refresh_due {
            self.refresh_toc();
            self.sidebar.invalidate();
        }
    }

    /// 目录消费者（跳转等）在读取 `doc.toc` 前强制校准；平时仍走 200ms 尾随防抖。
    pub fn ensure_toc_fresh(&mut self) {
        let key = (self.doc().serial, self.doc().buffer.version());
        if self.toc_sync_key != key {
            self.refresh_toc();
            self.sidebar.invalidate();
        }
    }

    /// 按扩展名分发：md/txt 编辑；docx 导入后编辑并写回；epub/mobi 只读打开。

    /// 把第 `i` 个标签"拖出去"：**轻量方案——交给新进程**。
    ///
    /// 有路径且不脏 → 直接用那个文件开新窗口；脏就先存盘；没有路径（临时草稿）→
    /// 先写成一个草稿文件再开，绝不把没保存的内容丢掉。
    /// 把所有拆出去的文档收回 `docs`（关窗口、存会话之前调）。
    ///
    /// 收回来的顺序：先主窗口现有的，再按拆出顺序追加 —— 会话恢复后它们就是普通标签。
    pub fn merge_detached_back(&mut self) {
        if self.detached.is_empty() {
            return;
        }
        // 视口相关的状态要跟着一起清（ST-26）：不清的话，下次拆出窗口会以为
        // 「这个视口已经补过 DWM 边」「还在等它首帧」，或者拖拽状态永远挂着一个不存在的视口。
        let ids: Vec<egui::ViewportId> = self.detached.iter().map(|w| w.id).collect();
        for id in &ids { self.cancel_close_save_for_detached(*id); }
        for w in self.detached.drain(..) {
            // 记下"这几份是从拆窗收回来的"：关窗确认列表要给它们加标记（UI-42）
            self.merged_serials.push(w.doc.serial);
            self.docs.push(w.doc);
        }
        self.child_rects.clear();
        self.polished_children.retain(|v| !ids.contains(v));
        self.child_hwnd.retain(|(v, _)| !ids.contains(v));
        self.child_boot.retain(|(v, _)| !ids.contains(v));
        if self.pending_focus.map(|v| ids.contains(&v)).unwrap_or(false) {
            self.pending_focus = None;
        }
        if self.drag_out.map(|(v, _, _)| ids.contains(&v)).unwrap_or(false) {
            self.drag_out = None;
        }
        self.active = self.active.min(self.docs.len().saturating_sub(1));
        self.last_active = usize::MAX;
    }

    /// 每帧：子窗口压在标签条上就亮高亮，**左键由按下变松开那一帧**把它收回（UI-41）。
    ///
    /// 为什么读系统左键状态（`win::cursor_screen_points` → `GetAsyncKeyState`）而不是
    /// egui 的事件：拖动窗口边框进的是系统模态移动循环，egui 这一路根本收不到那次拖动；
    /// 而"松手"这件事只在这一帧拿得到 —— 早了就是"把窗口从用户手里抢走"。
    pub fn drag_back_tick(&mut self, ctx: &egui::Context, down: bool) -> Option<egui::ViewportId> {
        let outer = ctx.input(|i| i.viewport().outer_rect);
        self.drag_back_tick_at(ctx, down, outer)
    }

    /// 同上，但主窗口外框由调用方给（无头测试里 `viewport().outer_rect` 是 `None`）。
    ///
    /// 判定全在 [`crate::ui::tabs::drop_hits_strip`]（纯几何），这里只负责
    /// "什么时候算数"和"收哪个"。
    pub fn drag_back_tick_at(
        &mut self,
        ctx: &egui::Context,
        down: bool,
        main_outer: Option<egui::Rect>,
    ) -> Option<egui::ViewportId> {
        let released = self.drag_back_down && !down;
        let pressed = !self.drag_back_down && down;
        let Some(main_outer) = main_outer else {
            self.drag_back_down = down;
            self.drag_back_rect = None;
            return None;
        };
        // 候选：外框压在标签条上、中心在主窗口里，而且
        // · 不是刚拆出去还在"开机"的那几帧（那时窗口本来就压在光标底下，见 `child_boot`）
        // · 不是正被 `drag_out` 拎着走的那一趟（拖标签甩窗口的路上不算"拖回来"）
        let hit = if self.drag_out.is_some() {
            None
        } else {
            self.child_rects
                .iter()
                .find(|(v, r)| {
                    crate::ui::tabs::drop_hits_strip(*r, main_outer)
                        && !self.child_boot.iter().any(|(bv, n)| bv == v && *n > 0)
                })
                .map(|(v, r)| (*v, *r))
        };
        if pressed {
            // 这一趟是从标签条**外面**开始的吗？在条上按下去 = 用户想用它（点正文、点按钮），
            // 不是想收回 —— 那种情况松手不许收，否则窗口会从手底下消失。
            self.drag_back_armed = hit.is_none();
        }
        self.drag_back_down = down;
        // 高亮位置换算成**主窗口客户区**坐标（`ui/tabs.rs` 直接用这个坐标画）
        let origin = ctx
            .input(|i| i.viewport().inner_rect)
            .map(|r| r.min)
            .unwrap_or(main_outer.min);
        self.drag_back_rect = hit.map(|(_, r)| r.translate(-origin.to_vec2()));
        if hit.is_some() || down {
            // 拖窗口期间主窗口收不到输入（系统在模态移动循环里），得自己续帧，
            // 否则"靠近标签条"的高亮要等下一次输入才出现，看着就是没反应。
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        if !released {
            return None;
        }
        let armed = self.drag_back_armed;
        self.drag_back_armed = false; // 一次按下只收回一次
        if !armed {
            return None;
        }
        let (vid, _) = hit?;
        self.merge_back_from_drag(ctx, vid).then_some(vid)
    }

    /// 把一个拆出去的窗口收回主窗口的标签栏（UI-41：拖回标签条松手）。
    ///
    /// 和 [`Self::merge_detached_back`]（关主窗口 / 存会话）是两条路：这条只收**一个**，
    /// 放回它原来那个标签位，并立刻聚焦。
    pub fn merge_back_from_drag(&mut self, ctx: &egui::Context, vid: egui::ViewportId) -> bool {
        let Some(pos) = self.detached.iter().position(|w| w.id == vid) else {
            return false;
        };
        let w = self.detached.remove(pos);
        let at = w.origin.min(self.docs.len());
        let title = w.doc.title.clone();
        let dirty = w.doc.dirty;
        self.docs.insert(at, w.doc);
        self.active = at;
        self.last_active = usize::MAX;
        // 视口相关状态全清（和 ST-26 同一套口径）：不清的话下次拆窗会以为
        // "这个视口已经补过 DWM 边 / 还在等它首帧"，或者拖拽状态永远挂着一个不存在的视口。
        self.polished_children.retain(|v| *v != vid);
        self.child_hwnd.retain(|(v, _)| *v != vid);
        self.child_boot.retain(|(v, _)| *v != vid);
        self.child_rects.retain(|(v, _)| *v != vid);
        if self.pending_focus == Some(vid) {
            self.pending_focus = None;
        }
        self.cancel_close_save_for_detached(vid);
        if self.drag_out.map(|(v, _, _)| v == vid).unwrap_or(false) {
            self.drag_out = None;
        }
        if self.pending_child_pos.map(|(v, _)| v == vid).unwrap_or(false) {
            self.pending_child_pos = None;
        }
        self.drag_back_rect = None;
        // 真把原生窗口关掉：`detached` 里没它了，下一帧不会再 `show_viewport_immediate`
        // 画它，但窗口本身得收到 Close 才走。
        ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Close);
        let _ = (title, dirty);
        true
    }

    /// 关窗确认里要列出的文档名（UI-42）。
    ///
    /// 从拆窗收回来的那几份要带标记：用户刚才看着那几个窗口，确认框里只给一串名字，
    /// 他会以为"窗口没了 = 内容也没了"。标记按 `serial` 认，不按名字（可能重名）。
    pub fn close_confirm_titles(&self) -> Vec<String> {
        let zh = self.lang == Lang::Zh;
        self.close_victims
            .iter()
            .filter_map(|&i| self.docs.get(i))
            .map(|d| {
                if self.merged_serials.contains(&d.serial) {
                    if zh {
                        format!("{}（拆出窗口）", d.title)
                    } else {
                        format!("{} (detached window)", d.title)
                    }
                } else {
                    d.title.clone()
                }
            })
            .collect()
    }

    /// 从**外部**打开一个文件（资源管理器双击 / 命令行 / 另一个 orditex 进程转发）：
    /// 开一个**新窗口**，走同进程立即视口——和"启动时单开一个 md/txt"是同一档形态。
    ///
    /// 规则：
    /// - md / txt → 新窗口（没有标签栏、没有侧栏，就是这一份文档）
    /// - 已经在标签栏或别的窗口里开着 → 不再开第二个，把那个提到前面
    /// - docx / epub / mobi 这类要转换或只读的 → 交回 [`Self::open_any`]（当标签打开），
    ///   它们本来就是"在应用里看的东西"，开一堆窗口反而乱
    pub fn open_in_new_window(&mut self, path: std::path::PathBuf) -> bool {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "md" | "markdown" | "txt") {
            self.open_any(path);
            return false;
        }
        if self.focus_if_open(&path) {
            return true;
        }
        let Some(doc) = Document::from_path(path.clone()) else {
            // 打开失败（权限/文件没了）：退回通用路径，它会把错误报出来
            self.open_any(path);
            return false;
        };
        self.detach_seq += 1;
        let id = egui::ViewportId::from_hash_of(("orditex-detach", self.detach_seq));
        // 外部开出来的窗口本来就不在标签栏里 → 收回时追加到末尾
        let origin = self.docs.len();
        self.detached.push(DetachedWin { id, doc, origin });
        // 让新窗口一出现就在前台（下一帧在 draw_detached_windows 里发）
        self.pending_focus = Some(id);
        true
    }

    /// 这个文件是不是已经开着（标签里或拆出去的窗口里）？开着就把它提到前面。
    fn focus_if_open(&mut self, path: &std::path::Path) -> bool {
        let same = |a: &std::path::PathBuf| -> bool {
            if a == path {
                return true;
            }
            match (std::fs::canonicalize(a), std::fs::canonicalize(path)) {
                (Ok(x), Ok(y)) => x == y,
                _ => false,
            }
        };
        if let Some(i) = self.docs.iter().position(|d| d.path.as_ref().map(&same).unwrap_or(false)) {
            self.active = i;
            self.last_active = usize::MAX;
            return true;
        }
        if let Some(k) = self.detached.iter().position(|w| w.doc.path.as_ref().map(&same).unwrap_or(false)) {
            let id = self.detached[k].id;
            self.pending_focus = Some(id);
            return true;
        }
        false
    }

    /// 把第 `i` 个标签拆到一个**独立窗口**里。
    ///
    /// 默认走「同进程立即视口」：一个进程、一份 OpenGL 上下文、一根字体缓存，
    /// 第二个窗口只多十几 MB（改之前是每窗口一个新进程，实测 +110 MB 工作集，
    /// 见 docs/25 8.4）。`ORDITEX_DETACH_PROCESS=1` 保留老的新进程路线做 A/B。
    pub fn detach_tab(&mut self, i: usize) {
        let _ = self.detach_tab_ex(i);
    }

    /// 同上，但把新窗口的视口 id 交回去（拖拽甩出要拿它让窗口跟着光标走）。
    pub fn detach_tab_ex(&mut self, i: usize) -> Option<egui::ViewportId> {
        if i >= self.docs.len() {
            return None;
        }
        // CARD-M01：拼接预览是专用多来源+基线指纹+写回流程，不得放入通用拆窗生命周期（否则保存变普通另存为、丢弃/关闭语义丢失）。
        if self.docs[i].stitch.is_some() {
            self.last_error = Some(if self.lang == Lang::Zh { "拼接预览不能拆成独立窗口；请先保存到来源、结束预览后再拆出普通文档。".to_string() } else { "A stitched preview cannot be detached. Save it back to its sources or finish the preview first.".to_string() });
            return None;
        }
        if std::env::var("ORDITEX_DETACH_PROCESS").is_ok() {
            self.detach_tab_as_process(i);
            return None;
        }
        let prev_active_serial = self.docs.get(self.active).map(|d| d.serial);
        let doc = self.docs.remove(i);
        let removed_serial = doc.serial;
        self.detach_seq += 1;
        let id = egui::ViewportId::from_hash_of(("orditex-detach", self.detach_seq));
        self.detached.push(DetachedWin { id, doc, origin: i });
        // 主窗口至少要留一个标签，并且别让 active 越界；拆的是后台标签时保持原活动文档不变。
        if self.docs.is_empty() {
            self.docs.push(Document::untitled(self.lang));
            self.active = 0;
        } else {
            self.active = prev_active_serial
                .filter(|s| *s != removed_serial)
                .and_then(|s| self.docs.iter().position(|d| d.serial == s))
                .unwrap_or_else(|| i.min(self.docs.len() - 1));
        }
        self.last_active = usize::MAX;
        Some(id)
    }

    /// 拆窗前的「先把脏内容落盘」。返回 false = 保存失败，**不要继续拆**。
    ///
    /// 以前这里是 `let _ = self.docs[i].save();`：保存失败照样 spawn 新进程 + `remove_tabs`，
    /// 内存里的脏内容随标签一起消失，新窗口打开的是磁盘旧版（ST-19）。
    pub fn detach_save_first(&mut self, i: usize) -> bool {
        if i >= self.docs.len() {
            return false;
        }
        if !self.docs[i].dirty {
            return true;
        }
        let serial = self.docs[i].serial;
        if self.docs[i].save() {
            self.sync_saved_doc_word_count_for(serial);
            return true;
        }
        let detail = self.docs[i].save_error.clone().unwrap_or_else(|| "未知原因".to_string());
        self.last_error = Some(if self.lang == Lang::Zh {
            format!("没有拆出去：这份文档保存失败（{detail}）。先处理保存问题，免得丢内容")
        } else {
            format!("Not detached: saving failed ({detail})")
        });
        false
    }

    /// 老路线：起一个新进程打开这份文件（`ORDITEX_DETACH_PROCESS=1` 时用）。
    fn detach_tab_as_process(&mut self, i: usize) {
        if i >= self.docs.len() {
            return;
        }
        if !self.detach_save_first(i) {
            return;
        }
        let target = {
            let d = &self.docs[i];
            match d.path.clone() {
                Some(p) => p,
                None => {
                    let dir = crate::config::appdata_dir().unwrap_or_else(std::env::temp_dir);
                    let _ = std::fs::create_dir_all(&dir);
                    let path = Self::unique_untitled_path(&dir, if self.lang == Lang::Zh { "脱离的草稿" } else { "detached" });
                    let text = {
                        use orditex_core::TextBuffer;
                        d.buffer.slice(0..d.buffer.len_bytes()).to_string()
                    };
                    if let Err(e) = std::fs::write(&path, text) {
                        self.last_error = Some(format!("没有拆出去：草稿写不进 {}（{e}）", path.display()));
                        return;
                    }
                    path
                }
            }
        };
        if let Ok(exe) = std::env::current_exe() {
            // `--allow-multi` 跳过单实例限制：否则新进程只会把文件转回本窗口
            let _ = std::process::Command::new(exe)
                .arg("--allow-multi")
                .arg(&target)
                .spawn();
        }
        self.remove_tabs(&[i]);
    }


    /// 只读文档翻页（epub/mobi 按章）。`delta` 为 ±1。
    pub fn page_step(&mut self, delta: i32) {
        let (len, cur) = (self.doc().pages.len(), self.doc().page);
        if len == 0 {
            return;
        }
        let next = (cur as i32 + delta).clamp(0, len as i32 - 1) as usize;
        if next == cur {
            return;
        }
        let text = {
            let d = self.doc();
            d.pages.get(next).cloned().unwrap_or_default()
        };
        let d = self.doc_mut();
        d.page = next;
        d.buffer = DocBuffer::from_text(text);
        d.cursor = 0;
        d.anchor = None;
        d.dirty = false;
    }

    // ============================================================ F-41：编辑器内 Ctrl+点击相对 Markdown 链接

    /// F-41：源码字节 `byte` 落在「真正的链接文字」上时返回该链接（仅编辑器拥有键盘时）。
    /// 只读：不打开、不改稿；Ctrl+hover 的手型反馈也用它。
    pub fn editor_link_at(&self, byte: usize) -> Option<crate::mdmark::MdLink> {
        if !self.editor_owns_keyboard() {
            return None;
        }
        let d = self.doc();
        let text = d.buffer.slice(0..d.buffer.len_bytes()).to_string();
        crate::mdmark::link_at(&text, byte)
    }

    /// F-41：Ctrl+点击编辑器里的链接。
    ///
    /// 返回 `true` = 这一下已经作为链接手势消费（编辑器**不要**再定位光标 / 改选区 / 计连击）；
    /// `false` = 不是链接文字，或当前不在工程里 / 活动文档不在工程根下 → 按普通点击处理。
    ///
    /// 行为：
    /// - 工程内相对 `.md` / `.markdown` / `.txt` 且目标存在 → 沿用 [`Self::open_file_at`] 打开
    ///   （已在标签里就切过去），不写盘、不动来源稿正文；符号链接把目标带到工程根外则不打开。
    /// - 目标不存在 → 编辑器不静默：写入 `last_error`（下一帧变为可见错误 toast），说明原始链接、
    ///   解析后的工程内路径，并提示可用「工程体检」(Ctrl+Shift+E) 查看断链；若是已归档文档的原路径，
    ///   额外说明它已归档、可从回收站还原。
    /// - 外链 scheme（http/https/mailto/…）、纯锚点、绝对路径、越界等 → 安全忽略（不打开、不提示、不改稿）。
    /// - 目标存在但不是 `md/markdown/txt`（图片/附件）或指向目录 → 不当作稿件打开；目录给可见说明。
    pub fn activate_editor_link(&mut self, byte: usize) -> bool {
        let Some(link) = self.editor_link_at(byte) else {
            return false;
        };
        let zh = self.lang == Lang::Zh;
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else {
            return false; // 不在工程模式：Ctrl+点击不具备工程内跳转语义，照常定位光标
        };
        let Some(doc_path) = self.doc().path.clone() else {
            return false;
        };
        let Ok(src) = doc_path.strip_prefix(&root) else {
            return false; // 活动文档不在工程根下（比如同时开了工程外的文件）
        };
        let src_rel = src.to_string_lossy().replace('\\', "/");
        let Some(rel) = crate::mdmark::resolve_project_link(&src_rel, &link.dest) else {
            // 外链 / 纯锚点 / 绝对路径 / 越界 / 非法：安全忽略，不打开、不改稿、不弹错。
            return true;
        };
        // `.orditex/` 是工程元数据与归档区，不作为可打开稿件。
        if rel == ".orditex" || rel.starts_with(".orditex/") {
            return true;
        }
        let target = rel.split('/').fold(root.clone(), |p, seg| p.join(seg));
        let raw = link.dest.trim();
        if !target.exists() {
            let archived = self
                .project
                .as_ref()
                .map(|p| {
                    p.archived_docs()
                        .into_iter()
                        .filter_map(|a| p.archive_origin(&a))
                        .any(|o| o.replace('\\', "/") == rel)
                })
                .unwrap_or(false);
            let msg = if archived {
                if zh {
                    format!(
                        "链接目标「{raw}」对应的文档已归档，不在原位置（{rel}）。稿件没有被修改；可在左栏回收站里还原它，或用「工程体检」(Ctrl+Shift+E) 查看断链。"
                    )
                } else {
                    format!(
                        "The link target \"{raw}\" is archived and no longer at its original path ({rel}). The draft was not changed; restore it from Trash in the left Binder, or run Project health (Ctrl+Shift+E) to review broken links."
                    )
                }
            } else if zh {
                format!(
                    "链接目标不存在：「{raw}」→ 工程内路径 {rel}。稿件没有被修改；可在「工程体检」(Ctrl+Shift+E) 查看断链。"
                )
            } else {
                format!(
                    "Link target not found: \"{raw}\" → project path {rel}. The draft was not changed; run Project health (Ctrl+Shift+E) to review broken links."
                )
            };
            self.last_error = Some(msg);
            return true;
        }
        if target.is_dir() {
            self.last_error = Some(if zh {
                format!("链接指向的是文件夹，不是文档：{rel}。没有打开任何文件。")
            } else {
                format!("The link points to a folder, not a document: {rel}. Nothing was opened.")
            });
            return true;
        }
        let ext = target
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "md" | "markdown" | "txt") {
            // 图片 / 附件等：GUI 的链接跳转只打开工程内 Markdown / 文本稿，安全忽略。
            return true;
        }
        // 目标存在：再校验真实路径仍在工程根内（防符号链接 / 目录联接把目标带到根外）。
        let inside = match (std::fs::canonicalize(&root), std::fs::canonicalize(&target)) {
            (Ok(r), Ok(t)) => t.starts_with(&r),
            _ => false,
        };
        if !inside {
            return true;
        }
        // 沿用既有打开入口：已在标签里就切过去，不在就新开；来源稿的 buffer / 磁盘字节都不动。
        self.open_file_tab_raw(target);
        true
    }

    pub fn open_any(&mut self, path: std::path::PathBuf) {
        // **体积闸门**（PF-02）：`docs/00` S10 写了">200MB 只读、>2GB 拒绝"，
        // 但代码里只有 5MB 切分片——2.1GB 的文件照开，峰值 4.5GB、卡近 10 秒。
        if let Ok(m) = std::fs::metadata(&path) {
            let size = m.len();
            if size > 2 << 30 {
                self.last_error = Some(if self.lang == Lang::Zh {
                    format!(
                        "《{}》有 {:.1} GB，超过 2 GB 上限，不打开（防止把内存吃光）",
                        path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
                        size as f64 / (1u64 << 30) as f64
                    )
                } else {
                    format!("File is {:.1} GB, over the 2 GB limit", size as f64 / (1u64 << 30) as f64)
                });
                return;
            }
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "docx" => self.import_docx_at(&path),
            "epub" | "mobi" => self.open_readonly(&path),
            _ => self.open_file_at(path),
        }
    }

    /// 只读打开（epub / mobi）：正文抽出来**能正确读**，但不允许改。
    pub fn open_readonly(&mut self, path: &std::path::Path) {
        // 1) 体积闸门：几百 MB 的书会把解析器拖死（真机上直接退出过），
        //    先明确拒绝，别让用户以为"崩了"。
        const MAX_RO: u64 = 24 << 20;
        if let Ok(m) = std::fs::metadata(path) {
            if m.len() > MAX_RO {
                self.last_error = Some(if self.lang == Lang::Zh {
                    format!(
                        "这个文件 {:.0} MB，超过只读打开的 {} MB 上限；请先拆分或用别的方式查看",
                        m.len() as f64 / 1048576.0,
                        MAX_RO / 1048576
                    )
                } else {
                    format!("File is too large ({:.0} MB) to open read-only", m.len() as f64 / 1048576.0)
                });
                return;
            }
        }
        match orditex_convert::open(path) {
            Ok(orditex_convert::Opened::Readonly(rd)) => {
                // 2) 没有文本层 = 扫描件（图片）。现在没有 OCR（docs/25 D4），
                //    与其打开一个空白页，不如直接说清楚。
                if rd.full_text().trim().is_empty() {
                    self.last_error = Some(if self.lang == Lang::Zh {
                        format!(
                            "《{}》没有可抽取的文字层",
                            rd.title
                        )
                    } else {
                        format!("{} has no text layer", rd.title)
                    });
                    return;
                }
                let mut doc = Document::untitled(self.lang);
                doc.title = rd.title.clone();
                doc.pages = rd.chapters.iter().map(|c| c.text.clone()).collect();
                doc.page = 0;
                doc.buffer = DocBuffer::from_text(
                    doc.pages.first().cloned().unwrap_or_default(),
                );
                doc.toc = rd.toc.iter().map(|t| (t.level.max(1) as usize, t.title.clone())).collect();
                doc.path = Some(path.to_path_buf());
                doc.readonly = true;
                doc.show_welcome = false;
                self.docs.push(doc);
                self.active = self.docs.len() - 1;
                self.last_error = Some(if self.lang == Lang::Zh {
                    format!("{}（只读）", rd.title)
                } else {
                    format!("{} (read-only)", rd.title)
                });
            }
            Ok(_) => self.last_error = Some("这个文件不是只读格式".into()),
            Err(e) => self.last_error = Some(format!("{e}")),
        }
    }

    /// 普通 md/txt 的打开落点（防工程/文件模式串窗）：
    /// 当前工程内的文件→加标签；别工程的文件→新工程主窗口；工程窗外普通文件→新文件模式主窗口；
    /// 当前是文件模式时：普通文件→加标签，属于某工程→新工程主窗口。
    pub fn route_for_opening(&self, path: &std::path::Path) -> OpenRoute {
        let ext = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
        if !matches!(ext.as_str(), "md" | "markdown" | "txt") || !path.is_file() {
            return OpenRoute::CurrentTab;
        }
        let canon = |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let cur = self.project.as_ref().map(|p| canon(p.root()));
        let tgt = find_project_root(path).map(|r| canon(&r));
        match (&cur, &tgt) {
            (Some(c), Some(t)) if c == t => OpenRoute::CurrentTab,
            (_, Some(t)) => OpenRoute::NewProjectWindow(t.clone()),
            (Some(_), None) => OpenRoute::NewFileWindow,
            (None, None) => OpenRoute::CurrentTab,
        }
    }

    /// 需要独立模式窗口时起一个新的 orditex 主进程（`--allow-multi`；工程文件带 `--project`），
    /// 当前窗口的文档/工程/模式完全不动。返回 true 表示已走独立窗口（测试里只记录）。
    pub fn open_in_routed_window(&mut self, path: &std::path::Path) -> bool {
        let (project_root, label) = match self.route_for_opening(path) {
            OpenRoute::CurrentTab => return false,
            OpenRoute::NewProjectWindow(root) => (Some(root), "工程"),
            OpenRoute::NewFileWindow => (None, "文件"),
        };
        let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        self.spawned_mode_windows.push((project_root.clone(), abs.clone()));
        if !self.spawn_mode_windows_enabled { return true; }
        let exe = match std::env::current_exe() {
            Ok(e) => e,
            Err(e) => { self.last_error = Some(format!("无法打开新{label}窗口：{e}")); return true; }
        };
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("--allow-multi");
        if let Some(root) = project_root.as_ref() { cmd.arg(format!("--project={}", root.display())); }
        cmd.arg(&abs);
        if let Err(e) = cmd.spawn() { self.last_error = Some(format!("无法打开新{label}窗口：{e}")); }
        true
    }

    pub fn open_file_at(&mut self, path: std::path::PathBuf) {
        if self.open_in_routed_window(&path) { return; }
        self.open_file_tab_raw(path);
    }

    fn open_file_tab_raw(&mut self, path: std::path::PathBuf) {
        // 同一个文件已经在标签里：切过去，不再开一个（e2e-b 发现会重复开）
        if let Some(i) = self.docs.iter().position(|d| d.path.as_deref() == Some(path.as_path())) {
            self.active = i;
            return;
        }
        // 体积闸门（PF-02）：文件→打开 / 双击 / 最近列表也走这条路，闸门必须在这里
        let gate = size_gate(&path, self.lang == Lang::Zh);
        if let SizeGate::Refuse(msg) = &gate {
            self.last_error = Some(msg.clone());
            return;
        }
        // 打开失败不能静默（PF-10）：以前 `if let Some(doc)` 什么也不说，
        // 用户拖一个目录进来、点「打开」之后界面毫无反应，以为自己点错了。
        if path.is_dir() {
            self.last_error = Some(if self.lang == Lang::Zh {
                format!("{} 是个目录，不是文件", path.display())
            } else {
                format!("{} is a folder, not a file", path.display())
            });
            return;
        }
        if !path.exists() {
            self.last_error = Some(if self.lang == Lang::Zh {
                format!("文件不存在：{}", path.display())
            } else {
                format!("File not found: {}", path.display())
            });
            return;
        }
        let opened = Document::from_path(path.clone());
        let Some(mut doc) = opened else {
            self.last_error = Some(if self.lang == Lang::Zh {
                format!("打不开 {}（可能是编码/权限/占用问题）", path.display())
            } else {
                format!("Cannot open {}", path.display())
            });
            return;
        };
        {
            self.anchor_doc_to_project(&mut doc);
            if let SizeGate::ReadOnly(msg) = &gate {
                doc.readonly = true;
                self.last_error = Some(msg.clone());
            }
            // 拿不到锁 = 另一个实例正开着它。降为只读并告知，绝不静默双写（e2e-c 56）
            if let Some(msg) = doc.io.lock_err.clone() {
                doc.readonly = true;
                let now = 0.0; // ui() 里会用真实时间补
                let _ = now;
                self.last_error = Some(msg);
            }
            // 崩溃恢复失败：只读 + 明说（别让用户对着旧内容继续编辑再保存）
            if let Some(msg) = doc.io.replay_err.clone() {
                doc.readonly = true;
                self.last_error = Some(msg);
            }
            self.docs.push(doc);
            self.active = self.docs.len() - 1;
            self.refresh_toc();
        }
        // 只有文件模式独立打开普通文档才进「最近文件」；工程内部 md 即使被单独打开也不混入。
        if self.project.is_none() { self.touch_recent_file(&path); }
    }

    /// 只读拦截 + 包标记。工具栏的上标/下标走这里（`wrap_selection` 是私有的）。
    pub fn wrap_selection_guarded(&mut self, mark: &str) {
        if self.format_guarded() {
            self.wrap_selection(mark);
        }
    }

    /// 光标落在某个已有格式里、又没有选区时，再点同一个按钮 = **拆掉这层标记**（UI-34）。
    ///
    /// UI-25 只做了"选中同一标记再按一次=取消"；光标在 `**x**` 里（不选中）时，
    /// 点 B 以前会再插一对 `**` 变成 `**|****x**`。这里认"光标被哪一对标记包着"，
    /// 从内侧切掉 `mark.len()` 个字节：`***x***` 点 B 只降一层（`*x*`）。
    fn clear_mark_at_cursor(&mut self, mark: &str) -> bool {
        let len = self.doc().buffer.len_bytes();
        let (line_no, _) = self.doc().line_col();
        let line_start = self.doc().buffer.line_to_byte(line_no).unwrap_or(0);
        let line = self.doc().buffer.line(line_no).to_string();
        let at = self.doc().cursor.saturating_sub(line_start).min(line.len());
        let Some((lcut, rcut)) = crate::mdmark::enclosing_mark(&line, at, mark) else {
            return false;
        };
        let l0 = line_start + lcut.start;
        let l1 = line_start + lcut.end;
        let r0 = line_start + rcut.start;
        let r1 = line_start + rcut.end;
        if r1 > len {
            return false;
        }
        let (old, middle) = {
            let buf = &self.doc().buffer;
            (buf.slice(l0..r1).to_string(), buf.slice(l1..r0).to_string())
        };
        // 光标落在被切掉的左标记之后 → 跟着左移；右标记在光标之后，不影响
        let new_cursor = self.doc().cursor.saturating_sub(l1 - l0);
        let doc = self.doc_mut();
        if doc.buffer.replace(l0..r1, &middle).is_err() {
            return false;
        }
        doc.undo.record(l0, &old, &middle);
        doc.cursor = new_cursor.min(doc.buffer.len_bytes());
        doc.anchor = None;
        doc.dirty = true;
        true
    }

    fn wrap_selection(&mut self, mark: &str) {
        let memo = self.sel_memo;
        let len = self.doc().buffer.len_bytes();
        // 没有选区（含上次的 memo 也用不上）→ 先问"光标是不是正落在这种格式里"
        let has_sel = self
            .doc()
            .selection()
            .or(memo)
            .map(|(x, y)| x.min(y) < y.max(x))
            .unwrap_or(false);
        if !has_sel && self.clear_mark_at_cursor(mark) {
            return;
        }
        let doc = self.doc_mut();
        // 选区可能已经过期（上一次加格式之后偏移整体挪了）：夹进文档范围，夹完还空就当没选。
        // 以前抓着过期偏移去 replace，第二次加格式就落到标记上，产出 `****x****`。
        let sel = doc
            .selection()
            .or(memo)
            .map(|(x, y)| (x.min(y).min(len), y.max(x).min(len)))
            .filter(|(a, b)| b > a);
        let Some((a, b)) = sel else {
            doc.insert_text(mark);
            doc.insert_text(mark);
            doc.cursor -= mark.len();
            return;
        };
        let inner = doc.buffer.slice(a..b).to_string();
        let m = mark.len();

        // ---- ① 同一个标记再来一次 = 取消（`**` 套 `**` 会拼成 `****x****`）----
        // 两种形态都要认：标记在选区**外面**（隐藏档下用户选中的就是 x），
        // 或者标记被一起框进了选区（全显示档下拖选会带上 `**x**`）。
        let before = if a >= m { doc.buffer.slice(a - m..a).to_string() } else { String::new() };
        let after = doc.buffer.slice(b..(b + m).min(len)).to_string();
        if before == mark && after == mark {
            let _ = doc.buffer.replace(b..b + m, "");
            let _ = doc.buffer.replace(a - m..a, "");
            // 选区跟着退回内容上：用户接着点别的格式还能叠
            doc.anchor = Some(a - m);
            doc.cursor = b - m;
            doc.dirty = true;
            return;
        }
        if let Some(stripped) = strip_wrapping(&inner, mark) {
            match doc.buffer.replace(a..b, &stripped) {
                Ok(_) => doc.undo.record(a, &inner, &stripped),
                Err(e) => {
                    self.last_error = Some(format!("取消格式失败（选区 {}..{}）：{e}", a, b));
                    return;
                }
            }
            doc.anchor = Some(a);
            doc.cursor = a + stripped.len();
            doc.dirty = true;
            return;
        }
        // **跨行选区要按行分别包**：渲染是行级的，`**a\nb**` 里第二行看不到开标记、
        // 会把 `**` 当正文画出来（用户报"跨行选取未在第一行末/第二行初补标记"）。
        // 正确做法：`**a**\n**b**` —— 每行各自成对。
        let wrapped = if inner.contains('\n') {
            inner
                .split('\n')
                .map(|line| {
                    if line.trim().is_empty() {
                        line.to_string()
                    } else {
                        format!("{mark}{line}{mark}")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            format!("{mark}{inner}{mark}")
        };
        match doc.buffer.replace(a..b, &wrapped) {
            Ok(_) => doc.undo.record(a, &inner, &wrapped),
            // **失败要说话**：落点不在字符边界/越界时以前是静默放弃，
            // 用户点了 B 什么都没有、也不知道为什么（静态审读 ST-05）。
            Err(e) => {
                self.last_error = Some(format!("加格式失败（选区 {}..{}）：{e}", a, b));
                return;
            }
        }
        // ---- ② 选区落在**内容**上，不是整段（含标记）----
        // 这样第二次点别的格式才会嵌进去（`**x**` + 删除线 = `**~~x~~**`），
        // 而不是把标记也包上（`~~**x**~~` 变成 `~~**~~x~~**~~`）。
        if inner.contains('\n') {
            // 跨行是每行各自成对，没有统一的内层：整块选上，用户看得见改了什么
            doc.anchor = Some(a);
            doc.cursor = a + wrapped.len();
        } else {
            doc.anchor = Some(a + m);
            doc.cursor = b + m;
        }
        doc.dirty = true;
    }

    /// 给选中的每一行设段落标记：**先拆旧标记，再按行加新的**。
    ///
    /// 用户报的两条（UI-32/33）都出在这里：
    /// ① 多行选区给每行加同一个 `1. `，于是全是 1.（有序列表必须按行递增，
    ///    而且要从选区第一行**已有的编号**接着数：从 `3. ` 起选就从 3 开始）；
    /// ② 只在行首插前缀、不认已有标记，于是在 `1. x` 上点无序列表得到 `- 1. x`
    ///    （旧标记变成了正文）。正确行为是**替换**：`- x`；标题 ↔ 列表同理。
    pub fn apply_line_mark(&mut self, mark: LineMark) {
        if !self.format_guarded() {
            return;
        }
        let memo = self.sel_memo;
        let doc = self.doc_mut();
        let len = doc.buffer.len_bytes();
        let old_cursor = doc.cursor.min(len);
        let sel = doc.selection().or(memo).map(|(x, y)| (x.min(y).min(len), y.max(x).min(len)));
        let single = sel.is_none();
        let (a, b) = sel.unwrap_or((doc.cursor.min(len), doc.cursor.min(len)));

        // 受影响的行：从选区头所在行到最后一行（标记是行级的，选区落在行中间也整行改）
        let first_line = doc.buffer.byte_to_line_col(a).map(|(l, _)| l).unwrap_or(1);
        let last_line = doc.buffer.byte_to_line_col(b).map(|(l, _)| l).unwrap_or(first_line).max(first_line);
        let block_start = doc.buffer.line_to_byte(first_line).unwrap_or(0);
        let mut block_end = doc.buffer.line_to_byte(last_line + 1).unwrap_or(len);

        // 逐行取「内容 + 原始行尾符」：行尾原样保留（CRLF 文档不能因为点个列表就变 LF）
        let mut lines: Vec<(String, String)> = Vec::new();
        for n in first_line..=last_line {
            let s = doc.buffer.line_to_byte(n).unwrap_or(len);
            let e = doc.buffer.line_to_byte(n + 1).unwrap_or(len);
            let raw = doc.buffer.slice(s..e).to_string();
            let content = doc.buffer.line(n).to_string();
            let term = if raw.len() >= content.len() { raw[content.len()..].to_string() } else { String::new() };
            lines.push((content, term));
        }
        // 文档以换行结尾时，ropé 会多出一个**空行**（`"a\nb\n"` 是 3 行）。
        // 全选之后给这个幽灵行也加 `3. ` 会凭空长出一行空列表项（用例
        // `ui32_crlf_document_keeps_its_line_endings` 就是这么红的）。整块末尾的空行不算。
        while lines.len() > 1 && block_end == len && lines.last().map(|(c, t)| c.is_empty() && t.is_empty()).unwrap_or(false) {
            lines.pop();
            let last_line = first_line + lines.len() - 1;
            block_end = doc.buffer.line_to_byte(last_line + 1).unwrap_or(len);
        }
        if lines.is_empty() {
            return;
        }
        // 行级标记也支持「再点一次取消」：受影响的行全部已经是这个标记时才拆掉；混合选区仍统一加标记。
        let same_mark = |b: &crate::mdmark::Block| match (mark, b) {
            (LineMark::Quote, crate::mdmark::Block::Quote)
            | (LineMark::Bullet, crate::mdmark::Block::Bullet)
            | (LineMark::Ordered, crate::mdmark::Block::Ordered(_)) => true,
            (LineMark::Heading(lv), crate::mdmark::Block::Heading(n)) => lv.clamp(1, 6) == *n,
            _ => false,
        };
        let all_same = lines
            .iter()
            .all(|(content, _)| same_mark(&crate::mdmark::scan_prefix(content).block));
        // 有序列表的起始编号：第一行原来就有编号就接着数（UI-32 的「尊重已有编号」）
        let start_no = match (mark, crate::mdmark::scan_prefix(&lines[0].0).block) {
            (LineMark::Ordered, crate::mdmark::Block::Ordered(n)) => n.max(1),
            _ => 1,
        };
        let mut new_block = String::new();
        let mut first_content = block_start;
        let mut first_existing_prefix = 0usize;
        let mut last_content_end = block_start;
        for (i, (content, term)) in lines.iter().enumerate() {
            let pre = crate::mdmark::scan_prefix(content);
            let indent = &content[..pre.indent.min(content.len())];
            let body = &content[pre.len.min(content.len())..];
            let marker = if all_same {
                String::new()
            } else {
                match mark {
                    LineMark::Quote => "> ".to_string(),
                    LineMark::Bullet => "- ".to_string(),
                    LineMark::Ordered => format!("{}. ", start_no + i as u32),
                    LineMark::Heading(lv) => format!("{} ", "#".repeat(lv.clamp(1, 6) as usize)),
                }
            };
            if i == 0 {
                first_existing_prefix = content.len().saturating_sub(body.len());
                first_content = block_start + indent.len() + marker.len();
            }
            new_block.push_str(indent);
            new_block.push_str(&marker);
            new_block.push_str(body);
            new_block.push_str(term);
            last_content_end = block_start + new_block.len() - term.len();
        }
        let old_block = doc.buffer.slice(block_start..block_end).to_string();
        if old_block == new_block {
            // 标记完全没变（再点一次同一个按钮）：不动文本，但把光标放到标记后面，
            // 用户接着打字不会插在 `1. ` 前面
            doc.cursor = first_content.min(len);
            doc.anchor = if single { None } else { Some(first_content.min(len)) };
            return;
        }
        match doc.buffer.replace(block_start..block_end, &new_block) {
            Ok(_) => doc.undo.record(block_start, &old_block, &new_block),
            Err(e) => {
                self.last_error = Some(format!("加标记失败（{block_start}..{block_end}）：{e}"));
                return;
            }
        }
        doc.dirty = true;
        if single {
            if all_same {
                // 取消行首标记时把光标留在它原来的正文位置上（"- x" 末尾 → "x" 末尾），
                // 而不是丢回行首；行尾符不进入正文范围。
                let content_end = block_start + new_block.len().saturating_sub(lines[0].1.len());
                doc.cursor = old_cursor.saturating_sub(first_existing_prefix).clamp(block_start, content_end);
            } else {
                doc.cursor = first_content;
            }
            doc.anchor = None;
        } else {
            // 选区留在整块内容上：可以接着点下一个标记（连续操作的手感）
            doc.anchor = Some(first_content);
            doc.cursor = last_content_end.max(first_content);
        }
    }

    /// `Ctrl+1..6`（以及代码内直接调用）：将本行（或当前真实选区覆盖的行）设为标题 1..6；
    /// 已是同级标题时再次触发切回正文；`level = 0` 直接回正文。忽略 `sel_memo` 旧选区记忆。
    pub fn apply_heading_level(&mut self, level: u8) {
        self.set_paragraph_level(level, false);
    }

    /// 工具栏「段落样式」下拉入口：`level = 0` 正文，`1..=6` 标题 1..6（同级再选一次也切回正文）。
    /// 与键盘走同一套可撤销原子替换（修掉旧工具栏裸调 `buffer.replace` 不进撤销栈的问题）；
    /// 允许用 `sel_memo` 接住点击工具栏时可能被焦点逻辑清掉的选区。
    pub fn apply_toolbar_paragraph_style(&mut self, level: u8) {
        self.set_paragraph_level(level, true);
    }

    /// 段落样式统一下层实现：整块一次 `buffer.replace` + WAL + `undo.record`（Ctrl+Z 一步撤回整次变更）。
    /// 保留原缩进与 CRLF/LF 行尾符；剥掉旧行首块标记（`scan_prefix`）再写新标记，绝不叠出 `## # `。
    fn set_paragraph_level(&mut self, level: u8, use_sel_memo: bool) {
        if level > 6 || !self.format_guarded() {
            return;
        }
        let memo = if use_sel_memo { self.sel_memo } else { None };
        let lang_zh = self.lang == Lang::Zh;
        let res: Result<(), String> = 'run: {
            let doc = self.doc_mut();
            let len = doc.buffer.len_bytes();
            let old_cursor = doc.cursor.min(len);
            let sel = doc.selection().or(memo).map(|(x, y)| (x.min(y).min(len), y.max(x).min(len)));
            let single = sel.is_none();
            let (a, b) = sel.unwrap_or((old_cursor, old_cursor));

            let first_line = doc.buffer.byte_to_line_col(a).map(|(l, _)| l).unwrap_or(1);
            let last_line = doc.buffer.byte_to_line_col(b).map(|(l, _)| l).unwrap_or(first_line).max(first_line);
            let block_start = doc.buffer.line_to_byte(first_line).unwrap_or(0);
            let mut block_end = doc.buffer.line_to_byte(last_line + 1).unwrap_or(len);

            // 内容 + 原行尾符分开保存：CRLF 文档改完仍是 CRLF。
            let mut lines: Vec<(String, String)> = Vec::new();
            for n in first_line..=last_line {
                let s = doc.buffer.line_to_byte(n).unwrap_or(len);
                let e = doc.buffer.line_to_byte(n + 1).unwrap_or(len);
                let raw = doc.buffer.slice(s..e).to_string();
                let content = doc.buffer.line(n).to_string();
                let term = if raw.len() >= content.len() { raw[content.len()..].to_string() } else { String::new() };
                lines.push((content, term));
            }
            while !single && lines.len() > 1 && block_end == len && lines.last().map(|(c, t)| c.is_empty() && t.is_empty()).unwrap_or(false) {
                lines.pop();
                let last_l = first_line + lines.len() - 1;
                block_end = doc.buffer.line_to_byte(last_l + 1).unwrap_or(len);
            }
            if lines.is_empty() {
                break 'run Ok(());
            }

            // 同级标题再按一次 → 拆回正文；异级直接替换为新级别；level=0 → 正文。
            let all_same = level > 0
                && lines.iter().all(|(c, _)| matches!(crate::mdmark::scan_prefix(c).block, crate::mdmark::Block::Heading(n) if n == level));
            let marker = if all_same { String::new() } else if level == 0 { String::new() } else { format!("{} ", "#".repeat(level as usize)) };

            let mut new_block = String::new();
            let mut first_content = block_start;
            let mut first_existing_prefix = 0usize;
            let mut last_content_end = block_start;
            for (i, (content, term)) in lines.iter().enumerate() {
                let pre = crate::mdmark::scan_prefix(content);
                let ind_len = pre.indent.min(content.len());
                let body_off = pre.len.min(content.len());
                let indent = &content[..ind_len];
                let body = &content[body_off..];
                if i == 0 {
                    first_existing_prefix = body_off;
                    first_content = block_start + ind_len + marker.len();
                }
                new_block.push_str(indent);
                new_block.push_str(&marker);
                new_block.push_str(body);
                new_block.push_str(term);
                last_content_end = block_start + new_block.len() - term.len();
            }
            let old_block = doc.buffer.slice(block_start..block_end).to_string();
            if old_block == new_block {
                // 文本没变化：不产生空撤销步、不置 dirty。
                doc.cursor = old_cursor;
                if single { doc.anchor = None; }
                break 'run Ok(());
            }
            match doc.buffer.replace(block_start..block_end, &new_block) {
                Ok(_) => {
                    doc.io.append_wal(block_start, old_block.len(), &new_block);
                    doc.undo.record(block_start, &old_block, &new_block);
                }
                Err(e) => break 'run Err(format!("{block_start}..{block_end}: {e}")),
            }
            doc.dirty = true;

            let turn_off = level == 0 || all_same;
            let new_len = doc.buffer.len_bytes();
            if single {
                if turn_off {
                    // 拆回正文时把光标留在原正文字符位置（不跳回行首、不落到换行符上）。
                    let content_end = block_start + new_block.len().saturating_sub(lines[0].1.len());
                    let rel_body = old_cursor.saturating_sub(block_start).saturating_sub(first_existing_prefix);
                    let c = block_start.saturating_add(rel_body).clamp(block_start, content_end);
                    doc.cursor = Document::snap_byte(&doc.buffer, c).clamp(block_start, content_end);
                } else {
                    doc.cursor = first_content.min(new_len);
                }
                doc.anchor = None;
            } else {
                doc.anchor = Some(first_content.min(new_len));
                doc.cursor = last_content_end.max(first_content).min(new_len);
            }
            Ok(())
        };
        if let Err(e) = res {
            self.last_error = Some(if lang_zh {
                format!("段落样式修改失败（{e}）")
            } else {
                format!("Paragraph style change failed ({e})")
            });
        }
    }

    fn key_frame_begin(&mut self, ctx: &egui::Context) {
        self.key_viewport = ctx.viewport_id();
        // P3b：回收站家具不可见（侧栏收起/切到文件或目录/没工程）时，它的确认态与控件键盘焦点一律作废。
        if !(self.sidebar_open && self.project.is_some() && self.sidebar.mode() == crate::sidebar::Mode::Binder) {
            self.sidebar.trash_keyboard_focus = false;
            self.trash_confirm = None;
        }
        let owner = self.key_owner();
        if owner.is_editor() && self.last_key_owner != KeyOwner::Editor {
            // 层关掉了、键盘回到编辑器：层里残留的 egui 焦点（输入框 / 复选 / 按钮）一律交还，
            // 否则下一次键入会被已经看不见的旧控件吃掉。
            if let Some(id) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
        }
        self.last_key_owner = owner;
        self.key_stash = match owner {
            KeyOwner::Editor => None,
            KeyOwner::Layer(layer) => {
                let mut held = Vec::new();
                ctx.input_mut(|i| {
                    let mut keep = Vec::with_capacity(i.events.len());
                    for ev in i.events.drain(..) {
                        if Self::is_keyboard_event(&ev) {
                            held.push(ev);
                        } else {
                            keep.push(ev);
                        }
                    }
                    i.events = keep;
                });
                Some((layer, held))
            }
        };
    }

    fn key_frame_end(&mut self) {
        // 没被任何层接走的键盘事件（例如这一帧里层被键盘关掉了）就此丢弃，绝不落到编辑器。
        self.key_stash = None;
    }

    /// 键盘类事件：键入 / 按键 / 粘贴 / 复制剪切 / 输入法。指针事件不进暂存——
    /// 指针归各层自己的遮罩与 Area 命中决定，不参与「键盘主人」。
    fn is_keyboard_event(ev: &egui::Event) -> bool {
        matches!(
            ev,
            egui::Event::Key { .. }
                | egui::Event::Text(_)
                | egui::Event::Paste(_)
                | egui::Event::Copy
                | egui::Event::Cut
                | egui::Event::Ime(_)
        )
    }

    /// 把本帧暂存的键盘事件交还给指定层（它必须正是本帧的键盘主人）。
    /// 每帧每个事件只交付一次：下层（以及先画的编辑器）永远看不到它们。
    pub fn replay_keys_for(&mut self, layer: ModalLayer, ctx: &egui::Context) {
        if ctx.viewport_id() != self.key_viewport {
            return;
        }
        // 只有「暂存的主人 == 来取事件的层」才交出；别的层来问（比如每帧都会调用的 draw 入口）
        // 一律不动暂存，否则会把它丢掉。
        if self.key_stash.as_ref().map(|(l, _)| *l == layer).unwrap_or(false) {
            if let Some((_, evs)) = self.key_stash.take() {
                if !evs.is_empty() {
                    ctx.input_mut(|i| i.events.extend(evs));
                }
            }
        }
    }

    /// 层分发器只替该层消费了少数开关键（toggle / 导航）：把余下的键盘事件重新收好，
    /// 等该层绘制时再 `replay_keys_for` 还给它的输入框与自绘控件。
    fn restash_keys_for(&mut self, layer: ModalLayer, ctx: &egui::Context) {
        if ctx.viewport_id() != self.key_viewport {
            return;
        }
        let mut held = Vec::new();
        ctx.input_mut(|i| {
            let mut keep = Vec::with_capacity(i.events.len());
            for ev in i.events.drain(..) {
                if Self::is_keyboard_event(&ev) {
                    held.push(ev);
                } else {
                    keep.push(ev);
                }
            }
            i.events = keep;
        });
        if !held.is_empty() {
            self.key_stash = Some((layer, held));
        }
    }

    /// 当前开着的所有层，从低到高（诊断 / 回归用）。
    /// 非错误的轻量回执：走中性 info 提示，绝不进入 `last_error`（避免画成红色错误告警）。
    pub fn notify_info(&mut self, text: impl Into<String>) {
        self.toasts.push(crate::ui::toast::Toast::info_deferred(text));
    }

    /// 有带主体/底栏的模态对话框在前台时，提示条需要避让（普通 info 延后，错误移到右上角）。
    pub fn toast_modal_open(&self) -> bool {
        self.about_open
            || self.prefs_open
            || self.history_open
            || self.timeline_open
            || self.update_check.open
            || self.shortcuts_open
            || self.crash_open
            || self.clear_confirm_open
            || (self.close_confirm.is_some() && self.pending_intent.is_none())
    }

    pub fn modal_stack(&self) -> Vec<ModalLayer> {
        let mut v = Vec::new();
        let mut add = |on: bool, l: ModalLayer| {
            if on {
                v.push(l);
            }
        };
        add(self.about_open, ModalLayer::About);
        add(self.update_check.open, ModalLayer::CheckUpdate);
        // F-30：保存的搜索行内重命名 / 侧栏虚拟节点持有键盘焦点时，同样归 SidebarRename 层（编辑器让出键盘）。
        add(
            self.sidebar.renaming.is_some() || self.saved_rt.rename.is_some() || self.saved_rt.sidebar_focus,
            ModalLayer::SidebarRename,
        );
        add(self.find_open, ModalLayer::Findbar);
        add(self.prefs_open, ModalLayer::Prefs);
        add(self.shortcuts_open, ModalLayer::Shortcuts);
        add(self.crash_open, ModalLayer::Crash);
        add(self.import_report.is_some(), ModalLayer::ImportReport);
        add(self.history_open, ModalLayer::History);
        // P3b：回收站是左栏 L1 家具，展开本身不拦键盘；只有两段式确认、或键盘焦点真的停在
        // 回收站控件上（供 Enter/Space 激活）时才暂由 Trash 层持有键盘，Esc 先退它再回编辑器。
        add(
            self.trash_confirm.is_some() || (self.sidebar.trash_keyboard_focus && self.sidebar_open),
            ModalLayer::Trash,
        );
        add(self.inspector_open, ModalLayer::Inspector);
        add(self.timeline_open, ModalLayer::Timeline);
        // 旧只读合集连续预览入口已退役（换为侧栏 Ctrl+多选的可编辑拼接预览）；collection 字段/模块仅兼容保留，不再入栈。
        // 卡片 L2 只属于主窗激活文档；拆出窗口始终是普通编辑器/专用拼接流，不抢键盘。
        add(self.board_open && !self.in_child, ModalLayer::Corkboard);
        // 产品简化批三：人物与设定（提及表）UI 已撤，永不进入模态栈。
        add(self.replace_open, ModalLayer::Replace);
        add(self.stats_open, ModalLayer::Stats);
        add(self.health_open, ModalLayer::Health);
        add(self.project_open, ModalLayer::ProjectSearch);
        add(self.palette_open, ModalLayer::Palette);
        add(self.new_project_dlg.open || self.new_project_confirm.is_some(), ModalLayer::NewProject);
        add(
            self.docs.get(self.active).map(|d| d.conflict).unwrap_or(false),
            ModalLayer::ConflictConfirm,
        );
        add(self.find_confirm_all, ModalLayer::ReplaceAllConfirm);
        add(
            self.close_confirm.is_some() && self.pending_intent.is_none(),
            ModalLayer::CloseConfirm,
        );
        add(self.clear_confirm_open, ModalLayer::ClearData);
        v.sort();
        v
    }

    /// 当前键盘归谁：最上层的那一个；一层都没有时是编辑器。
    pub fn key_owner(&self) -> KeyOwner {
        match self.modal_stack().last() {
            Some(&l) => KeyOwner::Layer(l),
            None => KeyOwner::Editor,
        }
    }

    /// 编辑器此刻是否拥有键盘（键入、编辑快捷键、正文指针都看这一个答案）。
    pub fn editor_owns_keyboard(&self) -> bool {
        self.key_owner().is_editor()
    }

    /// Esc 在这一帧应该交给谁（`Some(层)` = 只由那一层处理；`None` = 没有层可关，Esc 不归浮层）。
    pub fn esc_target(&self) -> Option<ModalLayer> {
        self.key_owner().layer()
    }

    /// 收起浮动查找条并清理它的焦点（Ctrl+F/Ctrl+H 再按一次、Esc、点外面共用）。
    fn close_findbar(&mut self, ctx: &egui::Context) {
        if !self.find_open {
            return;
        }
        self.find_open = false;
        if !self.find_replaced {
            self.doc_mut().cursor = self.find_origin;
            self.doc_mut().anchor = None;
        }
        self.find_replaced = false;
        ctx.memory_mut(|m| m.surrender_focus(egui::Id::new("find_query")));
        ctx.memory_mut(|m| m.surrender_focus(egui::Id::new("find_replace")));
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        // 用本帧开头结算的主人（`key_frame_begin`）：万一某一层在 handle_shortcuts 之前
        // 就已经被自己的绘制处理器关掉（关于 / 关闭确认这类先画的层），余下的键盘事件也要
        // 经过层分发器收好丢弃，不能因为「现在回到编辑器了」就在同一帧漏进正文。
        match self.last_key_owner {
            KeyOwner::Editor => self.handle_editor_shortcuts(ctx),
            KeyOwner::Layer(layer) => self.handle_layer_shortcuts(ctx, layer),
        }
    }

    /// 最上层是某个模态层时的全局快捷键入口（docs/44 I1 / J1）。
    ///
    /// 编辑器那一整条快捷键管线都不运行；这里只认**这一层自己的**开关/导航键，
    /// 其余键一律留给该层自己的 draw（先 `replay_keys_for` 再消费），绝不漏到正文。
    fn handle_layer_shortcuts(&mut self, ctx: &egui::Context, layer: ModalLayer) {
        // 先把本帧暂存的键盘事件还给这一层：egui 的 consume_key / 自绘控件才看得到。
        self.replay_keys_for(layer, ctx);
        let cmd = egui::Modifiers::COMMAND;
        let cmd_shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        match layer {
            // 命令面板：Ctrl+K 再按一次收起。
            // 注意 egui 的 consume_key(COMMAND, K) 对 Shift 是宽松匹配：必须先把更具体的
            // Ctrl+Shift+K（删行，编辑器快捷键）吃掉忽略，否则按删行会把命令面板关掉。
            ModalLayer::Palette => {
                let del_line = ctx.input_mut(|i| i.consume_key(cmd_shift, egui::Key::K));
                if !del_line && ctx.input_mut(|i| i.consume_key(cmd, egui::Key::K)) {
                    self.palette_open = false;
                    self.palette_armed = false;
                }
            }
            // P3b：回收站 L1 家具上的临时键盘归属。Esc 先退两段式确认或退出控件焦点（作废未确认的删除），
            // 不收起节点、不关侧栏；下一帧键盘回编辑器。IME 组合期间不抢 Esc；其他键留给控件（收起余下事件）。
            ModalLayer::Trash => {
                if self.ime_preedit.is_empty() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                    let had_confirm = self.trash_confirm.take().is_some();
                    if had_confirm || self.sidebar.trash_keyboard_focus {
                        if let Some(f) = ctx.memory(|m| m.focused()) {
                            ctx.memory_mut(|m| m.surrender_focus(f));
                        }
                    }
                    self.sidebar.trash_keyboard_focus = false;
                }
            }
            // 较老浮层：保留各自的开 ↔ 关快捷键（开着时再按一次收起）。
            ModalLayer::History => {
                if ctx.input_mut(|i| i.consume_key(cmd_shift, egui::Key::H)) {
                    self.toggle_version_history();
                }
                // docs/44 §4 版本历史：「恢复后可 Ctrl+Z」——这是历史层**自己的**快捷键
                // （撤销/重做刚发生的快照恢复），由层分发器结算，不是把键漏给编辑器。
                let (redo, undo) = ctx.input_mut(|i| {
                    (
                        i.consume_key(cmd_shift, egui::Key::Z),
                        i.consume_key(cmd, egui::Key::Z),
                    )
                });
                if (undo || redo)
                    && self.ime_preedit.is_empty()
                    && self.history_open
                    && self.history.undo_restore_armed
                {
                    if undo {
                        self.doc_mut().undo();
                    } else {
                        self.doc_mut().redo();
                    }
                    self.history.undo_restore_armed = false;
                }
            }
            ModalLayer::Inspector => {
                if ctx.input_mut(|i| i.consume_key(cmd_shift, egui::Key::I)) {
                    self.inspector_toggle();
                }
            }
            ModalLayer::Collection => {
                if ctx.input_mut(|i| i.consume_key(cmd_shift, egui::Key::P)) {
                    self.collection_toggle();
                }
            }
            ModalLayer::Mentions => {
                if ctx.input_mut(|i| i.consume_key(cmd_shift, egui::Key::M)) {
                    self.mentions_close();
                }
            }
            // 卡片与大纲：导航键（Esc/Tab/方向/Enter/Alt+↑↓）由它自己的键盘主人函数结算，
            // 它会把本帧键盘事件消费干净，同时尊重 IME 组合。
            ModalLayer::Corkboard => {
                self.board_handle_keys(ctx);
            }
            // F-28：体检面板开着时 Ctrl+Shift+E 再按一次收起（Esc 与按钮由面板 draw 自己结算）。
            ModalLayer::Health => {
                if ctx.input_mut(|i| i.consume_key(cmd_shift, egui::Key::E)) {
                    self.health_close_panel(ctx);
                }
            }
            ModalLayer::Prefs => {
                if ctx.input_mut(|i| i.consume_key(cmd, egui::Key::Comma)) {
                    self.prefs_open = false;
                }
            }
            ModalLayer::ProjectSearch => {
                if ctx.input_mut(|i| i.consume_key(cmd_shift, egui::Key::F)) {
                    self.project_open = false;
                }
            }
            ModalLayer::Findbar => {
                // 同样防 consume_key 的 Shift 宽松匹配：Ctrl+Shift+F/H 是别的动作的组合，
                // 不得被当成 Ctrl+F / Ctrl+H 把查找条关掉（它们在模态查找期间也不触发）。
                let _ = ctx.input_mut(|i| i.consume_key(cmd_shift, egui::Key::F));
                let _ = ctx.input_mut(|i| i.consume_key(cmd_shift, egui::Key::H));
                let (f, h) = ctx.input_mut(|i| {
                    (
                        i.consume_key(cmd, egui::Key::F),
                        i.consume_key(cmd, egui::Key::H),
                    )
                });
                if f || h {
                    self.close_findbar(ctx);
                }
            }
            // 其余层（版本历史以外的新旧面板 / 对话框 / 确认框）：面板特有键与 Esc
            // 都由该层自己的 draw 在拿到本帧键盘事件后结算（如 Replace 的 Ctrl+Shift+R、
            // CloseConfirm 的 Esc=取消、ReplaceAllConfirm 的 Esc=取消）。
            _ => {}
        }
        // 本层已结算的键被 consume 掉了；剩下的键入/快捷键先收回来，等该层绘制时再还给它。
        self.restash_keys_for(layer, ctx);
    }

    /// 编辑器拥有键盘时的完整快捷键管线（原 `handle_shortcuts`）。
    fn handle_editor_shortcuts(&mut self, ctx: &egui::Context) {
        // F-23：卡片与大纲浮层关着时 Ctrl+Shift+O 打开（必须先于更宽的 Ctrl+O「打开文件」消费）。
        // 开着时的键盘归 `handle_layer_shortcuts` → `board_handle_keys`，不会走到这里。
        if ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::O)
        }) {
            self.board_open_panel();
            return;
        }
        if self.debug_keys {
            let evs = ctx.input(|i| {
                let mut v = Vec::new();
                for e in &i.events {
                    if let egui::Event::Key { key, pressed, modifiers, .. } = e {
                        v.push(format!("{key:?} pressed={pressed} mods={{ctrl:{},shift:{},alt:{},cmd:{}}}", modifiers.ctrl, modifiers.shift, modifiers.alt, modifiers.command));
                    }
                }
                v
            });
            if !evs.is_empty() {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-keys.log") {
                    for e in evs { let _ = writeln!(f, "{e}"); }
                }
            }
        }
        // F-10：Ctrl+V 且剪贴板里是位图 → 插入图片（纯文本粘贴仍走编辑器的 Event::Paste）。
        // 真机修正：egui-winit 把 Ctrl+V 吞成粘贴命令（无文本时连 Paste 事件都不发），
        // 所以不能靠 egui 的 Key::V，直接轮询系统按键状态做上升沿检测。
        // 真机验收补丁：轮询的是**全局**按键状态，必须确认 orditex 自己是前台窗口，
        // 否则用户在别的程序里 Ctrl+V 贴图也会被这里插进 orditex 当前文档。
        let orditex_focused = ctx.input(|i| i.focused);
        if orditex_focused && !self.palette_open && !self.find_open && self.sidebar.renaming.is_none() && !(self.board_open && !self.in_child) && self.doc().editable() {
            let (v_down, ctrl_down) = crate::win::v_pressed_with_ctrl();
            if v_down && !self.clip_v_down && ctrl_down {
                let _ = self.paste_clipboard_image();
            }
            self.clip_v_down = v_down;
        } else {
            self.clip_v_down = false;
        }
        // 注意顺序：先取 Ctrl+Shift+Z（重做），再取 Ctrl+Z（撤销）。
        // 之前三个键合并成一个 ctrl_z 只调 undo，导致 Ctrl+Y / Ctrl+Shift+Z 也在撤销。
        let (redo_key, undo_key) = ctx.input_mut(|i| {
            // 用户验收 R05：Ctrl+Y 是重复功能，去掉，重做只认 Ctrl+Shift+Z
            let redo = i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::Z);
            let undo = i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z);
            (redo, undo)
        });
        // Ctrl+Shift+F：项目级搜索。必须在 Ctrl+F 之前消费——egui 的 consume_key
        // 要求修饰键完全一致，但"先精确后宽松"的习惯不能丢
        let project_key =
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::F));
        if project_key && !self.palette_open {
            // 再按一次收起（和查找面板一致）
            self.project_open = !self.project_open;
            self.project_focus_pending = self.project_open;
            if self.project_open {
                self.project_query.clear();
                self.project_results.clear();
                self.project_index = 0;
                self.project_error = None;
                self.project_files = 0;
                self.project_truncated = false;
            }
        }
        // Ctrl+Shift+D：明暗切换（D = dark）
        let theme_key =
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::D));
        if theme_key && !self.palette_open {
            let m = crate::theme::mode().toggled();
            self.set_theme(m, ctx);
        }
        // 产品简化批三：人物与设定（提及表）已撤，Ctrl+Shift+M 不再打开任何面板。
        // 仍先吞掉这个组合：下面的 Ctrl+M 显示档位只看 command+M（不区分 shift），不吞会误触发换档。
        let _ = ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::M)
        });
        // F-28：Ctrl+Shift+E 工程体检 / 备份（浮层关着时打开；开着时由 Health 层自己收起）。
        // 不与其他全局组合冲突（E 未被任何既有快捷键/菜单占用）。
        let health_key = ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::E)
        });
        if health_key && !self.palette_open {
            self.health_toggle(ctx);
        }
        // F-20：Ctrl+Shift+H 版本历史。必须排在 Ctrl+H（替换）之前消费：
        // egui 的 consume_key 对 shift 是宽松匹配，先让它看到 Ctrl+Shift+H 会把替换也打开。
        let history_key = ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::H)
        });
        if history_key && !self.palette_open {
            self.toggle_version_history();
        }
        // F-22：Ctrl+Shift+I 检查器（文档元数据）。和版本历史同一节奏：先于更宽的组合消费。
        let inspector_key = ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::I)
        });
        if inspector_key && !self.palette_open {
            self.inspector_toggle();
        }
        // 旧只读合集连续预览入口已退役：Ctrl+Shift+P 不再打开任何面板（仍消费掉，避免被更宽的组合误当别的快捷键）。
        let _ = ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::P)
        });
        // F-26：Ctrl+Shift+R 项目内替换。和版本历史同一节奏：先于 Ctrl+H 等更宽组合消费。
        let replace_key = ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::R)
        });
        if replace_key && !self.palette_open {
            self.replace_toggle();
        }
        let (ctrl_f, ctrl_h) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::F),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::H),
            )
        });
        if (ctrl_f || ctrl_h) && !self.palette_open {
            // 已经开着就收起（用户验收 S04：第二次 Ctrl+F 必须能关掉）
            if self.find_open {
                self.close_findbar(ctx);
            } else {
                self.find_origin = self.doc().cursor;
                self.find_open = true;
                self.find_replace_mode = ctrl_h;
                self.find_focus_pending = true;
                // 用户验收 U04：每次打开都从空查询开始，不要留着上次的
                self.find_query.clear();
                self.find_replace.clear();
                self.find_hits.clear();
                self.find_index = 0;
                self.find_capped = false;
                if !self.find_query.is_empty() {
                    self.find_refresh();
                }
            }
        }

        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma)) && !self.palette_open {
            self.prefs_open = !self.prefs_open;
        }

        // Ctrl+W 关标签（以前只有菜单项、没有任何快捷键，见 shortcuts::ALL 的 doc.close）
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::W))
            && !self.palette_open
            && self.close_confirm.is_none()
        {
            if self.in_child {
                // 子窗口：关这个**窗口**。UI-27 起这里是「像普通窗口一样关掉」——
                // 有未保存改动会先弹保存确认，关掉之后文档不会合并回标签栏。
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                self.close_active();
            }
        }
        // Ctrl+= / Ctrl+- 缩放正文（状态栏的百分比也能点，见 statusbar）
        if ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::COMMAND, egui::Key::Equals)
                || i.consume_key(egui::Modifiers::COMMAND, egui::Key::Plus)
        }) {
            self.zoom = (self.zoom + 0.1).clamp(0.5, 3.0);
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Minus)) {
            self.zoom = (self.zoom - 0.1).clamp(0.5, 3.0);
        }

        // F-01：打字机（必须排在 Ctrl+K 之前消费 Ctrl+Shift+K 这类更具体的组合）；F-02 专注快捷键已撤除。
        let del_line_key = ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::K)
        });
        if del_line_key && !self.palette_open {
            self.doc_mut().delete_lines();
        }
        let tw_key = ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::T));
        if tw_key && !self.palette_open {
            self.toggle_typewriter();
        }
        // F-03：Alt+↑/↓ 上移/下移段落；Ctrl+D 复制行（Ctrl+Shift+D 主题在上面已消费）
        let (move_up, move_down) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::ALT, egui::Key::ArrowUp),
                i.consume_key(egui::Modifiers::ALT, egui::Key::ArrowDown),
            )
        });
        if move_up {
            self.doc_mut().move_lines(true);
        }
        if move_down {
            self.doc_mut().move_lines(false);
        }
        let dup_line_key = ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::COMMAND, egui::Key::D)
        });
        if dup_line_key && !self.palette_open {
            self.doc_mut().duplicate_lines();
        }

        let (ctrl_k, ctrl_b, ctrl_s, ctrl_o, ctrl_n, ctrl_lang) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::K),
                // Ctrl+B 折侧栏（菜单上标的也是 Ctrl+B），Ctrl+\\ 作为别名
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::B)
                    || i.consume_key(egui::Modifiers::COMMAND, egui::Key::Backslash),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::S),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::O),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::N),
                i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::L),
            )
        });

        if ctrl_k {
            self.palette_open = !self.palette_open;
            self.palette_query.clear();
            self.palette_index = 0;
            self.palette_focus_pending = self.palette_open;
            self.palette_just_opened = self.palette_open;
            self.palette_armed = false;
        }
        if ctrl_b {
            // 批 A：撤销「工程固定单栏」；工程/文件两模式统一 Ctrl+B。
            self.sidebar_open = !self.sidebar_open;
        }
        // 注意：Ctrl+B 已经绑定"折叠侧栏"，加粗必须用别的键，否则一次按键两件事
        // （实测会把 `**` 打进正文，而侧栏没折）。约定：加粗 Ctrl+Shift+B。
        let ctrl_bold = ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::B)
        });
        if ctrl_bold && !self.palette_open {
            self.run_command(CommandId::FmtBold);
        }
        // Ctrl+1..6：本行设为标题 1..6（同级再按切回正文，异级直接换级；一次原子编辑 Ctrl+Z 可撤）。
        // 只认纯 Ctrl/Cmd（不带 Shift/Alt）；输入法组合中、命令面板打开、或焦点在文本输入框时不触发。
        let heading_key = ctx.input_mut(|i| {
            if !i.modifiers.command || i.modifiers.shift || i.modifiers.alt {
                return None;
            }
            let keys = [
                (egui::Key::Num1, 1u8),
                (egui::Key::Num2, 2u8),
                (egui::Key::Num3, 3u8),
                (egui::Key::Num4, 4u8),
                (egui::Key::Num5, 5u8),
                (egui::Key::Num6, 6u8),
            ];
            for (k, lv) in keys {
                if i.consume_key(egui::Modifiers::COMMAND, k) {
                    return Some(lv);
                }
            }
            None
        });
        if let Some(lv) = heading_key {
            if !self.palette_open && !ctx.wants_keyboard_input() && !self.ime_is_composing() {
                self.apply_heading_level(lv);
            }
            return;
        }
        if ctrl_s {
            self.run_command(CommandId::DocSave);
        }
        if ctrl_o {
            self.pending_dialog = Some(crate::dialog::Kind::OpenFile);
        }
        if ctrl_n {
            self.new_doc();
        }
        // 只读文档（epub/mobi）：PgUp / PgDn 翻页
        if !self.doc().pages.is_empty() {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::PageUp)) {
                self.page_step(-1);
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::PageDown)) {
                self.page_step(1);
            }
        }
        // F5 刷新侧栏：重新读取磁盘，外部删除的文件/文件夹从 Binder 消失（含未保存稿的路径保留）。
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F5)) {
            crate::sidebar::actions::refresh_sidebar_from_disk(self);
        }
        // F11 全屏（对齐视图菜单里的那一项）
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F11)) {
            self.toggle_fullscreen(ctx);
        }
        if undo_key && !self.palette_open {
            if self.deleted_file_undo.is_some() {
                self.undo_last();
            } else {
                self.doc_mut().undo();
            }
        }
        if redo_key && !self.palette_open {
            self.doc_mut().redo();
        }
        // 显式判断：shift+ctrl 且按下 M。consume_key 的组合修饰键比较在 Windows 上不可靠
        let cycle_mode = ctx.input_mut(|i| {
            let hit = i.modifiers.command && i.key_pressed(egui::Key::M);
            if hit {
                let _ = i.consume_key(egui::Modifiers::COMMAND, egui::Key::M);
                let _ = i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::M);
            }
            hit
        });
        if cycle_mode && !self.palette_open {
            // UI-M02：Ctrl+M 与菜单/状态栏走同一个 cycle_render_mode（记录锚点、写当前模式组、持久化）。
            self.cycle_render_mode();
        }
        if ctrl_lang {
            self.lang = self.lang.toggled();
        }
    }
}

/// IME 提交帧「吞掉同一次回车的 Enter」守卫窗口（秒）：只够覆盖同帧 / 紧随一帧的重复 Key::Enter。
pub const IME_COMMIT_GUARD_SECS: f64 = 0.06;

/// IME 组合结束「吞掉首个 Backspace」守卫窗口（秒）：连续退格删拼音删到最后一个时，
/// 组合结束与同一次物理 Backspace 同帧/紧邻下一帧到达，只吞这一下（约 2 帧），之后退格恢复正常。
pub const IME_BACKSPACE_GUARD_SECS: f64 = 0.035;

/// 关闭确认的三种情形
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseIntent {
    /// 关掉几个标签
    Tabs,
    /// 关掉整个窗口
    Quit,
    /// 关掉**某个拆出去的窗口**（UI-27）：只关那个窗口，**不合并回主窗口**
    Detached(egui::ViewportId),
    /// 连续预览换路径：拼接预览有未保存修改，弹专用三选一（保存/不保存/取消）；待办动作在 `stitch_pending`。
    StitchLeave,
}

    /// 画一个窗口的全部内容。`mode` 决定要不要标签栏/侧栏/浮层。
    ///
    /// 抽出来是为了**同进程多视口**：拆出去的窗口调同一份代码，只是外壳少一层
    /// （`WinMode::Detached`）。文档由调用方临时挂进 `self.docs` 并设好 `self.active`。
impl OrditexApp {
    pub fn draw_window(&mut self, ctx: &egui::Context, mode: WinMode) {
        let main = mode == WinMode::Main;
        self.in_child = !main;
        // CARD-M01：卡片工作视图只作用于主窗；拆出的立即视口即使主窗 board_open 仍画自己的编辑器。
        let card_mode = self.board_open && main;
        // 浮层（查找/命令面板/首选项）**跟着焦点窗口走**：在子窗口里按 Ctrl+F，
        // 面板就该出现在子窗口里。没有窗口有焦点时（鼠标在别的程序上）主窗口兜底。
        let focused = ctx.input(|i| i.focused);
        let overlays = main || focused;
        // 子窗口也要吃快捷键：`handle_shortcuts` 用的是**这个视口**的输入队列，
        // 所以每个窗口各调一次不会互相抢（Ctrl+S 在哪个窗口按都在哪个窗口生效）。
        if !main {
            // CARD-M01：拆出的立即视口有自己的输入队列与主人。不能沿用主窗本帧已结算的 last_key_owner
            // （主窗卡片开着时那是 Corkboard，会把子窗文本/快捷键错误交给 board_handle_keys 吞掉）。
            // in_child=true 下 modal_stack 不含主窗 Corkboard，重新结算后子窗始终由自己的编辑器/专用流处理。
            self.key_frame_begin(ctx);
            self.handle_shortcuts(ctx);
        }
        ui::titlebar::draw(ctx, self, !main);

        // 极简欢迎页：起页像纯文本编辑器一样干净——不展开侧栏/把手、工具栏、标签栏、状态栏。
        let welcome_now = {
            use orditex_core::TextBuffer;
            main && self.doc().show_welcome && self.doc().buffer.len_bytes() == 0 && !self.palette_open && !card_mode
        };
        if main && self.sidebar_open && !welcome_now {
            // 可拖拽改宽度：**不能**用 `exact_width`（它会覆盖拖拽结果），
            // 用 default_width + width_range，拖完把新宽度记回 `sidebar_w`
            //（标签栏、把手位置都靠它对齐）。
            let w = self.sidebar_w.clamp(crate::sidebar::WIDTH_MIN, crate::sidebar::WIDTH_MAX);
            // 宽度自己管：`exact_width` 是**确定**的（`resizable(true)` 会让面板宽度
            // 带上 egui 自己算的边距，正文/标签栏的 x 就跟着漂几个像素，点击会落到隔壁字符）。
            // 拖拽由下面那条 6px 的窄条负责：拖多少就改多少 `sidebar_w`。
            egui::SidePanel::left("sidebar")
                .exact_width(w)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::none().fill(theme::sidebar()))
                .show(ctx, |ui| {
                    // 侧栏内联重命名持有键盘时（SidebarRename 层），事件只在这里交还给输入框。
                    self.replay_keys_for(ModalLayer::SidebarRename, ctx);
                    crate::sidebar::draw(ui, self);
                    // This layer draws BEFORE the editor. Re-stash whatever the inline editor/controls did not
                    // consume, so the same Enter that commits a rename can never reach the editor's key handler.
                    if self.last_key_owner == crate::app::KeyOwner::Layer(ModalLayer::SidebarRename) {
                        self.restash_keys_for(ModalLayer::SidebarRename, ctx);
                    }
                });
            // 拖拽条做成**跨在边界线上**的独立层：放在面板里会被裁到面板内侧，
            // 从正文那一侧（x > sidebar_w）根本够不到。
            crate::ui::sidebar::draw_resize_grip(ctx, self);
        }
        // 批二：去掉浮在侧栏右缘的 hover 把手（会盖住标签尾标/行内容）；展开/收起统一走标签栏最左侧按钮。
        // 展开时仍保留 sidebar::draw_resize_grip 的边界拖宽热区（不画覆盖按钮）。欢迎页不画标签栏故无按钮。

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(theme::paper()))
            .show(ctx, |ui| {
                let full = ui.max_rect();
                let status_h = if welcome_now { 0.0 } else { theme::STATUS_H };
                let status_rect = egui::Rect::from_min_size(
                    egui::pos2(full.left(), full.bottom() - status_h),
                    egui::vec2(full.width(), status_h),
                );
                // 工具栏在**标签栏下方**，只占编辑区宽度（不越过侧栏）
                // 欢迎页：标签栏/工具栏/状态栏都还没"存在"（纯文本编辑器起页）。
                let welcome = welcome_now;
                // 拆出去的窗口没有标签栏（它只显示一份文档）
                // 卡片是编辑器同级 L2 主视图：不画文档标签栏（含侧栏开合/+/指示点），中栏全高；正文/欢迎态照旧。
                let tabs_h = if main && !welcome && !card_mode { theme::TAB_BAR_H } else { 0.0 };
                let tabs_rect = egui::Rect::from_min_size(full.min, egui::vec2(full.width(), tabs_h));
                // P3c：卡片/大纲占中栏时，格式工具栏（B/I/S…）对隐藏的正文没有意义，让出高度；视图切换在顶栏常显。
                let tb_h = if self.toolbar_open && !welcome && !card_mode && !self.is_project_empty() { theme::TOOLBAR_H } else { 0.0 };
                let toolbar_rect = egui::Rect::from_min_size(
                    egui::pos2(full.left(), tabs_rect.bottom()),
                    egui::vec2(full.width(), tb_h),
                );
                let editor_rect = egui::Rect::from_min_max(
                    egui::pos2(full.left(), tabs_rect.bottom() + tb_h),
                    egui::pos2(full.right(), status_rect.top()),
                );
                if main && !welcome && !card_mode {
                    ui::tabs::draw(ui, tabs_rect, self);
                }
                if tb_h > 0.0 {
                    crate::ui::toolbar::draw_in(ui, toolbar_rect, self);
                } else {
                    // Hidden toolbar (welcome, cards, empty project lobby): do not leave stale controls in the probe.
                    self.toolbar_shown.clear();
                    self.toolbar_overflow.clear();
                }
                // F-31：空白欢迎页画稿纸样张（ui/welcome.rs）；其余一律 editor。
                // welcome::draw 返回 false = 刚敲了字，本帧立刻接着画编辑区，输入不丢。
                let stay_welcome = welcome && ui::welcome::draw(ui, editor_rect, self);
                if !stay_welcome {
                    if card_mode {
                        // P3c：卡片墙 / 大纲表是中栏 L2 工作视图，占用正文编辑器自己的矩形（不是浮层）。
                        crate::ui::corkboard::draw_in(ui, editor_rect, self);
                    } else {
                        ui::editor::draw(ui, editor_rect, self);
                    }
                }
                if !welcome_now {
                    ui::statusbar::draw(ui, status_rect, self);
                }
        if overlays {
            crate::ui::findbar::draw(ctx, self);
            crate::ui::project_search::draw(ctx, self);
            crate::ui::prefs::draw_prefs(ctx, self);
            crate::ui::prefs::draw_shortcuts(ctx, self);
            crate::ui::prefs::draw_crash(ctx, self);
            crate::ui::prefs::draw_import_report(ctx, self);
            // F-20：版本历史浮层（和首选项/关于同一套 Area 卡片，画在浮层区）
            crate::ui::history::draw(ctx, self);
            crate::ui::timeline::draw(ctx, self);
            // P3b：回收站不再在这里画居中浮层；它住在左栏 Binder 列表末尾（sidebar::view::list → ui::trash::draw_embedded）。
            // F-22：检查器浮层（文档元数据，稿纸边注；和版本历史 / 回收站同一套 Area 卡片）
            crate::ui::inspector::draw(ctx, self);
            // F-29：合集连续预览浮层（只读；和首选项 / 版本历史 / 回收站同一套 Area 卡片）
            // P3c：卡片墙 / 大纲表已归位中栏 L2（见 draw_window → corkboard::draw_in），不再在浮层区画居中 Area。
            // F-27：人物与设定（提及表）浮层（只读；点命中跳转并关闭，把键盘交还正文）
            // F-26：项目内替换浮层（预览 / 勾选 / 先快照后事务写盘）
            crate::ui::replace::draw(ctx, self);
            // F-25：写作统计浮层（今日 / 本次 / 章节目标 + 逐章字数表 + 目标设置）
            crate::ui::stats::draw(ctx, self);
            // F-28：工程体检 / 备份 / 导入浮层（扫描报告 / 安全修复 / 备份 zip / 导入工程）
            crate::ui::health::draw(ctx, self);
            crate::ui::new_project::draw(ctx, self);
            crate::ui::new_project::draw_parent_confirm(ctx, self);
            let now = ctx.input(|i| i.time);
            let lang = self.lang;
            if self.toast_modal_open() {
                // 模态打开期间普通 info 不抢画面也不悄悄过期；错误移到右上角，不压模态底栏。
                let dt = ctx.input(|i| i.stable_dt).max(1.0 / 60.0) as f64;
                for t in self.toasts.iter_mut().filter(|t| !t.error) {
                    t.until += dt;
                }
                crate::ui::toast::draw_errors_top_right(ctx, &mut self.toasts, now, lang);
            } else {
                crate::ui::toast::draw(ctx, &mut self.toasts, now, lang);
            }
        }
            });
        if overlays && self.palette_open {
            ui::palette::draw(ctx, self);
        }
        // 本帧的文本 Paste 已处理完（或被图片插入吞掉）→ 清掉防吞标志
        self.paste_image_consumed = false;
    }
}


impl eframe::App for OrditexApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let c = theme::paper();
        [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0, 1.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 卡顿留痕：只记录真正拖住 UI 线程的帧（≥300ms），平时零文件写入。
        // 用于排查输入法/磁盘/GPU 导致的偶发「敲键没反应、过一会儿恢复」。
        let frame_started = std::time::Instant::now();
        // IME 是每窗口独立的：主窗 UI 期间显式绑定主窗 HWND；拆窗各自在绘制闭包内绑定。
        self.track_project_window(ctx);
        let root_hwnd = self.main_hwnd_now();
        {
            let _ime_scope = crate::ime::enter_target(root_hwnd);
            self.ui(ctx);
        }
        // 拆出去的窗口：同一进程、同一个 GL 上下文，只是多一个原生窗口
        self.draw_detached_windows(ctx);
        let frame_ms = frame_started.elapsed().as_millis();
        if frame_ms >= 300 {
            note_slow_frame(frame_ms);
        }
        if self.clear_done_quit && self.exit_on_clear { std::process::exit(0); }
    }
}

/// 记录一次明显拖住 UI 线程的更新耗时到 `%LOCALAPPDATA%\orditex\stall.log`。
/// 只在 ≥300ms 的异常帧调用；文件超过 128 KiB 先清空，避免无限增长。
fn note_slow_frame(frame_ms: u128) {
    use std::io::Write;
    let Some(dir) = crate::config::appdata_dir() else { return };
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("stall.log");
    if std::fs::metadata(&path).map(|m| m.len() > 128 * 1024).unwrap_or(false) {
        let _ = std::fs::write(&path, b"");
    }
    let unix_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "unix_ms={unix_ms} ui_update_ms={frame_ms}");
    }
}

/// 输入链路滚动诊断：`%LOCALAPPDATA%\orditex\ime-input.log`（超过 512 KiB 轮转为 `.prev.log`）。
/// 只记录按键名、修饰键、事件类型与文本长度，**不记录正文内容**。用于复盘输入法偶发「敲键没反应」时：
/// 键到底有没有到应用、是否被 PROCESSKEY 兜底判为输入法已接管、搜狗的 Text/Commit 有没有来。
fn diag_input(msg: &str) {
    use std::io::Write;
    let Some(dir) = crate::config::appdata_dir() else { return };
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("ime-input.log");
    if std::fs::metadata(&path).map(|m| m.len() > 512 * 1024).unwrap_or(false) {
        let _ = std::fs::rename(&path, dir.join("ime-input.prev.log"));
    }
    let unix_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{unix_ms} {msg}");
    }
}

/// `(指针在窗口内的位置, 窗口外框)` → 指针在屏幕上的坐标。
trait ScreenPos {
    fn pipe_screen(self) -> Option<egui::Pos2>;
}

impl ScreenPos for (Option<egui::Pos2>, Option<egui::Rect>) {
    fn pipe_screen(self) -> Option<egui::Pos2> {
        match self {
            (Some(p), Some(outer)) => Some(outer.min + p.to_vec2()),
            _ => None,
        }
    }
}

fn drag_log(msg: &str) {
    use std::io::Write;
    if std::env::var_os("ORDITEX_DRAG_LOG").is_none() {
        return;
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-drag.log") {
        let _ = writeln!(f, "{msg}");
    }
}

impl OrditexApp {
    /// 把每个拆出去的文档画到它自己的窗口里（egui 的「立即视口」）。
    ///
    /// 文档平时住在 `self.detached`，画之前临时挂进 `self.docs` 并设成 active ——
    /// 这样编辑区/状态栏/工具栏那一整套代码一行都不用改，也不需要第二套状态。
    fn draw_detached_windows(&mut self, ctx: &egui::Context) {
        if self.detached.is_empty() {
            return;
        }
        let ids: Vec<egui::ViewportId> = self.detached.iter().map(|w| w.id).collect();
        // 每帧重采一次子窗口外框（UI-41 的判定靠它；窗口没画出来的那几帧就没有记录）
        self.child_rects.clear();
        let mut close_ids: Vec<egui::ViewportId> = Vec::new();
        for (k, vid) in ids.into_iter().enumerate() {
            if k >= self.detached.len() {
                break;
            }
            let title = self.window_title_for(&self.detached[k].doc);
            let (want_w, want_h) = match self.detached_geom {
                Some([_, _, w, h]) => (w.max(420.0), h.max(300.0)),
                None => (820.0, 560.0),
            };
            let mut builder = egui::ViewportBuilder::default()
                .with_title(title.clone())
                .with_decorations(false)
                .with_inner_size([want_w, want_h])
                .with_min_inner_size([420.0, 300.0]);
            // 甩出来的窗口：**创建时就摆到落点**（IX-06）。
            // 只靠后面的 `OuterPosition` 命令不行：新窗口首帧还没建出来，命令会被丢掉，
            // 真机表现就是「不跟手、落在级联位置」（实测：落点 (300,400)，窗口开在 (162,226)）。
            if let Some((dvid, grab, screen)) = self.drag_out {
                if dvid == vid {
                    builder = builder.with_position(screen - grab);
                }
            }
            if let Some((pvid, pos)) = self.pending_child_pos {
                if pvid == vid {
                    builder = builder.with_position(pos);
                }
            }
            let mut close_me = false;
            // 拖出去的那个窗口：还没补过 DWM 圆角/描边就补一次（只在创建后补，别每帧）
            if !self.polished_children.contains(&vid) && self.polish_child_once(vid, &title) {
                self.polished_children.push(vid);
                // 窗口这下真的存在了：把落点再发一次，然后清掉待办
                if self.pending_child_pos.map(|(p, _)| p == vid).unwrap_or(false) {
                    if let Some((_, pos)) = self.pending_child_pos {
                        drag_log(&format!("polish send pos={pos:?}"));
                        ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::OuterPosition(pos));
                    }
                    self.pending_child_pos = None;
                }
                // 摆到**上次那个位置**（除非这次是"拖出去甩出来的"，那条自己跟光标）
                if self.drag_out.map(|(v, _, _)| v != vid).unwrap_or(true) {
                    if let Some([x, y, _, _]) = self.detached_geom {
                        // 别摆到屏幕外：和主窗口同一套工作区钳位
                        let (sw, sh) = crate::win::screen_points();
                        let x = x.clamp(0.0, (sw - 200.0).max(0.0));
                        let y = y.clamp(0.0, (sh - 120.0).max(0.0));
                        ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::OuterPosition(egui::pos2(x, y)));
                    }
                }
            }
            // 新窗口的第一帧可能画在"文档还没换进来"的时刻（真机：拆出去的窗口
            // 一直停在欢迎页，因为它首帧之后没有输入就不重绘）。这里强制多画几帧，
            // 让文档内容一定被画出来。
            // 新窗口前几帧持续重绘，直到画面稳定（见 `child_boot` 的注释）
            let boot = match self.child_boot.iter_mut().find(|(v, _)| *v == vid) {
                Some((_, n)) => Some(n),
                None => {
                    self.child_boot.push((vid, 3));
                    self.child_boot.last_mut().map(|(_, n)| n)
                }
            };
            if let Some(n) = boot {
                if *n > 0 {
                    *n -= 1;
                    ctx.request_repaint_of(vid);
                    ctx.request_repaint();
                }
            }

            // 外部双击文件 / 重复打开时：把目标窗口提到前台（只发一次）
            if self.pending_focus == Some(vid) {
                ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::Focus);
                self.pending_focus = None;
            }
            // 「甩出来」的窗口：摆到光标底下；**按着不放的时候继续跟着走**。
            //
            // 用**主窗口**的指针算屏幕坐标（`外框左上角 + 指针`），不用子窗口的：
            // 子窗口跟着挪，它自己的指针坐标会和外框互相抵消/追赶，算出来是抖的。
            // Windows 的隐式捕获会把"按住期间的移动"继续发给按下时那个窗口，
            // 所以主窗口在这一段里仍然读得到指针；读不到就退化成"只摆一次"。
            if let Some((dvid, grab, screen)) = self.drag_out {
                if dvid == vid {
                    // 光标位置直接问系统（`GetCursorPos`）：按下发生在主窗口、指针马上落到
                    // 新窗口上，两个视口各只有一半事件；而这条是纯读操作，最准。
                    match crate::win::cursor_screen_points(ctx.pixels_per_point()) {
                        // 还按着：窗口跟着光标走（光标在窗口里的相对位置保持不变）
                        Some((cx, cy, true)) => {
                            ctx.send_viewport_cmd_to(
                                vid,
                                egui::ViewportCommand::OuterPosition(egui::pos2(cx, cy) - grab),
                            );
                        }
                        // 松手了（或读不到）→ 摆一次就收工，窗口留在原地
                        _ => {
                            // 松手了：**记住落点**再清 `drag_out`。
                            // 窗口这时往往还没建出来（首帧之后才有原生窗口），
                            // 所以命令发出去会被丢掉 —— 真机表现就是「落在级联位置」（IX-06）。
                            // `screen` 是**刚离开标签栏那一刻**记的：拖到落点的过程中指针一直在动，
                            // 用它算出来的位置会停在半路（真机：落点 (300,400)，窗口开在 (207,268)）。
                            // 松手这一帧用**当前**指针和当前外框重算。
                            let live = ctx
                                .input(|i| (i.pointer.interact_pos(), i.viewport().outer_rect))
                                .pipe_screen()
                                .unwrap_or(screen);
                            let pos = live - grab;
                            drag_log(&format!(
                                "release: stale={screen:?} live={live:?} grab={grab:?} pos={pos:?}"
                            ));
                            ctx.send_viewport_cmd_to(vid, egui::ViewportCommand::OuterPosition(pos));
                            self.pending_child_pos = Some((vid, pos));
                            self.drag_out = None;
                        }
                    }
                }
            }
            let detached_hwnd = self.child_hwnd.iter().find(|(v, _)| *v == vid).map(|(_, h)| *h).unwrap_or(0);
            ctx.show_viewport_immediate(vid, builder, |cctx, _class| {
                let _ime_scope = crate::ime::enter_target(detached_hwnd);
                if let Some(r) = cctx.input(|i| i.viewport().outer_rect) {
                    self.detached_geom = Some([r.min.x, r.min.y, r.width(), r.height()]);
                    self.child_rects.push((vid, r));
                }
                // 用户按了 Alt+F4 / 点了这个窗口的 × —— **像普通窗口一样关掉**（UI-27），
                // 不再把文档合并回主窗口的标签栏。
                if cctx.input(|i| i.viewport().close_requested()) {
                    if self.request_close_detached(vid) {
                        // 没有未保存内容：直接关，文档跟着窗口一起消失（不合并）
                        close_me = true;
                    } else {
                        // 脏文档：先把窗口留住，等用户在确认窗里选完
                        cctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    }
                    return;
                }
                self.draw_detached_doc(cctx, k);
            });
            if close_me {
                // **只记下来，循环结束后统一摘**（ST-15）：
                // 以前在这里直接 `detached.remove(k)`，后面的下标全部左移，
                // 这一帧会跳过 / 画错剩下的子窗口。
                close_ids.push(vid);
            }
        }
        if !close_ids.is_empty() {
            self.close_detached_windows(ctx, &close_ids);
        }
    }

    /// 关掉指定的拆分窗口：文档回到标签栏 + 清理所有视口相关状态。
    ///
    /// 按 **id** 找，不按下标：一次可能关多个，下标在删除过程中会漂（ST-15）。
    pub fn close_detached_windows(&mut self, ctx: &egui::Context, ids: &[egui::ViewportId]) {
        let now = ctx.input(|i| i.time);
        let mut closed_any = false;
        for vid in ids {
            let Some(pos) = self.detached.iter().position(|w| w.id == *vid) else {
                continue;
            };
            // 关闭窗口（含用户明确不保存）必须收尾本次会话 WAL；失败就保留这个窗口与记录。
            if let Err(e) = self.detached[pos].doc.io.discard_wal_session() {
                self.last_error = Some(format!("窗口没有关闭：{e}"));
                continue;
            }
            // **不合并回标签栏**（UI-27）：用户关掉一个窗口，就是关掉那个窗口。
            // 以前这里把文档 push 回 docs，等于「关不掉」—— 窗口没了，标签栏里又冒出来一个。
            let _dropped = self.detached.remove(pos);
            closed_any = true;
            self.polished_children.retain(|v| v != vid);
            self.child_hwnd.retain(|(v, _)| v != vid);
            self.child_boot.retain(|(v, _)| v != vid);
            if self.drag_out.map(|(v, _, _)| v == *vid).unwrap_or(false) {
                self.drag_out = None;
            }
            if self.pending_focus == Some(*vid) {
                self.pending_focus = None;
            }
            self.cancel_close_save_for_detached(*vid);
            // 真把原生窗口关掉（关确认那一路先发了 CancelClose，这里补一刀）
            ctx.send_viewport_cmd_to(*vid, egui::ViewportCommand::Close);
            let _ = now;
        }
        if closed_any && self.project.is_some() && self.hot_exit && !self.clear_writes_disabled {
            // 拆窗草稿也在会话里；关掉或放弃后必须重写会话，不能留给下次启动复活。
            self.save_session();
        }
    }

    /// 拆出去的窗口收到「关闭」请求（× / Alt+F4）时的判定（UI-27）。
    ///
    /// 返回 `true` = 可以立刻关（文档跟着窗口一起丢弃），`false` = 窗口先留住（脏文档要问）。
    /// 有未保存改动时**沿用现有的关闭确认**：挂一个 `CloseIntent::Detached(vid)`，
    /// 由 `dialog::draw_close_confirm` 画出「保存 / 不保存」。
    pub fn request_close_detached(&mut self, vid: egui::ViewportId) -> bool {
        let dirty = self
            .detached
            .iter()
            .find(|w| w.id == vid)
            .map(|w| w.doc.dirty && !w.doc.readonly)
            .unwrap_or(false);
        if !dirty {
            return true;
        }
        if self.close_confirm.is_none() && self.pending_intent.is_none() {
            self.close_victims.clear();
            self.close_confirm = Some(CloseIntent::Detached(vid));
        }
        false
    }

    /// 拆窗关闭的确认被收掉时清干净（用户选了保存/不保存之后调）。
    pub fn clear_detached_prompt(&mut self) {
        self.close_victims.clear();
    }

    /// 拆窗关闭时选了「保存」（UI-27）：有路径就直接存、存完关窗；没路径先另存为。
    ///
    /// 保存失败 / 用户取消另存为 → **窗口留着**，绝不静默丢内容。
    pub fn save_then_close_detached(&mut self, ctx: &egui::Context, vid: egui::ViewportId) {
        let Some(k) = self.detached.iter().position(|w| w.id == vid) else { return; };
        if self.detached[k].doc.path.is_none() {
            let serial = self.detached[k].doc.serial;
            let name = Self::default_save_name(&self.detached[k].doc);
            let _ = self.request_save_as(serial, SaveRequestPurpose::CloseDetached(vid), name);
            return;
        }
        let serial = self.detached[k].doc.serial;
        if self.detached[k].doc.save() {
            // 拆窗已有路径直接保存后马上关窗；在移除对象前用稳定 serial 同步清单字数。
            self.sync_saved_doc_word_count_for(serial);
            self.close_detached_windows(ctx, &[vid]);
        } else {
            self.last_error = Some(if self.lang == Lang::Zh {
                "保存失败，窗口没有关".to_string()
            } else {
                "Save failed; window kept open".to_string()
            });
        }
    }

    /// 把拆出去窗口里的文档另存到 `path`：与主窗共用完整换绑逻辑，只作用于该视口的文档。
    pub fn save_detached_to(&mut self, vid: egui::ViewportId, path: std::path::PathBuf) -> bool {
        let Some(serial) = self.detached.iter().find(|w| w.id == vid).map(|w| w.doc.serial) else {
            self.last_error = Some("保存目标窗口已关闭，未保存".to_string());
            return false;
        };
        self.save_serial_as(serial, path)
    }

    /// 给这个拆出去的视口补 DWM 圆角，返回是否补上了。
    ///
    /// **按 hwnd 认窗口，不按标题猜**（2026-12-14 真机复验，UI-26）：
    /// 以前用 `find_window_suffix("orditex")` 拿「主窗口」，再按标题找孩子。真机上：
    /// · 子窗口标题同样是 `<文档> — orditex`，Z 序里排在前面 →「主窗口」取到的就是子窗口；
    /// · 于是 `find_other_window(title, main=子窗口)` 把真正要补的那个排除了，转头把主窗口
    ///   又补了一遍（日志里 `child hwnd=<主窗口 hwnd>`）；
    /// · 第二个拆出去的窗口一次都没轮到 → 屏幕抓图里四角全 0（直角），就是用户报的这条。
    /// 现在：本进程里**新出现、不是主窗口、没被别的视口认领**的那个窗口。
    fn polish_child_once(&mut self, vid: egui::ViewportId, title: &str) -> bool {
        let main = self.main_hwnd_now();
        let claimed: Vec<isize> = self.child_hwnd.iter().map(|(_, h)| *h).collect();
        let mut cands: Vec<(isize, String)> = crate::win::windows_of_pid(std::process::id())
            .into_iter()
            .filter(|(h, _)| *h != main && !claimed.contains(h))
            .collect();
        if cands.is_empty() {
            return false;
        }
        // 同一帧可能刚建出好几个窗口：优先认标题对得上的那个（脏标签带 `●`，所以用 contains）
        let hwnd = match cands.iter().position(|(_, t)| t.contains(title)) {
            Some(i) => cands.swap_remove(i).0,
            None if cands.len() == 1 => cands[0].0,
            None => return false,
        };
        let ok = crate::win::polish_hwnd(hwnd);
        if ok {
            self.child_hwnd.push((vid, hwnd));
        }
        ok
    }

    /// 主窗口的 hwnd：启动时认下来的那个；万一没认到（窗口还没建出来）再按标题查一次。
    fn main_hwnd_now(&mut self) -> isize {
        if self.main_hwnd == 0 {
            self.main_hwnd = crate::win::find_window_suffix("orditex");
        }
        crate::dialog::set_owner_hwnd(self.main_hwnd);
        self.main_hwnd
    }

    /// 画"第 k 个拆出去的文档"：临时挂进 docs → 画 → 取回来。
    ///
    /// 用 `serial` 认领，不用下标：画的这一帧里用户可能又开了文件/关了标签，下标会漂。
    /// 画一个拆出去窗口里的文档（`pub` 是为了能在集成测试里直接跑：
    /// `show_viewport_immediate` 没法在无头环境里开真窗口，但这个函数不需要窗口。）
    pub fn draw_detached_doc(&mut self, ctx: &egui::Context, k: usize) {
        if k >= self.detached.len() {
            return;
        }
        let placeholder = Document::untitled(self.lang);
        let doc = std::mem::replace(&mut self.detached[k].doc, placeholder);
        let serial = doc.serial;
        self.docs.push(doc);
        let saved_active = self.active;
        let saved_last = self.last_active;
        self.active = self.docs.len() - 1;
        if std::env::var("ORDITEX_DETACH_LOG").is_ok() {
            use std::io::Write;
            let d = &self.docs[self.active];
            use orditex_core::TextBuffer;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open("orditex-detach.log")
            {
                let _ = writeln!(
                    f,
                    "enter k={k} serial={serial} docs={} active={} title={:?} path={:?} welcome={} len={}",
                    self.docs.len(), self.active, d.title, d.path, d.show_welcome, d.buffer.len_bytes()
                );
            }
        }
        self.last_active = self.active; // 侧栏目录同步逻辑不参与（子窗口没有侧栏）
        // 子窗口里我们不自己摆 IME 候选窗（那套是按主窗口的 hwnd 算的）
        crate::ime::set_suppressed(true);
        self.draw_window(ctx, WinMode::Detached);
        // 这个窗口的关闭确认画在**它自己**里（UI-27）：`draw_close_confirm` 只对
        // "当前 ctx 就是这个视口" 的情形动手，别的窗口调用会自己返回。
        self.draw_close_confirm(ctx);
        if std::env::var("ORDITEX_DETACH_LOG").is_ok() {
            use std::io::Write;
            let d = self.doc();
            use orditex_core::TextBuffer;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open("orditex-detach.log")
            {
                let _ = writeln!(
                    f,
                    "after-draw docs={} active={} title={:?} welcome={} len={} found={}",
                    self.docs.len(), self.active, d.title, d.show_welcome, d.buffer.len_bytes(),
                    self.docs.iter().position(|x| x.serial == serial).is_some()
                );
            }
        }
        crate::ime::set_suppressed(false);
        self.active = saved_active;
        self.last_active = saved_last;
        if let Some(pos) = self.docs.iter().position(|d| d.serial == serial) {
            let d = self.docs.remove(pos);
            if pos < self.active {
                self.active = self.active.saturating_sub(1);
            }
            self.active = self.active.min(self.docs.len().saturating_sub(1));
            self.detached[k].doc = d;
        }
    }
}

// `update` 只是 eframe 的壳子；真正的每帧逻辑放在普通方法里，测试才好直接调。
impl OrditexApp {
    /// 真正的每帧逻辑。抽出来是为了能在测试里用合成输入直接跑，不需要真的开窗口。
    pub fn ui(&mut self, ctx: &egui::Context) {
        if self.clear_done_quit { ctx.request_repaint(); return; }
        self.ui_now = ctx.input(|i| i.time);
        self.sync_active_toc();
        // 动效策略：生产读配置+Windows 显示动画；无头测试/new_for_test 默认 Off 直接终态，显式 override 才播。
        if let Some(p) = self.motion_override {
            crate::ui::motion::install_policy(ctx, p);
        } else if self.motion_runtime {
            crate::ui::motion::refresh(ctx, self.config.motion);
        } else {
            crate::ui::motion::install_policy(ctx, crate::ui::motion::Policy::Off);
        }
        // 批 D：原生 egui 弹出层（工具栏溢出等）也跟随同一策略：Gentle=QUICK 淡入，Off/Reduced=0 即时。
        let anim_t = if crate::ui::motion::enabled(ctx) { crate::ui::motion::QUICK } else { 0.0 };
        if (ctx.style().animation_time - anim_t).abs() > 0.0001 { ctx.style_mut(|st| st.animation_time = anim_t); }
        if let Some(replace) = self.pending_find_mode.take() {
            self.find_origin = self.doc().cursor;
            self.find_open = true;
            self.find_replace_mode = replace;
            self.find_focus_pending = true;
            self.find_query.clear();
            self.find_replace.clear();
            self.find_hits.clear();
            self.find_index = 0;
            self.find_capped = false;
            self.find_error = None;
        }
        self.pump_fullscreen_drag(ctx);
        self.sync_viewport_maximized(ctx);
        // Deferred open for project search from menu/palette (opening click belongs to the menu, not outside).
        if self.pending_project_search_open {
            self.pending_project_search_open = false;
            self.project_open = true;
            self.project_focus_pending = true;
            self.project_query.clear();
            self.project_results.clear();
            self.project_index = 0;
        }
        // F-30：加载/刷新保存的搜索与收藏（工程根变化时重载并清掉上一个工程的查询/结果/草稿）。
        self.saved_ensure();
        // F-25：写作统计——把活动文档的实时字数喂给 StatsStore（节流落盘）。
        // （键盘暂存已统一到 `key_frame_begin`：docs/44 I1，不再由 replace / stats 各自收事件。）
        self.stats_ui_frame(ctx);
        // 连续预览换路径：拼接预览标签标题跟随界面语言（中/英）；编辑后刷新分界用 live ranges。
        self.stitch_sync_title();
        self.stitch_sync_live_ranges();
        // ---- F-15 第二半：缺图占位块的重选请求 → 原生「选图片」对话框 ----
        // 点击发生在上一帧的 `ui::editor::draw` 里（它只记 `image_reselect_request`，不弹任何东西）。
        // 这里在**本帧任何绘制之前**把请求升级成 `pending_dialog`；本帧末尾统一的
        // `pending_dialog.take() → dialog::spawn` 再把它交给后台线程去弹 rfd。
        // 为什么不放在下面 spawn 那一段的前面：editor 在本函数里先画，若在那里转换，
        // 点击当帧就会立刻 spawn（无窗口测试里点一下占位块就会弹真对话框）。
        // 已有别的对话框在排队就不抢，请求留到下一帧。
        if self.pending_dialog.is_none() {
            if let Some((line, old_src)) = self.image_reselect_request.take() {
                self.pending_dialog = Some(crate::dialog::Kind::ReselectImage { line, old_src });
            }
        }
        // 验收探针：把每帧开头 egui 收到的原始事件打出来（只读，ORDITEX_EVENT_LOG=1 才写）
        if std::env::var("ORDITEX_EVENT_LOG").is_ok() {
            let evs: Vec<String> =
                ctx.input(|i| i.events.iter().map(|e| format!("{e:?}")).collect());
            if !evs.is_empty() {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open("orditex-events.log")
                {
                    let _ = writeln!(f, "{}", evs.join(" ; "));
                }
            }
        }
        // 截图模式 / 明确关动画时：把 egui 的动画时间清零。
        // 否则 eframe 在第 2 帧存图，窗口还没淡入完，截出来是一片空白。
        if std::env::var("EFRAME_SCREENSHOT_TO").is_ok() || std::env::var("ORDITEX_NO_ANIM").is_ok() {
            ctx.style_mut(|st| st.animation_time = 0.0);
        }
        // 测试钩子：强制缩放（验 150% / 200% 排版用）。
        // 改系统缩放要注销，这个不用，也不影响别人。
        if let Ok(v) = std::env::var("ORDITEX_SCALE") {
            if let Ok(f) = v.parse::<f32>() {
                if (0.5..=4.0).contains(&f) && (ctx.pixels_per_point() - f).abs() > 0.01 {
                    ctx.set_pixels_per_point(f);
                }
            }
        }
        // egui 的 IME 事件：`ImeEvent::Preedit` 是 winit 从 `WM_IME_COMPOSITION` 转过来的，
        // 是组合串的**备用来源**。imm32 轮询在 TSF 输入法下读不到串，这条如果通，
        // 拼音就能显示（`ORDITEX_IME_LOG=1` 会记下收到的串）。
        {
            let now = self.ui_now;
            let events = ctx.input(|i| i.events.clone());
            let prev_was = self.ime_was_composing;
            let os_active = crate::ime::os_composing();
            // 第四轮（微软拼音回归隔离）：本帧 winit/OS 是否正在用**标准 IME 事件**报告组合。
            let native_ime = prev_was
                || os_active
                || self.ime_active_egui
                || !self.ime_preedit.is_empty()
                || !self.ime_preedit_egui.is_empty()
                || events.iter().any(|e| matches!(e, egui::Event::Ime(_)));
            // 第三轮：本帧之前窗口过程观察到的「输入法已接管（VK_PROCESSKEY）」按键，按到达顺序。
            let raw_consumed = crate::ime::take_ime_consumed_keys();
            if !raw_consumed.is_empty() {
                diag_input(&format!(
                    "raw processkey vks={:x?} native_ime={native_ime} os_active={os_active} prev_was={prev_was} tsf_only={} composing={}",
                    raw_consumed, crate::ime::current_tsf_only(), self.ime_is_composing()
                ));
            }
            let mut ime_consumed = std::collections::VecDeque::from(raw_consumed.clone());
            // 微软拼音等标准 IME：组合态/Preedit/Commit/守卫本来就可靠，PROCESSKEY 只是同一次按键的
            // TSF 包装，绝不能拿它再干扰编辑键。只有「标准 IME 事件全都没有」的帧（搜狗 TSF 组合）
            // 才启用 PROCESSKEY 兜底。
            if native_ime {
                ime_consumed.clear();
            }
            self.ime_consumed_frame = ime_consumed.clone();
            if std::env::var_os("ORDITEX_IME_LOG").is_some() && !raw_consumed.is_empty() {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ime.log") {
                    let _ = writeln!(
                        f,
                        "ime-keyqueue t={now:.3} native_ime={native_ime} raw={raw_consumed:x?} fallback_used={}",
                        !native_ime
                    );
                }
            }
            let os_end = crate::ime::os_end_seq();
            let os_ended = os_end != self.ime_os_end_seen;
            self.ime_os_end_seen = os_end;
            let mut last: Option<String> = None;
            let mut has_commit = false;
            let mut saw_disabled = false;
            let mut saw_ime_activity = false;
            let mut saw_enter_key = false;
            let mut saw_backspace_key = false;
            // 其它按键（空格/数字/方向等）：若与 Commit/组合结束同帧出现，说明这一下不是回车提交、
            // 也不是退格删最后一个拼音——不武装对应守卫，免得吞掉用户紧接着的正常输入。
            let mut other_key = false;
            for e in &events {
                // 这个 egui 按键是否对应窗口过程看到的 VK_PROCESSKEY（输入法已接管）：
                // 只对账 `pressed:true` 的 Key 事件（与 WndProc 只记 keydown 对应）。分类/守卫仍照旧看它，
                // 编辑器则据此跳过，不再把退格/回车/方向/删除当编辑命令。
                let ime_key_handled = match e {
                    egui::Event::Key { key, pressed: true, modifiers, .. } => {
                        let matched = crate::ime::ime_consumed_key_matches(&mut ime_consumed, *key);
                        // Ctrl/Alt 组合是应用快捷键（保存/撤销/全选…），即使 TSF 把 keydown 包成
                        // PROCESSKEY 也属于用户对应用的命令，绝不能被当成输入法吃的文本键吞掉。
                        matched && !modifiers.command && !modifiers.ctrl && !modifiers.alt
                    }
                    _ => false,
                };
                // 输入链路诊断（滚动文件 ime-input.log，只记事件类型/键名/长度，不记正文）：
                // 复查「用搜狗打字偶发卡住」时判断键有没有到应用、是否被 PROCESSKEY 兜底跳过、搜狗的 Text/Commit 有没有来。
                match e {
                    egui::Event::Key { key, pressed, modifiers, .. } => diag_input(&format!(
                        "ev Key {key:?} pressed={pressed} mods={modifiers:?} ime_key_handled={ime_key_handled} native={native_ime} composing={} os_active={os_active} bs_guard={:.3} enter_guard={:.3}",
                        self.ime_is_composing(), self.ime_backspace_until, self.ime_commit_until
                    )),
                    egui::Event::Text(s) => diag_input(&format!(
                        "ev Text chars={} native={native_ime} composing={} os_active={os_active}",
                        s.chars().count(), self.ime_is_composing()
                    )),
                    egui::Event::Ime(ev) => diag_input(&format!(
                        "ev Ime {} native={native_ime} composing={} os_active={os_active}",
                        match ev {
                            egui::ImeEvent::Preedit(s) => format!("Preedit chars={}", s.chars().count()),
                            egui::ImeEvent::Commit(s) => format!("Commit chars={}", s.chars().count()),
                            egui::ImeEvent::Enabled => "Enabled".to_string(),
                            egui::ImeEvent::Disabled => "Disabled".to_string(),
                        },
                        self.ime_is_composing()
                    )),
                    egui::Event::WindowFocused(f) => diag_input(&format!("ev WindowFocused {f}")),
                    _ => {}
                }
                if std::env::var_os("ORDITEX_IME_LOG").is_some() {
                    let show = match e {
                        egui::Event::Key { .. } | egui::Event::Ime(_) | egui::Event::Text(_) => true,
                        _ => false,
                    };
                    if show {
                        use std::io::Write;
                        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ime.log") {
                            let _ = writeln!(f, "ev t={now:.3} composing_before={} os_active={} ime_key_handled={ime_key_handled} {e:?}", self.ime_is_composing(), crate::ime::os_composing());
                        }
                    }
                }
                match e {
                    egui::Event::Ime(ev) => {
                        saw_ime_activity = true;
                        match ev {
                            egui::ImeEvent::Preedit(s) => {
                                last = Some(s.clone());
                                self.ime_active_egui = true;
                            }
                            egui::ImeEvent::Commit(_) => {
                                last = Some(String::new());
                                has_commit = true;
                                self.ime_active_egui = false;
                            }
                            egui::ImeEvent::Disabled => {
                                last = Some(String::new());
                                saw_disabled = true;
                                self.ime_active_egui = false;
                            }
                            egui::ImeEvent::Enabled => {
                                self.ime_active_egui = true;
                            }
                        }
                    }
                    egui::Event::Key { key, pressed: true, .. } => match key {
                        egui::Key::Enter => saw_enter_key = true,
                        egui::Key::Backspace => saw_backspace_key = true,
                        _ => other_key = true,
                    },
                    egui::Event::Text(_) => other_key = true,
                    _ => {}
                }
            }
            // 本帧事件处理完后的 egui/winit/OS 组合态（不含 app.ime_preedit：它是上一帧解析结果，
            // 要等编辑器里的 IMM 轮询刷新）。只要还有任一路径说「正在组合」，就不算结束。
            let egui_state_active = self.ime_active_egui
                || last.as_deref().map(|s| !s.is_empty()).unwrap_or(false)
                || (last.is_none() && !self.ime_preedit_egui.is_empty());
            let now_event_composing = egui_state_active || os_active;
            let ended_now = (prev_was || has_commit || saw_disabled || os_ended) && !now_event_composing;

            // ---- ① Enter 提交守卫（第一轮，保持原语义）----
            if has_commit {
                if other_key || saw_backspace_key {
                    self.ime_commit_until = 0.0;
                } else {
                    // 提交帧（含紧随其后的下一帧）里第一下 Key::Enter 视为同一次物理回车，吞掉。
                    self.ime_commit_until = now + IME_COMMIT_GUARD_SECS;
                }
            } else if other_key || saw_backspace_key {
                self.ime_commit_until = 0.0;
            }

            // ---- ② 组合结束后的 Backspace 守卫（第二轮实机反馈）----
            // 连续退格删拼音删到最后一个：组合结束（Disabled/Commit/OS END/上一帧还在组合本帧不在）
            // 与同一次物理 Backspace 同帧或紧邻一帧到达。武装一个短守卫，让编辑器吞掉这第一下退格。
            // 回车提交（saw_enter）与选词提交（other_key）都不武装，只吞真正的「结束退格」。
            if ended_now && !other_key && !saw_enter_key {
                self.ime_backspace_until = now + IME_BACKSPACE_GUARD_SECS;
            } else if other_key || saw_enter_key {
                self.ime_backspace_until = 0.0;
            }
            if std::env::var("ORDITEX_IME_LOG").is_ok()
                && (ended_now || saw_ime_activity || os_ended || os_active || prev_was)
            {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ime.log") {
                    let _ = writeln!(
                        f,
                        "ime-state t={now:.3} prev_was={prev_was} egui_active={} os_active={os_active} os_ended={os_ended} ended_now={ended_now} bs_key={saw_backspace_key} enter_key={saw_enter_key} other={other_key} => bs_guard={:.3} enter_guard={:.3}",
                        egui_state_active, self.ime_backspace_until, self.ime_commit_until
                    );
                }
            }
            if let Some(p) = last {
                if std::env::var("ORDITEX_IME_LOG").is_ok() {
                    use std::io::Write;
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ime.log") {
                        let _ = writeln!(f, "egui preedit={p:?}");
                    }
                }
                self.ime_preedit_egui = p;
            }
        }
        // 临时输入探针（`ORDITEX_INPUT_LOG=1`）：把 app 实际收到的指针事件写进文件，
        // 用来对比"工具送出去的坐标"与"应用理解的坐标"（排查 150% DPI 的命中问题）。
        if std::env::var("ORDITEX_INPUT_LOG").is_ok() {
            let (pos, click, down, rect, ppp, screen) = ctx.input(|i| (
                i.pointer.interact_pos(),
                i.pointer.any_click(),
                i.pointer.primary_down(),
                i.viewport().inner_rect,
                i.viewport().native_pixels_per_point.unwrap_or(0.0),
                i.screen_rect(),
            ));
            if click || down {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open("orditex-input.log")
                {
                    let phys = crate::win::cursor_and_window_rect(crate::win::find_window_suffix("orditex"));
                    let _ = writeln!(
                        f,
                        "pos={:?} click={click} down={down} inner={:?} screen={:?} native_ppp={ppp} ppp={} phys(cursor x,y / win l,t,r,b)={:?}",
                        pos, rect, screen, ctx.pixels_per_point(), phys
                    );
                }
            }
        }

        // Non-editor layers（侧栏重命名 / 查找 / 首选项等 TextEdit 或按钮）：
        // IME 组合期间的按键属于输入法，不能同时进入 egui TextEdit 当普通编辑键。
        // 以前只挡了 Enter/Esc：搜狗 TSF 下侧栏重命名里打拼音按 Backspace 会既删输入法拼音、
        // 又让 TextEdit 删掉上一个已提交的字（用户实机反馈）。现在统一按与编辑器相同的口径过滤：
        // - 组合态（IMM/egui/OS 任一路径）期间，所有非 Ctrl/Alt 的 Key{pressed} 都不交给非编辑器层；
        // - Sogou 式 PROCESSKEY 兜底帧，按 VK 对账表精确跳过被输入法接管的那些 Key（队列当帧消费）。
        // Event::Text / Ime::Commit 等上屏文本不在此列，照常进入 TextEdit。
        let ime_enter_blocked = self.ime_enter_blocked(self.ui_now);
        let ime_esc_blocked = self.ime_is_composing()
            || self.ime_consumed_frame.iter().any(|&vk| vk == 0x1B)
            || ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Ime(egui::ImeEvent::Disabled))));
        let layer_ime_composing = self.ime_is_composing();
        let mut layer_consumed = self.ime_consumed_frame.clone();
        if !self.key_owner().is_editor()
            && (layer_ime_composing || !layer_consumed.is_empty() || ime_enter_blocked || ime_esc_blocked)
        {
            let mut saw_blocked_enter = false;
            ctx.input_mut(|i| {
                i.events.retain(|ev| match ev {
                    egui::Event::Key { key, pressed: true, modifiers, .. }
                        if !modifiers.command && !modifiers.ctrl && !modifiers.alt =>
                    {
                        // 搜狗等纯 PROCESSKEY 输入法：这一下已被输入法接管（删拼音/移候选/选词），
                        // 非编辑器 TextEdit 不得再处理一次。按事件顺序消费对账队列。
                        let consumed = crate::ime::ime_consumed_key_matches(&mut layer_consumed, *key);
                        if layer_ime_composing || consumed {
                            if *key == egui::Key::Enter { saw_blocked_enter = true; }
                            return false;
                        }
                        if *key == egui::Key::Enter && ime_enter_blocked {
                            saw_blocked_enter = true;
                            return false;
                        }
                        if *key == egui::Key::Escape && ime_esc_blocked {
                            return false;
                        }
                        true
                    }
                    // 带 Ctrl/Alt/Command 的快捷键永远属于应用（保存/撤销/选择等），不受 IME 兜底影响。
                    _ => true,
                });
            });
            if saw_blocked_enter && !self.ime_is_composing() {
                self.ime_commit_until = 0.0;
            }
        }

        // docs/44 I1：本帧键盘事件统一归最上层（或编辑器）。先收起键盘事件，再让各层在绘制时
        // `replay_keys_for` 取回；编辑器与全局快捷键这一帧都看不到它们。
        self.key_frame_begin(ctx);

        // 单实例转发过来的"打开这个文件"（另一个 orditex 进程发来的 WM_COPYDATA）。
        //
        // 用户口径（2026-12-14）：**双击文件打开 = 开一个新窗口**，不是塞进已有窗口的标签。
        // 塞成标签的话，人双击完看到的是原来那个文档，"文件没打开"的错觉；而且同进程
        // 多视口已经很便宜（第二个窗口 +6 MB），没必要省这一下。
        // `ORDITEX_OPEN_AS_TAB=1` 可以退回"当标签打开"的老行为。
        // S01：已有实例转发的每个路径先分类：有效工程根走安全工程打开、有效文件照旧、目录/元数据/不可读只报错不造稿。
        let forwarded = crate::ipc::pump();
        self.handle_forwarded_paths(forwarded);
        self.refresh_spell();
        self.handle_resize(ctx);
        // 显式允许 IME：只靠 output.ime 的副作用在 winit 上不可靠
        // （实测 Preedit/Commit 事件 0 次，用户完全看不到拼音）。
        if !self.ime_allowed_sent {
            self.ime_allowed_sent = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::IMEAllowed(true));
            if std::env::var("ORDITEX_IME_LOG").is_ok() {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ime.log") {
                    let _ = writeln!(f, "sent ViewportCommand::IMEAllowed(true)");
                }
            }
        }
        // **自动保存**（LB-03）：`config.autosave_secs` 以前只有首选项面板读写，
        // 全仓没有消费者——设成 4 秒等 15 秒，磁盘一个字节都没动。这里补上真正的消费者。
        if self.config.autosave_secs > 0 {
            let now = ctx.input(|i| i.time);
            let due = self.config.autosave_secs as f64;
            if now - self.last_autosave >= due {
                self.last_autosave = now;
                if self.doc().dirty && self.doc().path.is_some() && !self.doc().readonly && !self.doc().write_conflict {
                    let ok = self.doc_mut().save();
                    if !ok {
                        if let Some(e) = self.doc().save_error.clone() {
                            self.last_error = Some(format!("自动保存失败：{e}"));
                        }
                    } else { self.sync_saved_doc_word_count(); }
                }
            }
        }

        // 大段编辑（>64KiB）：WAL 明确不收（`FullFlushRequired`），必须当场整篇落盘，
        // 否则这段内容在崩溃前没有任何保护（ST-08：以前连标记都被丢掉）。
        // 主窗后台/拆窗也属于该保护承诺；按稳定 serial 遍历并逐文档报错。
        self.flush_large_edits_all_docs();
        // 打字停下来 250ms：把 WAL 补一次 fsync（DS-13）。
        // 否则「断电最多丢 200ms」只在**持续打字**时成立，停手后的最后一条可能无限期不落盘。
        self.doc_mut().io.idle_sync();
        // 会话恢复：每 2 秒把标签/光标/滚动/未保存草稿写一次（有改动才写）
        self.write_gui_status(ctx.input(|i| i.time));
        if self.hot_exit {
            let now = ctx.input(|i| i.time);
            if now - self.session_saved_at > 2.0 {
                self.session_saved_at = now;
                self.save_session();
                self.persist_file_window_geometry();
            }
        }
        // 错误必须可见：把 last_error 转成提示条（之前它是死字段）。
        // 同一条错误还在屏幕上时不叠第二条：提示条留 8 秒，连着改两次档就会并排两条
        // 一模一样的红条（用户报的"反复弹红色 toast"）。
        if let Some(msg) = self.last_error.take() {
            if !self.toasts.iter().any(|t| t.text == msg) {
                let now = ctx.input(|i| i.time);
                self.toasts.push(crate::ui::toast::Toast::error(msg, now));
            }
        }
        if let Some(msg) = self.doc().save_error.clone() {
            if !self.toasts.iter().any(|t| t.text == msg) {
                let now = ctx.input(|i| i.time);
                self.toasts.push(crate::ui::toast::Toast::error(msg, now));
            }
            self.doc_mut().save_error = None;
        }
        // 普通原生对话框照旧；SaveAs 必须由带文档身份的请求启动，不能再默认落到返回时的 active。
        if let Some(kind) = self.pending_dialog.take() {
            if kind == crate::dialog::Kind::SaveAs {
                if self.pending_save.is_none() && self.inflight_save.is_none() && !crate::dialog::busy() {
                    let serial = self.doc().serial;
                    let name = Self::default_save_name(self.doc());
                    let _ = self.request_save_as(serial, SaveRequestPurpose::Ordinary, name);
                }
            } else {
                crate::dialog::spawn(kind, ctx.clone());
            }
        }
        self.start_pending_save(ctx);
        if let Some(res) = crate::dialog::poll_ticket() {
            if res.kind == crate::dialog::Kind::SaveAs {
                let mine = self.inflight_save.as_ref().map(|x| x.ticket) == Some(res.ticket);
                if mine {
                    let inf = self.inflight_save.take().unwrap();
                    self.handle_save_as_result(inf.request, res.picked, ctx);
                }
                // 过期/迟到的保存结果只丢弃：绝不能改写成对当前 active 的保存。
            } else if let Some(path) = res.picked {
                match res.kind {
                    crate::dialog::Kind::OpenFile => self.open_any(path),
                    crate::dialog::Kind::OpenFolder => self.open_folder_path(&path),
                    crate::dialog::Kind::ImportDocx => self.import_docx_at(&path),
                    crate::dialog::Kind::InsertImage => { self.insert_image_file(&path); }
                    crate::dialog::Kind::ReselectImage { line, old_src } => { self.reselect_image_at(line, &old_src, &path); }
                    crate::dialog::Kind::SaveAs => {}
                    crate::dialog::Kind::SaveProjectFolder => self.save_into_project(&path),
                    crate::dialog::Kind::NewProjectParent { .. } => self.begin_new_project_in_parent(&path),
                    crate::dialog::Kind::OpenProjectFolder { .. } => { self.open_existing_project_at(&path); }
                    crate::dialog::Kind::ExportWord => self.export_to(orditex_convert::Target::Docx, &path),
                    crate::dialog::Kind::ExportHtml => self.export_to(orditex_convert::Target::Html, &path),
                    crate::dialog::Kind::ExportPlain => self.export_to(orditex_convert::Target::Plain, &path),
                }
            }
        }
        self.process_save_queue(ctx);
        self.draw_close_confirm(ctx);
        crate::ui::clear_data::draw(ctx, self);
        // 确认窗收掉之后，「刚从拆窗收回来」的标记就过期了（UI-42）：不清的话，
        // 下次关窗会把早就变成普通标签的文档也标成「（拆出窗口）」。
        if self.close_confirm.is_none() {
            self.merged_serials.clear();
        }
        // 每帧都上报 IME 光标矩形。
        // egui-winit 的规则是「这一帧 output.ime 为 None 就 set_ime_allowed(false)」，
        // 所以只在画光标那一支里设会导致组合中途被打断（用户验收报的 H-07 第二半）。
        if !self.palette_open {
            if let Some(caret) = self.ime_caret {
                if std::env::var("ORDITEX_IME_LOG").is_ok() {
                    let key = format!("{:.1},{:.1}", caret.min.x, caret.min.y);
                    if !self.ime_log_last.is_empty() && self.ime_log_last != key {
                        use std::io::Write;
                        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ime.log") {
                            let _ = writeln!(f, "IMERect moved to {:?}", caret);
                        }
                    }
                    if !self.ime_log_last.is_empty() && self.ime_log_last == "first" {
                        // 首次
                    }
                    self.ime_log_last = if self.ime_log_last.is_empty() { "first".into() } else { key };
                }
                ctx.output_mut(|o| {
                    o.ime = Some(egui::output::IMEOutput { rect: caret, cursor_rect: caret })
                });
                self.ime_report_frames += 1;
                if std::env::var("ORDITEX_IME_LOG").is_ok() && self.ime_report_frames % 60 == 0 {
                    use std::io::Write;
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-ime.log") {
                        let _ = writeln!(f, "alive: reported IME rect {} times", self.ime_report_frames);
                    }
                }
            }
        }
        // 全部替换确认（命中太多时先问一句，避免 UI 僵住）。它在查找条之上：键盘先交给它。
        self.replay_keys_for(ModalLayer::ReplaceAllConfirm, ctx);
        if self.find_confirm_all
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
            && self.ime_preedit.is_empty()
        {
            // Esc = 取消这次全部替换，停留在查找条（不误触编辑器，也不关查找条）。
            self.find_confirm_all = false;
        }
        if self.find_confirm_all {
            let n = self.find_hits.len();
            let mut go: Option<bool> = None;
            egui::Window::new(if self.lang == Lang::Zh { "全部替换" } else { "Replace all" })
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.add_space(4.0);
                    ui.label(format!(
                        "{} {} {}",
                        if self.lang == Lang::Zh { "将替换" } else { "About to replace" },
                        if self.find_capped { format!("{n}+") } else { n.to_string() },
                        if self.lang == Lang::Zh { "处。这一步不可中途取消。" } else { "occurrences." }
                    ));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button(if self.lang == Lang::Zh { "替换" } else { "Replace" }).clicked() {
                            go = Some(true);
                        }
                        if ui.button(if self.lang == Lang::Zh { "取消" } else { "Cancel" }).clicked() {
                            go = Some(false);
                        }
                    });
                });
            match go {
                Some(true) => {
                    self.find_confirm_all = false;
                    let n = self.find_replace_all();
                    self.last_error = Some(format!(
                        "{} {}",
                        if self.lang == Lang::Zh { "替换了" } else { "replaced" },
                        n
                    ));
                }
                Some(false) => self.find_confirm_all = false,
                None => {}
            }
        }

        // 磁盘冲突三选一（保存时发现文件被外部改过）。必须明确选择：Esc 不关、不算取消。
        self.replay_keys_for(ModalLayer::ConflictConfirm, ctx);
        if self.doc().conflict {
            let mut choice: Option<u8> = None;
            let path_label = self
                .doc()
                .path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            egui::Window::new(if self.lang == Lang::Zh { "文件已被外部修改" } else { "File changed on disk" })
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.add_space(4.0);
                    ui.label(format!(
                        "磁盘上的 {} 在打开之后被别的程序改过。",
                        path_label
                    ));
                    ui.label(egui::RichText::new(if self.lang == Lang::Zh {
                        "直接覆盖会丢掉对方的改动。"
                    } else {
                        "Overwriting will discard the other change."
                    }).color(theme::ink_faint()).size(12.0));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button(if self.lang == Lang::Zh { "覆盖保存" } else { "Overwrite" }).clicked() {
                            choice = Some(1);
                        }
                        if ui.button(if self.lang == Lang::Zh { "另存为…" } else { "Save as…" }).clicked() {
                            choice = Some(2);
                        }
                        if ui.button(if self.lang == Lang::Zh { "放弃" } else { "Discard" }).clicked() {
                            choice = Some(3);
                        }
                    });
                });
            match choice {
                Some(1) => {
                    let text = self.doc().buffer.slice(0..self.doc().buffer.len_bytes()).to_string();
                    if let Some(path) = self.doc().path.clone() {
                        let r = self.doc_mut().io.force_save(&path, &text);
                        match r {
                            Ok(_) => {
                                let h = orditex_store::fnv1a64(text.as_bytes());
                                self.doc_mut().dirty = false;
                                self.doc_mut().disk_hash = h;
                                self.doc_mut().disk_text_hash = Some(h);
                                self.doc_mut().conflict = false;
                                self.doc_mut().write_conflict = false;
                                self.doc_mut().save_error = None;
                            }
                            Err(e) => {
                                // 用户已明确选择覆盖，但写失败：dirty 保留，且保护 latch 必须留着；
                                // force_save 自己已恢复原磁盘戳，之后不能无确认重试覆盖。
                                self.doc_mut().conflict = false;
                                self.doc_mut().save_error = Some(format!("覆盖保存失败，磁盘原版本保留：{e}"));
                            }
                        }
                    }
                }
                Some(2) => {
                    // 只收掉窗口；另存成功前 write_conflict 仍锁住自动/普通写入，取消也不会丢保护。
                    self.doc_mut().conflict = false;
                    let serial = self.doc().serial;
                    let name = Self::default_save_name(self.doc());
                    let _ = self.request_save_as(serial, SaveRequestPurpose::Ordinary, name);
                }
                Some(3) => {
                    // 「放弃本次保存」不是同意覆盖：保留草稿与 dirty，write_conflict 继续阻止后台落盘。
                    self.doc_mut().conflict = false;
                    self.doc_mut().save_error = Some("已放弃本次保存（磁盘上的版本保留，草稿仍在）".into());
                }
                _ => {}
            }
        }

        // 关于浮层：和首选项/快捷键/导入报告**同一套**面板（`ui/about.rs`：
        // Area + Order::Tooltip + Frame::none().fill(surface()).rounding(RADIUS_CARD)）。
        // 不用 `egui::Window` —— 那套系统灰底 / 系统标题栏 / 灰色默认按钮和纸面配色
        // 完全是两个画风（用户截图吐槽过，UI-29）。
        crate::ui::about::draw_about(ctx, self);
        crate::ui::update_check::draw(ctx, self);
        // 窗口标题跟着当前文档走，便于多窗口时在任务栏区分
        {
            let want = self.window_title_for(self.doc());
            if want != self.title_cache {
                self.title_cache = want.clone();
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(want));
            }
        }
        // 光标一动就重置闪烁相位：先实心 0.45 秒，再开始闪
        let now = ctx.input(|i| i.time);
        let cur = self.doc().cursor;
        if cur != self.last_caret {
            self.last_caret = cur;
            self.caret_epoch = now;
        }
        if std::env::var("ORDITEX_MEM_LOG").is_ok() {
            let (galleys, fps) = (ctx.fonts(|f| f.num_galleys_in_cache()), ctx.input(|i| i.time));
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("orditex-mem.log") {
                let _ = writeln!(f, "t={fps:.1} galleys={galleys}");
            }
        }
        // GUI-M01 退出确认：原生 close_requested 可以反复到达（第二次点 X / 拆窗确认或另存为未决时再点）。
        // 只有显式一次批准令牌才放行；任何在途确认/保存/拆窗优先，重复请求一律 CancelClose 且不改已有确认。
        // 只有第一下未经批准的新退出请求才把拆窗收回主窗，之后才可统一询问脏稿。
        if ctx.input(|i| i.viewport().close_requested()) {
            self.persist_file_window_geometry();
            if self.project.is_some() && self.hot_exit && !self.clear_writes_disabled { self.save_session(); }
            if self.close_approved_for_quit {
                self.close_approved_for_quit = false; // 一次性令牌交还 eframe 真正关闭；后续若仍存活必须重新获准
                if !self.settle_clean_docs_for_quit() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                }
            } else if self.close_confirm.is_some() || self.pending_intent.is_some() || self.awaiting_save.is_some() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            } else {
                if !self.detached.is_empty() { self.merge_detached_back(); }
                let dirty: Vec<usize> = self.docs.iter().enumerate().filter(|(_, d)| d.dirty && !d.readonly).map(|(i, _)| i).collect();
                if !dirty.is_empty() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    if dirty.iter().any(|&i| self.docs[i].stitch.is_some()) {
                        self.stitch_pending = Some(crate::stitch::StitchPending::Quit);
                        self.close_confirm = Some(CloseIntent::StitchLeave);
                        self.stitch_confirm_hits = crate::stitch::StitchConfirmHits::default();
                    } else {
                        self.close_victims = dirty;
                        self.close_confirm = Some(CloseIntent::Quit);
                    }
                } else if !self.settle_clean_docs_for_quit() {
                    // 没有脏稿但净零 WAL 收尾失败：停下并保留记录，不能静默退出。
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                }
            }
        }
        // 拆出去的窗口拖回标签条 → 收回成标签（UI-41）。放在画窗口**之前**：
        // 收回来的文档这一帧就该以标签的形式画出来，高亮也不该晚一帧。
        // 左键状态问系统（拖窗口是系统在管的模态循环，egui 收不到）。
        let down = crate::win::cursor_screen_points(ctx.pixels_per_point())
            .map(|(_, _, d)| d)
            .unwrap_or(false);
        self.drag_back_tick(ctx, down);
        self.handle_shortcuts(ctx);
        {
            // F-10：拖进窗口的图片文件 → 插入成图片
            let dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
                i.raw
                    .dropped_files
                    .iter()
                    .filter_map(|f| f.path.clone())
                    .filter(|p| crate::ui::imageblock::is_image_ext(p))
                    .collect()
            });
            for p in dropped {
                self.insert_image_file(&p);
            }
        }

        // 切换标签 → 侧栏目录跟着这个标签（各标签记住自己上次在哪）
        if self.active != self.last_active {
            if let Some(d) = self.docs.get_mut(self.last_active) {
                d.browse = self.sidebar.browse.clone();
            }
            self.sidebar.browse = self.docs.get(self.active).and_then(|d| d.browse.clone());
            self.sidebar.invalidate();
            self.last_active = self.active;
        }
        // 键盘事件暂存由 `key_frame_begin` 统一负责（docs/44 I1）；mentions 等各层在 draw 里取回。
        self.draw_window(ctx, WinMode::Main);

        // ── 验收探针（只读）：ORDITEX_TRACE_LOG=1 时每帧追加一行状态，不改任何行为 ──
        if std::env::var("ORDITEX_TRACE_LOG").is_ok() {
            use std::io::Write;
            let t = ctx.input(|i| i.time);
            let doc_path = self
                .doc()
                .path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|s| s.to_string_lossy().to_string());
            let cursor = self.doc().cursor;
            let scroll = self.doc().scroll;
            let dirty = self.doc().dirty;
            let tabs: Vec<String> = self
                .docs
                .iter()
                .map(|d| {
                    format!(
                        "{}@{:.0}",
                        d.path.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "<untitled>".into()),
                        d.scroll
                    )
                })
                .collect();
            let rows: Vec<String> = self
                .sidebar
                .rows
                .iter()
                .map(|r| format!("{:?}:{}", r.kind, r.key))
                .collect();
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open("orditex-trace.log")
            {
                let _ = writeln!(
                    f,
                    "t={t:.3} tabs={} active={} doc={:?} cursor={} scroll={:.1} dirty={} wrap={} rows={} renaming={:?} blurred={} toast={:?}",
                    self.docs.len(), self.active, doc_path, cursor, scroll, dirty, self.wrap,
                    self.sidebar.rows.len(), self.sidebar.renaming, self.sidebar.rename_blurred,
                    self.sidebar.toast
                );
                let _ = writeln!(f, "  tabs=[{}]", tabs.join(", "));
                let _ = writeln!(f, "  rows=[{}]", rows.join(", "));
            }
        }
        // IME 第二轮：记下本帧结束时的组合态（含 OS 消息观察），供下一帧识别「组合刚结束」。
        self.ime_was_composing = self.ime_is_composing();
        // 本帧结束：没被接走的键盘事件丢弃，绝不残留到下一帧或落到编辑器。
        self.key_frame_end();
    }
}

























