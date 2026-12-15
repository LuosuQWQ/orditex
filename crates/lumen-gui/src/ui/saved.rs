
//! F-30 GUI 接线：左栏「收藏」「保存的搜索」虚拟节点 + 工程搜索面板里的「保存搜索」。
//!
//! 领域层与持久化全在 `lumen_index::saved`（[`lumen_index::SavedStore`]）：
//! `.lumen/saved-searches.json` + `.lumen/favorites.json`，这里不另造存储、不另造搜索后端。
//!
//! - **状态**：[`SavedRuntime`] 挂在 `LumenApp::saved_rt`。每个工程一份 `SavedStore`；
//!   工程根变化（打开/切换/关闭工程）时重载并清掉上一个工程的搜索结果、活动保存搜索、
//!   行内编辑草稿；每帧调用 `refresh()`，外部改了 `.lumen/*.json` 能跟上。
//! - **左栏**：工程 Binder 模式下，侧栏列表下方一块自绘面板（不是新窗口、不是新浮层）：
//!   两个可折叠虚拟节点「收藏」「保存的搜索」。行绘制/热区记在 [`SavedRuntime::hits`]，
//!   键盘 Tab 可达、Enter/Space 激活，accesskit role/name/状态逐行登记。
//! - **保存当前搜索**：现有工程搜索面板（`ui::project_search`）里多一个「保存搜索」按钮，
//!   点开后在面板内多一行名称输入框；重名/空名/正则模式就地说明；保存后左栏节点即时可读。
//! - **执行保存的搜索**：点保存的搜索行 → 把条件填回现有 `project_query / project_case`
//!   并打开现有工程搜索面板；后台线程用 `lumen_index::Index::search` 执行（全词、单文件范围、
//!   大小写、结果上限都按保存的条件），结果转成现有 `ui::project_search::Hit` 交给同一份
//!   结果列表渲染与跳转逻辑。普通键入查找仍然走原来的 `project_search::search`，两条路都落到
//!   `project_results`，面板只有一套。
//! - **坏文件**：加载失败不阻塞，`SavedStore` 回退为空并带警告；警告显示在侧栏节点面板的
//!   警示行 + 一次性提示条，写操作仍可用（写入会先把坏文件备份为 `.bak`）。写盘失败：
//!   错误同时显示在面板错误行与提示条里，内存由 `SavedStore` 回滚。

use std::path::{Path, PathBuf};

use eframe::egui::{self, Align2, Key, Rect, Sense, Vec2};
use egui::accesskit::{Role, Toggled};

use lumen_index::saved::{
    FavoriteResolved, FavoriteState, SavedQuery, SavedSearch, SavedSort, SavedStore,
};
use lumen_index::{Scope, SearchQuery, SearchOutcome};

use crate::app::{KeyOwner, LumenApp, ModalLayer};
use crate::i18n::Lang;
use crate::theme;
use crate::ui::a11y;

/// 虚拟节点区：节标题行高。
pub const SAVED_HEADER_H: f32 = 30.0;
/// 虚拟节点区：条目行高。
pub const SAVED_ROW_H: f32 = 28.0;
/// 提示/错误/空态说明行高。
pub const SAVED_NOTE_H: f32 = 22.0;
/// 行内重命名输入行高。
pub const SAVED_EDIT_H: f32 = 32.0;

/// 侧栏虚拟节点区里可点/可读的一行（热区给用例、截图脚本和键盘焦点测试用）。
#[derive(Debug, Clone, PartialEq)]
pub struct SavedHit {
    pub kind: SavedHitKind,
    /// 行的逻辑 ID：收藏/搜索为条目 ID，标题行为空串，切换当前文档收藏为当前文档相对路径。
    pub id: String,
    pub rect: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedHitKind {
    /// 「收藏」节标题（点击折叠/展开）。
    FavHeader,
    /// 「收藏」节标题右侧的当前文档收藏开关。
    FavToggleCurrent,
    /// 一条收藏（点击打开文档）。
    Favorite,
    /// 一条收藏右侧的「取消收藏」按钮。
    FavRemove,
    /// 「保存的搜索」节标题。
    SearchHeader,
    /// 一条保存的搜索（点击运行）。
    Search,
    /// 一条保存的搜索右侧的「重命名」按钮。
    SearchRename,
    /// 一条保存的搜索右侧的「删除」按钮。
    SearchDelete,
}

/// 工程搜索面板里「保存搜索」控件本帧的矩形（用例点它）。
#[derive(Debug, Clone, Default)]
pub struct SavedSearchUiHits {
    pub save_button: Option<Rect>,
    /// 名称输入框的真实 egui Id（TextEdit::id_source 在 Area 里会自动加盐）。
    pub name_input_id: Option<egui::Id>,
    pub name_input: Option<Rect>,
    pub confirm: Option<Rect>,
    pub cancel: Option<Rect>,
}

/// 行内重命名草稿。
#[derive(Debug, Clone, PartialEq)]
pub struct SavedRename {
    pub id: String,
    pub buf: String,
    /// 就地错误（重名/空名等），保留输入不清空。
    pub error: Option<String>,
    /// 下一帧把 egui 焦点给输入框。
    pub focus_pending: bool,
    /// 输入框曾经拿到过焦点；之后失焦且没按 Enter/Esc → 视为点了别处，取消重命名。
    pub had_focus: bool,
}

/// F-30 的 GUI 运行时状态（`LumenApp::saved_rt`）。`Default` = 未加载任何工程。
#[derive(Debug, Clone)]
pub struct SavedRuntime {
    pub store: Option<SavedStore>,
    /// 当前 `store` 对应的工程根（`None` = 没有工程打开）。
    pub root: Option<PathBuf>,
    /// 「收藏」节展开着没（默认展开）。
    pub favorites_open: bool,
    /// 「保存的搜索」节展开着没（默认展开）。
    pub searches_open: bool,
    /// 虚拟节点区内部滚动偏移。
    pub scroll: f32,
    /// 最近一次写操作的错误（持久显示在面板错误行 + 提示条，直到下一次成功操作）。
    pub error: Option<String>,
    /// 最近一次成功操作的说明（如「已取消收藏「开头」」「已删除保存的搜索「旧桥」」）。
    pub notice: Option<String>,
    /// 当前语言下的坏文件警告文本（`None` = 没警告）。
    pub warnings: Option<String>,
    /// 上一次提示过的警告文本：变了才再弹提示条（避免每帧重复）。
    pub last_warning: Option<String>,
    /// 正在工程搜索面板里展示的保存搜索 `(id, name)`；用户改动查询后清空。
    pub active_search: Option<(String, String)>,
    /// 行内重命名草稿。
    pub rename: Option<SavedRename>,
    /// 工程搜索面板里的「保存当前搜索」名称输入行开着没。
    pub save_prompt: bool,
    pub save_name: String,
    /// 保存搜索名称行的就地错误。
    pub save_error: Option<String>,
    /// 保存成功后的就地确认文字（如「已保存为「旧桥」」）。
    pub save_notice: Option<String>,
    /// 下一帧把焦点给名称输入框。
    pub save_focus_pending: bool,
    /// 本节侧栏虚拟节点的行热区（本帧绘制后有效）。
    pub hits: Vec<SavedHit>,
    /// 本节侧栏虚拟节点面板本帧的矩形（没画时为 `Rect::NOTHING`）。
    pub pane_rect: Rect,
    /// 警告行本帧的矩形。
    pub warning_rect: Option<Rect>,
    /// 错误行/说明行本帧的矩形。
    pub error_rect: Option<Rect>,
    pub notice_rect: Option<Rect>,
    /// 工程搜索面板「保存搜索」控件热区。
    pub search_ui: SavedSearchUiHits,
    /// 当前活动文档是否已收藏（`None` = 当前文档不在工程内或没有工程）。
    pub current_is_favorite: Option<bool>,
    /// 键盘焦点是否落在侧栏这两个虚拟节点上（是 → 编辑器让出键盘，沿用 SidebarRename 层）。
    pub sidebar_focus: bool,
    /// 行内重命名输入框的真实 egui Id（聚焦/交还焦点与用例都用它）。
    pub rename_edit_id: Option<egui::Id>,
}

impl Default for SavedRuntime {
    fn default() -> Self {
        Self {
            store: None,
            root: None,
            favorites_open: true,
            searches_open: true,
            scroll: 0.0,
            error: None,
            notice: None,
            warnings: None,
            last_warning: None,
            active_search: None,
            rename: None,
            save_prompt: false,
            save_name: String::new(),
            save_error: None,
            save_notice: None,
            save_focus_pending: false,
            hits: Vec::new(),
            pane_rect: Rect::NOTHING,
            warning_rect: None,
            error_rect: None,
            notice_rect: None,
            search_ui: SavedSearchUiHits::default(),
            current_is_favorite: None,
            sidebar_focus: false,
            rename_edit_id: None,
        }
    }
}

impl SavedRuntime {
    /// 工程根变化时重置所有与项目绑定的状态；展开/折叠偏好保留。
    fn reset_for_project(&mut self, root: Option<PathBuf>) {
        self.store = None;
        self.root = root;
        self.scroll = 0.0;
        self.error = None;
        self.notice = None;
        self.warnings = None;
        self.last_warning = None;
        self.active_search = None;
        self.rename = None;
        self.save_prompt = false;
        self.save_name.clear();
        self.save_error = None;
        self.save_notice = None;
        self.save_focus_pending = false;
        self.hits.clear();
        self.pane_rect = Rect::NOTHING;
        self.warning_rect = None;
        self.error_rect = None;
        self.notice_rect = None;
        self.search_ui = SavedSearchUiHits::default();
        self.current_is_favorite = None;
        self.sidebar_focus = false;
        self.rename_edit_id = None;
    }

    /// 侧栏某类行的热区（按绘制顺序第一个命中的）。
    pub fn hit(&self, kind: SavedHitKind, id: &str) -> Option<Rect> {
        self.hits.iter().find(|h| h.kind == kind && h.id == id).map(|h| h.rect)
    }

    /// 某类全部热区（按绘制顺序）。
    pub fn hits_of(&self, kind: SavedHitKind) -> Vec<&SavedHit> {
        self.hits.iter().filter(|h| h.kind == kind).collect()
    }
}

fn zh_of(app: &LumenApp) -> bool {
    app.lang == Lang::Zh
}

fn ellipsis(painter: &egui::Painter, text: &str, font: &egui::FontId, max_w: f32) -> String {
    if max_w <= 4.0 {
        return String::new();
    }
    if painter.layout_no_wrap(text.to_string(), font.clone(), theme::ink()).size().x <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let s = format!("{}…", chars[..mid].iter().collect::<String>());
        if painter.layout_no_wrap(s, font.clone(), theme::ink()).size().x <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    format!("{}…", chars[..lo].iter().collect::<String>())
}

// ============================================================ 状态同步 / 动作（LumenApp 方法）

impl LumenApp {
    /// 工程根变化时加载/切换/清空 `SavedStore`；每帧调用 `refresh()` 跟上外部改动。
    /// `ui()` 开头会调用；各动作方法自己也会先调一次（用例直接调 API 时也安全）。
    pub fn saved_ensure(&mut self) {
        let root = self.project.as_ref().map(|p| p.root().to_path_buf());
        let changed = self.saved_rt.root != root;
        if changed {
            let had_project = self.saved_rt.root.is_some();
            self.saved_rt.reset_for_project(root.clone());
            if let Some(r) = &root {
                self.saved_rt.store = Some(SavedStore::load(r));
            }
            // 离开/切换工程：上一个工程的查询、结果、活动保存搜索一律清掉，不带过去。
            // 首次从「没有工程」变成「有工程」不清：用例/启动可能已经预置了查询状态。
            if had_project || root.is_none() {
                self.project_results.clear();
                self.project_index = 0;
                self.project_truncated = false;
                self.project_error = None;
                self.project_files = 0;
                self.project_pending = None;
                self.project_searching = false;
                self.project_query.clear();
                self.project_regex = false;
                self.project_case = false;
                self.project_open = false;
            }
        }
        // 工程搜索面板关着时，「保存当前搜索」输入行不应该留在后台继续占焦点。
        if !self.project_open && self.saved_rt.save_prompt {
            self.saved_rt.save_prompt = false;
            self.saved_rt.save_error = None;
            self.saved_rt.save_focus_pending = false;
        }
        if self.saved_rt.root.is_some() {
            if let Some(store) = self.saved_rt.store.as_mut() {
                let _ = store.refresh();
            }
            self.saved_after_store_change();
        }
    }

    /// 把 store 当前的警告同步到运行时；出现新警告时弹一条不阻塞的提示条。
    fn saved_after_store_change(&mut self) {
        let zh = zh_of(self);
        let w = self.saved_rt.store.as_ref().and_then(|s| s.warnings_text(zh));
        if w != self.saved_rt.warnings {
            self.saved_rt.warnings = w.clone();
            if let Some(text) = w {
                if self.saved_rt.last_warning.as_deref() != Some(text.as_str()) {
                    let msg = if zh {
                        format!("保存的搜索/收藏数据有警告（已回退为空，磁盘原文件未改）：{text}")
                    } else {
                        format!("Saved searches/favorites warning (fell back to empty; disk file untouched): {text}")
                    };
                    self.toasts.push(crate::ui::toast::Toast::error(msg, self.ui_now));
                    self.saved_rt.last_warning = Some(text);
                }
            } else {
                self.saved_rt.last_warning = None;
            }
        }
    }

    /// 写操作失败：面板错误行 + 提示条都留痕，直到下一次成功操作。
    fn saved_fail(&mut self, msg: String) {
        self.saved_rt.error = Some(msg.clone());
        self.saved_rt.notice = None;
        self.toasts.push(crate::ui::toast::Toast::error(msg, self.ui_now));
    }

    /// 普通说明（悬空/已归档/取消收藏等）：面板说明行 + 信息提示条。
    fn saved_say(&mut self, msg: String) {
        self.saved_rt.notice = Some(msg.clone());
        self.saved_rt.error = None;
        self.toasts.push(crate::ui::toast::Toast::info(msg, self.ui_now));
    }

    /// 当前活动文档相对工程根的路径 + 它已收藏时的收藏 ID。
    /// 文档没有路径、不在工程里（或工程没打开）→ `None`。
    pub fn current_favorite_info(&self) -> Option<(String, Option<String>)> {
        let root = self.project.as_ref()?.root();
        let path = self.doc().path.as_ref()?;
        let rel = path.strip_prefix(root).ok()?;
        let rel = lumen_store::util::normalize_rel(&rel.to_string_lossy());
        if rel.is_empty() || rel.starts_with(".lumen/") || rel.starts_with(".git/") {
            return None;
        }
        let id = self.saved_rt.store.as_ref().and_then(|s| s.find_favorite_by_path(&rel).map(|f| f.id.clone()));
        Some((rel, id))
    }

    /// 当前文档一键收藏/取消收藏。返回操作后是否处于「已收藏」；失败返回 `false` 并留下可见错误。
    pub fn toggle_current_favorite(&mut self) -> bool {
        self.saved_ensure();
        let zh = zh_of(self);
        let Some((rel, existing)) = self.current_favorite_info() else {
            let msg = if zh {
                "当前文档不在工程里，无法收藏（先打开工程内的文档）".to_string()
            } else {
                "The current document is not inside the project; nothing to favorite".to_string()
            };
            self.saved_fail(msg);
            return false;
        };
        let Some(store) = self.saved_rt.store.as_mut() else {
            return false;
        };
        if let Some(id) = existing {
            match store.remove_favorite(&id) {
                Ok(doc) => {
                    let name = doc.display_name();
                    self.saved_rt.error = None;
                    let msg = if zh { format!("已取消收藏「{name}」") } else { format!("Removed \"{name}\" from favorites") };
                    self.saved_rt.notice = Some(msg.clone());
                    self.toasts.push(crate::ui::toast::Toast::info(msg, self.ui_now));
                    false
                }
                Err(e) => {
                    self.saved_fail(e.explain(zh));
                    false
                }
            }
        } else {
            match store.add_favorite(&rel, None) {
                Ok(add) => {
                    let created = add.created;
                    let name = add.favorite.display_name();
                    self.saved_rt.error = None;
                    let msg = if !created {
                        if zh { format!("「{name}」已经在收藏里了") } else { format!("\"{name}\" is already in favorites") }
                    } else if zh {
                        format!("已收藏当前文档「{name}」")
                    } else {
                        format!("Added \"{name}\" to favorites")
                    };
                    self.saved_rt.notice = Some(msg.clone());
                    self.toasts.push(crate::ui::toast::Toast::info(msg, self.ui_now));
                    true
                }
                Err(e) => {
                    self.saved_fail(e.explain(zh));
                    false
                }
            }
        }
    }

    /// 解析并打开一条收藏。悬空/已归档/失效时**不删除**条目，只在说明行与提示条里讲清楚。
    pub fn open_favorite(&mut self, id: &str) -> bool {
        self.saved_ensure();
        let zh = zh_of(self);
        let Some(resolved) = self.saved_rt.store.as_ref().and_then(|s| s.resolve_favorite(id)) else {
            let msg = if zh { format!("找不到收藏条目：{id}") } else { format!("No favorite with id {id}") };
            self.saved_fail(msg);
            return false;
        };
        match resolved.state.clone() {
            FavoriteState::Ok => {
                if let Some(abs) = resolved.abs_path {
                    self.saved_rt.error = None;
                    self.saved_rt.notice = None;
                    self.open_file_at(abs);
                    true
                } else {
                    false
                }
            }
            FavoriteState::Dangling => {
                let msg = if zh {
                    format!("收藏的文档不在工程里了：{}（条目保留，可取消收藏）", resolved.path)
                } else {
                    format!("The favorited document is missing: {} (kept; remove it manually)", resolved.path)
                };
                self.saved_say(msg);
                false
            }
            FavoriteState::Archived { archived_rel } => {
                let msg = if zh {
                    format!("收藏的文档「{}」已归档到 {archived_rel}，归档区不参与常规打开；还原后可照常打开", resolved.display_name)
                } else {
                    format!("\"{}\" is archived at {archived_rel}; restore it from the archive to open it again", resolved.display_name)
                };
                self.saved_say(msg);
                false
            }
            FavoriteState::Invalid { reason } => {
                let msg = if zh {
                    format!("收藏条目已失效：{reason}")
                } else {
                    format!("The favorite entry is invalid: {reason}")
                };
                self.saved_say(msg);
                false
            }
        }
    }

    /// 在现有工程搜索面板里执行一条保存的搜索。
    ///
    /// 把条件填回 `project_query / project_case`，打开现有面板，后台线程用
    /// `lumen_index::Index::search`（全词、单文件范围、大小写、结果上限都按保存的条件）
    /// 并把结果转成现有 `project_results`；普通键入查找仍走原来的 `project_search::search`。
    pub fn run_saved_search(&mut self, id: &str) -> bool {
        self.saved_ensure();
        let zh = zh_of(self);
        let Some(search) = self.saved_rt.store.as_ref().and_then(|s| s.get_search(id)).cloned() else {
            let msg = if zh { format!("找不到保存的搜索：{id}") } else { format!("No saved search with id {id}") };
            self.saved_fail(msg);
            return false;
        };
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else {
            let msg = if zh { "还没有打开工程，无法运行保存的搜索".to_string() } else { "No project is open".to_string() };
            self.saved_fail(msg);
            return false;
        };
        self.project_open = true;
        self.project_query = search.query.text.clone();
        self.project_regex = false;
        self.project_case = search.query.case_sensitive;
        self.project_results.clear();
        self.project_index = 0;
        self.project_truncated = false;
        self.project_error = None;
        self.project_files = 0;
        self.project_pending = None;
        self.project_searching = false;
        self.project_focus_pending = false;
        self.project_last_search = self.ui_now;
        self.saved_rt.active_search = Some((search.id.clone(), search.name.clone()));
        self.saved_rt.error = None;
        self.saved_rt.notice = None;
        let mut query = search.query.to_search_query();
        // GUI 结果列表沿用既有 2000 条上限（0=不限也按上限收口，避免一次塞进几十万行）。
        query.limit = if query.limit == 0 { MAX_RESULT_HITS } else { query.limit.min(MAX_RESULT_HITS) };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let out = run_saved_query(&root, &query);
            let _ = tx.send(out);
        });
        self.project_pending = Some(rx);
        self.project_searching = true;
        true
    }

    /// 在现有工程搜索面板里保存当前条件。成功返回 `(id, 名称)`；失败返回当前语言的错误文案。
    /// 只保存现有能力：字面量子串 + 大小写；正则模式 `. *` 不保存（返回明确错误）。
    pub fn save_project_search_as(&mut self, name: &str) -> Result<(String, String), String> {
        self.saved_ensure();
        let zh = zh_of(self);
        if self.project.is_none() {
            let msg = if zh { "还没有打开工程，无法保存搜索".to_string() } else { "No project is open; cannot save the search".to_string() };
            self.saved_rt.error = Some(msg.clone());
            return Err(msg);
        }
        if self.project_regex {
            let msg = if zh {
                "保存的搜索只支持字面量查找，请先关闭 .* 正则再保存".to_string()
            } else {
                "Saved searches store literal text only; turn off .* regex before saving".to_string()
            };
            self.saved_rt.error = Some(msg.clone());
            return Err(msg);
        }
        if self.project_query.trim().is_empty() {
            let msg = if zh { "搜索内容为空，没有可保存的条件".to_string() } else { "Nothing to save: the search is empty".to_string() };
            self.saved_rt.error = Some(msg.clone());
            return Err(msg);
        }
        let query = SavedQuery {
            text: self.project_query.clone(),
            case_sensitive: self.project_case,
            whole_word: false,
            scope: Scope::Project,
            limit: lumen_index::DEFAULT_LIMIT,
        };
        let Some(store) = self.saved_rt.store.as_mut() else {
            let msg = if zh { "保存的搜索存储尚未加载".to_string() } else { "Saved-search store is not loaded".to_string() };
            return Err(msg);
        };
        match store.add_search(name, &query) {
            Ok(s) => {
                self.saved_rt.error = None;
                Ok((s.id, s.name))
            }
            Err(e) => {
                let msg = e.explain(zh);
                self.saved_rt.error = Some(msg.clone());
                Err(msg)
            }
        }
    }

    /// 打开工程搜索面板里的「保存当前搜索」名称输入行（再点一次关掉）。不引入新浮层/新层。
    pub fn saved_toggle_save_prompt(&mut self) {
        if self.saved_rt.save_prompt {
            self.saved_rt.save_prompt = false;
            self.saved_rt.save_error = None;
            self.saved_rt.save_focus_pending = false;
        } else {
            self.saved_rt.save_prompt = true;
            self.saved_rt.save_name.clear();
            self.saved_rt.save_error = None;
            self.saved_rt.save_notice = None;
            self.saved_rt.save_focus_pending = true;
        }
    }

    /// 提交「保存当前搜索」名称行。成功：收起输入行、留下就地确认文字、左栏节点即时刷新。
    /// 失败（空名、重名、重复条件、正则模式…）：输入保留、就地显示原因并重新聚焦。
    pub fn saved_submit_save_prompt(&mut self) -> bool {
        let zh = zh_of(self);
        self.saved_rt.save_notice = None;
        let name = self.saved_rt.save_name.clone();
        match self.save_project_search_as(&name) {
            Ok((_id, saved_name)) => {
                self.saved_rt.save_prompt = false;
                self.saved_rt.save_error = None;
                self.saved_rt.save_name.clear();
                self.saved_rt.save_focus_pending = false;
                let msg = if zh { format!("已保存为「{saved_name}」") } else { format!("Saved as \"{saved_name}\"") };
                self.saved_rt.save_notice = Some(msg);
                true
            }
            Err(msg) => {
                self.saved_rt.save_error = Some(msg);
                self.saved_rt.save_focus_pending = true;
                false
            }
        }
    }

    /// 删除一条保存的搜索（即时落盘）。正在运行的/正在重命名的同一条一并清掉。
    pub fn delete_saved_search(&mut self, id: &str) -> bool {
        self.saved_ensure();
        let zh = zh_of(self);
        let Some(store) = self.saved_rt.store.as_mut() else {
            return false;
        };
        match store.remove_search(id) {
            Ok(removed) => {
                if self.saved_rt.active_search.as_ref().map(|(a, _)| a.as_str()) == Some(id) {
                    // 结果列表里还是当前查询的真实结果，不清空；只摘掉「已保存的搜索」标记。
                    self.saved_rt.active_search = None;
                }
                if self.saved_rt.rename.as_ref().map(|r| r.id.as_str()) == Some(id) {
                    self.saved_rt.rename = None;
                }
                self.saved_rt.error = None;
                let msg = if zh {
                    format!("已删除保存的搜索「{}」", removed.name)
                } else {
                    format!("Deleted saved search \"{}\"", removed.name)
                };
                self.saved_rt.notice = Some(msg.clone());
                self.toasts.push(crate::ui::toast::Toast::info(msg, self.ui_now));
                true
            }
            Err(e) => {
                let msg = e.explain(zh);
                self.saved_fail(msg);
                false
            }
        }
    }

    /// 重命名一条保存的搜索。成功返回规范化后的新名字；失败返回当前语言的错误（调用方就地显示）。
    pub fn rename_saved_search(&mut self, id: &str, new_name: &str) -> Result<String, String> {
        self.saved_ensure();
        let zh = zh_of(self);
        let Some(store) = self.saved_rt.store.as_mut() else {
            return Err(if zh { "保存的搜索存储尚未加载".into() } else { "Saved-search store is not loaded".into() });
        };
        match store.rename_search(id, new_name) {
            Ok(s) => {
                if self.saved_rt.active_search.as_ref().map(|(a, _)| a.as_str()) == Some(id) {
                    self.saved_rt.active_search = Some((id.to_string(), s.name.clone()));
                }
                self.saved_rt.error = None;
                Ok(s.name)
            }
            Err(e) => Err(e.explain(zh)),
        }
    }

    /// 开始行内重命名（点铅笔按钮时）：预填当前名称并请求焦点；清掉旧的就地错误。
    pub fn saved_begin_rename(&mut self, id: &str) {
        self.saved_ensure();
        let Some(s) = self.saved_rt.store.as_ref().and_then(|s| s.get_search(id)).cloned() else {
            return;
        };
        // 键盘归属：SidebarRename 层低于工程搜索层。若搜索面板开着，先收起它（连同保存名称输入行），
        // 否则键入会继续被工程搜索层接走，行内输入框收不到字。
        if self.project_open || self.saved_rt.save_prompt {
            self.project_open = false;
            self.saved_rt.save_prompt = false;
            self.saved_rt.save_error = None;
            self.saved_rt.save_focus_pending = false;
        }
        self.saved_rt.rename = Some(SavedRename {
            id: id.to_string(),
            buf: s.name,
            error: None,
            focus_pending: true,
            had_focus: false,
        });
        self.saved_rt.notice = None;
    }

    /// 提交行内重命名。成功收起输入行；失败保留输入并就地显示原因、重新聚焦。
    pub fn saved_commit_rename(&mut self) -> bool {
        let Some(rename) = self.saved_rt.rename.clone() else {
            return false;
        };
        match self.rename_saved_search(&rename.id, &rename.buf) {
            Ok(new_name) => {
                self.saved_rt.rename = None;
                self.saved_rt.notice = None;
                let zh = zh_of(self);
                let msg = if zh { format!("已重命名为「{new_name}」") } else { format!("Renamed to \"{new_name}\"") };
                self.saved_rt.notice = Some(msg);
                true
            }
            Err(msg) => {
                if let Some(r) = self.saved_rt.rename.as_mut() {
                    r.error = Some(msg.clone());
                    r.focus_pending = true;
                    r.had_focus = false;
                }
                self.saved_rt.error = Some(msg);
                false
            }
        }
    }

    /// 取消行内重命名（Esc / 失焦）。
    pub fn saved_cancel_rename(&mut self) {
        self.saved_rt.rename = None;
    }
}

// ============================================================ 执行保存的搜索（Index::search → 现有结果列表）

/// GUI 结果列表沿用既有上限（`ui::project_search::MAX_HITS`）。
pub const MAX_RESULT_HITS: usize = crate::ui::project_search::MAX_HITS;

/// 在 `root` 上用 `lumen_index::Index::search` 执行一条查询，并把命中转成现有工程搜索的
/// [`crate::ui::project_search::Hit`]（含文件内字节偏移，供 `project_open_hit` 精确跳转）。
pub fn run_saved_query(root: &Path, query: &SearchQuery) -> Result<crate::ui::project_search::Outcome, String> {
    let idx = lumen_index::Index::open(root).map_err(|e| e.to_string())?;
    let outcome = idx.search(query).map_err(|e| e.to_string())?;
    Ok(outcome_to_project_hits(root, &outcome))
}

/// `SearchOutcome` → 现有结果列表的 `Outcome`。每个命中文件读一次，算出每一处命中的精确字节偏移。
///
/// 现有工程搜索（`project_search::search`）是**一处命中一条 Hit**；这里同样把 `SearchHit.ranges`
/// 里的每处命中各转一条（同一行的多处命中各是一条，`offset`/`len`/`col` 都是该处自己的），
/// 两套后端在结果列表里的计数与分组口径一致。`SearchHit.col` 指向该行第一处命中。
pub fn outcome_to_project_hits(root: &Path, outcome: &SearchOutcome) -> crate::ui::project_search::Outcome {
    use crate::ui::project_search::{Hit, Outcome, MAX_FILE_BYTES, MAX_HITS};
    let mut out = Outcome::default();
    out.files = if outcome.docs_scanned > 0 { outcome.docs_scanned } else { outcome.total_docs };
    let mut cache: std::collections::HashMap<String, Option<(String, Vec<usize>)>> = std::collections::HashMap::new();
    'hits: for h in &outcome.hits {
        let rel = h.path.replace('\\', "/");
        let entry = cache.entry(rel.clone()).or_insert_with(|| {
            let abs = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
            let (text, _) = lumen_index::scan::read_text(&abs, MAX_FILE_BYTES)?;
            let mut line_starts = vec![0usize];
            for (i, b) in text.bytes().enumerate() {
                if b == b'\n' {
                    line_starts.push(i + 1);
                }
            }
            Some((text, line_starts))
        });
        let Some((text, line_starts)) = entry.as_ref() else {
            continue; // 命中之后文件被删/读不出 → 放弃这一条，不挡其余结果
        };
        let Some(line_idx) = h.line.checked_sub(1) else { continue };
        let Some(&ls) = line_starts.get(line_idx) else { continue };
        let le = text[ls..].find('\n').map(|i| ls + i).unwrap_or(text.len());
        let line_text = &text[ls..le];
        let col0 = h.col.saturating_sub(1);
        let byte_in = line_text.char_indices().nth(col0).map(|(i, _)| i).unwrap_or(line_text.len());
        let first_offset = ls + byte_in;
        let abs = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        if h.ranges.is_empty() {
            if out.hits.len() >= MAX_HITS {
                out.truncated = true;
                break 'hits;
            }
            out.hits.push(Hit { path: abs, rel: rel.clone(), line: h.line, col: h.col, offset: first_offset, len: 0, preview: h.preview.clone() });
            continue;
        }
        // preview 可能去掉了行首空白/开了窗口，ranges 相对 preview；以第一处命中的文件偏移反推 preview 起点。
        let base = first_offset.saturating_sub(h.ranges[0].start);
        for r in &h.ranges {
            if r.is_empty() {
                continue;
            }
            let off = base.saturating_add(r.start);
            if off < ls || off + r.len() > le {
                continue; // 防卫：不把越界的偏移交给跳转
            }
            if out.hits.len() >= MAX_HITS {
                out.truncated = true;
                break 'hits;
            }
            let col = text[ls..off].chars().count() + 1;
            out.hits.push(Hit { path: abs.clone(), rel: rel.clone(), line: h.line, col, offset: off, len: r.len(), preview: h.preview.clone() });
        }
    }
    out.hits.sort_by(|a, b| a.rel.cmp(&b.rel).then(a.offset.cmp(&b.offset)));
    out.truncated = out.truncated || outcome.truncated;
    if out.files == 0 && !out.hits.is_empty() {
        let mut rels: Vec<&str> = out.hits.iter().map(|h| h.rel.as_str()).collect();
        rels.sort();
        rels.dedup();
        out.files = rels.len();
    }
    out
}
// ============================================================ 工程搜索面板：保存当前搜索的输入行

/// 在工程搜索面板（现有浮层）里画「保存搜索」名称输入行。返回 `(enter_consumed, esc_consumed)`：
/// 输入行开着时 Enter 提交、Esc 只收输入行而不关面板；IME 组合期间两者都不动作。
pub fn draw_save_prompt_row(
    ui: &mut egui::Ui,
    app: &mut LumenApp,
    zh: bool,
    enter_early: bool,
    esc_early: bool,
) -> (bool, bool) {
    if !app.saved_rt.save_prompt {
        return (false, false);
    }
    let composing = !app.ime_preedit.is_empty();
    let mut submit = false;
    let mut cancel = false;
    let mut edit_id: Option<egui::Id> = None;
    ui.horizontal(|ui| {
        let avail = ui.available_width();
        let edit = ui.add(
            egui::TextEdit::singleline(&mut app.saved_rt.save_name)
                .id_source("f30_save_search_name")
                .hint_text(if zh { "给这个搜索起个名字（Enter 保存，Esc 取消）" } else { "Name this search (Enter saves, Esc cancels)" })
                .desired_width((avail - 130.0).max(120.0)),
        );
        a11y::name_input(ui.ctx(), edit.id, if zh { "保存搜索的名称" } else { "Name for the saved search" });
        edit_id = Some(edit.id);
        app.saved_rt.search_ui.name_input = Some(edit.rect);
        app.saved_rt.search_ui.name_input_id = Some(edit.id);
        if app.saved_rt.save_focus_pending {
            edit.request_focus();
            app.saved_rt.save_focus_pending = false;
        }
        let save = ui.add(egui::Button::new(if zh { "保存" } else { "Save" }).small());
        app.saved_rt.search_ui.confirm = Some(save.rect);
        if save.clicked() || (save.has_focus() && ui.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Space))) {
            submit = true;
        }
        let no = ui.add(egui::Button::new(if zh { "取消" } else { "Cancel" }).small());
        app.saved_rt.search_ui.cancel = Some(no.rect);
        if no.clicked() || (no.has_focus() && ui.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Space))) {
            cancel = true;
        }
    });
    let mut enter_consumed = false;
    let mut esc_consumed = false;
    if !composing {
        if enter_early {
            enter_consumed = true;
            submit = true;
        }
        if esc_early {
            esc_consumed = true;
            cancel = true;
        }
    }
    if submit {
        // 提交失败时内部会保留输入、就地给错并请求重新聚焦。
        let ok = app.saved_submit_save_prompt();
        if ok {
            if let Some(id) = edit_id {
                ui.ctx().memory_mut(|m| m.surrender_focus(id));
            }
        }
    } else if cancel {
        app.saved_rt.save_prompt = false;
        app.saved_rt.save_error = None;
        app.saved_rt.save_focus_pending = false;
        if let Some(id) = edit_id {
            ui.ctx().memory_mut(|m| m.surrender_focus(id));
        }
    }
    (enter_consumed, esc_consumed)
}

/// 工程搜索面板里的就地反馈：输入行开着时显示错误；收起后显示一次保存成功说明。
pub fn draw_save_feedback(ui: &mut egui::Ui, app: &LumenApp, _zh: bool) {
    if app.saved_rt.save_prompt {
        if let Some(err) = &app.saved_rt.save_error {
            ui.add_space(2.0);
            ui.label(egui::RichText::new(err).size(11.5).color(theme::danger_soft()));
        }
    } else if let Some(note) = &app.saved_rt.save_notice {
        ui.add_space(1.0);
        ui.label(egui::RichText::new(note).size(11.0).color(theme::ink_faint()));
    }
}

// ============================================================ 左栏虚拟节点：高度与绘制

/// 虚拟节点区的完整内容高度（不含视口裁剪）。
pub fn sidebar_content_height(app: &LumenApp) -> f32 {
    let Some(store) = app.saved_rt.store.as_ref() else {
        return 0.0;
    };
    let rt = &app.saved_rt;
    let mut h = 4.0;
    if rt.warnings.is_some() {
        h += SAVED_NOTE_H;
    }
    h += SAVED_HEADER_H;
    if rt.favorites_open {
        if store.favorites().is_empty() {
            h += SAVED_NOTE_H;
        } else {
            h += store.favorites().len() as f32 * SAVED_ROW_H;
        }
    }
    h += SAVED_HEADER_H;
    if rt.searches_open {
        if store.searches().is_empty() {
            h += SAVED_NOTE_H;
        } else {
            for s in store.list_searches(SavedSort::Created) {
                if rt.rename.as_ref().map(|r| r.id.as_str()) == Some(s.id.as_str()) {
                    h += SAVED_EDIT_H;
                    if rt.rename.as_ref().and_then(|r| r.error.as_ref()).is_some() {
                        h += 18.0;
                    }
                } else {
                    h += SAVED_ROW_H;
                }
            }
        }
    }
    if rt.error.is_some() || rt.notice.is_some() {
        h += SAVED_NOTE_H;
    }
    h + 4.0
}

/// 侧栏里留给虚拟节点区的高度（未显示 → 0）。最多占列表可用高度的 48%，上限 300。
pub fn sidebar_visible_height(app: &LumenApp, avail_h: f32) -> f32 {
    if app.project.is_none()
        || app.sidebar.mode() != crate::sidebar::Mode::Binder
        || app.saved_rt.store.is_none()
        || avail_h < 80.0
    {
        return 0.0;
    }
    let max_h = (avail_h * 0.48).clamp(96.0, 300.0);
    sidebar_content_height(app).min(max_h)
}

/// 虚拟节点区这一帧没画（非工程模式 / 侧栏收起 / 文件与目录模式）：清掉热区与键盘归属，
/// 不让侧栏残留焦点把编辑器一直挡住。
pub fn sidebar_hidden(app: &mut LumenApp) {
    app.saved_rt.hits.clear();
    app.saved_rt.pane_rect = Rect::NOTHING;
    app.saved_rt.warning_rect = None;
    app.saved_rt.error_rect = None;
    app.saved_rt.notice_rect = None;
    app.saved_rt.current_is_favorite = None;
    app.saved_rt.sidebar_focus = false;
    if app.saved_rt.rename.is_some() {
        app.saved_rt.rename = None;
    }
}

fn row_activate(resp: &egui::Response, activate_key: bool) -> bool {
    resp.clicked() || (resp.has_focus() && activate_key)
}

fn hand(ui: &egui::Ui, resp: &egui::Response) {
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

fn paint_focus_ring(painter: &egui::Painter, rect: Rect, resp: &egui::Response) {
    if resp.has_focus() {
        painter.rect_stroke(rect, egui::Rounding::same(theme::RADIUS_SMALL), egui::Stroke::new(1.0_f32, theme::accent()));
    }
}

fn paint_search_glyph(painter: &egui::Painter, cx: f32, cy: f32, color: egui::Color32) {
    painter.circle_stroke(egui::pos2(cx - 1.0, cy - 1.0), 3.2, egui::Stroke::new(1.2_f32, color));
    painter.line_segment([egui::pos2(cx + 1.4, cy + 1.4), egui::pos2(cx + 4.2, cy + 4.2)], egui::Stroke::new(1.4_f32, color));
}

/// 画侧栏底部的「收藏」「保存的搜索」两个虚拟节点（只在工程 Binder 模式调用）。
/// 调用方（`sidebar::draw`）已经把 `rect` 从普通列表区域里扣出来；这里自绘、自管滚动与键盘焦点。
pub fn draw_sidebar(ui: &mut egui::Ui, rect: Rect, app: &mut LumenApp) {
    let zh = zh_of(app);
    // 本帧键盘是否交给了侧栏层（SidebarRename）：若是、且本帧内该层结束（重命名提交/取消、一次性按钮交还焦点），
    // 编辑器在侧栏之后绘制，必须把已经交付过的键盘事件清掉，否则同一帧的回车/空格会漏进正文。
    let owned_at_start = app.key_owner() == KeyOwner::Layer(ModalLayer::SidebarRename);
    app.saved_rt.pane_rect = rect;
    app.saved_rt.hits.clear();
    app.saved_rt.warning_rect = None;
    app.saved_rt.error_rect = None;
    app.saved_rt.notice_rect = None;
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, egui::Rounding::ZERO, theme::sidebar());
    painter.line_segment(
        [egui::pos2(rect.left() + 10.0, rect.top() + 0.5), egui::pos2(rect.right() - 10.0, rect.top() + 0.5)],
        egui::Stroke::new(1.0_f32, theme::line_soft()),
    );

    // 当前文档收藏态（供标题行的星标按钮与用例读取）
    let cur_info = app.current_favorite_info();
    let cur_fav_id = cur_info.as_ref().and_then(|(_, id)| id.clone());
    app.saved_rt.current_is_favorite = cur_info.as_ref().map(|(_, id)| id.is_some());
    let cur_rel = cur_info.as_ref().map(|(rel, _)| rel.clone());

    let (enter_early, esc_early, space_early) = ui.input(|i| {
        (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape), i.key_pressed(Key::Space))
    });
    let composing = !app.ime_preedit.is_empty();

    let Some(store) = app.saved_rt.store.as_ref() else {
        return;
    };
    let favs: Vec<FavoriteResolved> = store.resolve_favorites();
    let searches: Vec<SavedSearch> = store.list_searches(SavedSort::Created).into_iter().cloned().collect();
    let warnings = app.saved_rt.warnings.clone().filter(|w| !w.is_empty());
    let total_h = sidebar_content_height(app);
    let max_scroll = (total_h - rect.height()).max(0.0);
    if ui.rect_contains_pointer(rect) {
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        if dy.abs() > 0.5 {
            app.saved_rt.scroll = (app.saved_rt.scroll - dy).clamp(0.0, max_scroll);
        }
    }
    let scroll = app.saved_rt.scroll.clamp(0.0, max_scroll);
    app.saved_rt.scroll = scroll;

    let mut y = rect.top() + 4.0 - scroll;
    let inner_left = rect.left() + 6.0;
    // 右缘 44px 让给侧栏悬浮把手与拖拽条（Tooltip 层会盖住最右 43px 的点击）。
    let inner_right = rect.right() - 44.0;
    let inner_w = (inner_right - inner_left).max(0.0);
    let mut actions: Vec<SavedAction> = Vec::new();
    let mut focus_ids: Vec<egui::Id> = Vec::new();

    // ---- 坏文件警告行：忠实显示，不阻塞 ----
    if let Some(w) = warnings {
        let rr = Rect::from_min_size(egui::pos2(inner_left, y), Vec2::new(inner_w, SAVED_NOTE_H));
        if rr.top() >= rect.top() - 0.5 && rr.bottom() <= rect.bottom() + 0.5 {
            let id = egui::Id::new("f30_saved_warning");
            let name = if zh { format!("保存数据警告：{w}") } else { format!("Saved data warning: {w}") };
            let resp = a11y::interact_with(ui, rr, id, Sense::hover(), Role::Label, name, |_| {});
            let resp = resp.on_hover_text(w.clone());
            let _ = resp;
            let f = egui::FontId::new(11.0, egui::FontFamily::Proportional);
            painter.text(egui::pos2(rr.left() + 4.0, rr.center().y), Align2::LEFT_CENTER, "!", f.clone(), theme::danger_soft());
            let txt = ellipsis(&painter, w.lines().next().unwrap_or(""), &f, rr.width() - 22.0);
            painter.text(egui::pos2(rr.left() + 16.0, rr.center().y), Align2::LEFT_CENTER, txt, f, theme::danger_soft());
            app.saved_rt.warning_rect = Some(rr);
        }
        y += SAVED_NOTE_H;
    }

    let activate_key = !composing && (enter_early || space_early);

    // ---- 收藏：节标题 + 当前文档收藏开关 ----
    {
        let open = app.saved_rt.favorites_open;
        let count = favs.len();
        let header = Rect::from_min_size(egui::pos2(inner_left, y), Vec2::new(inner_w, SAVED_HEADER_H - 2.0));
        if header.top() >= rect.top() - 0.5 && header.bottom() <= rect.bottom() + 0.5 && inner_w > 20.0 {
            let toggle_w = if cur_rel.is_some() { 28.0 } else { 0.0 };
            let click_rect = Rect::from_min_max(header.min, egui::pos2((header.right() - toggle_w).max(header.left() + 1.0), header.bottom()));
            let id = egui::Id::new("f30_saved_fav_header");
            let name = if zh {
                format!("收藏，{count} 项，{}", if open { "已展开" } else { "已折叠" })
            } else {
                format!("Favorites, {count} item(s), {}", if open { "expanded" } else { "collapsed" })
            };
            let resp = a11y::interact_with(ui, click_rect, id, Sense::click(), Role::Button, name, |b| {
                b.set_expanded(open);
            });
            if resp.hovered() {
                crate::ui::glass::row_bg(&painter, click_rect, theme::hover());
            }
            paint_focus_ring(&painter, click_rect, &resp);
            hand(ui, &resp);
            let resp = resp.on_hover_text(if zh { "收藏的文档（点击折叠/展开）" } else { "Favorite documents (click to expand/collapse)" });
            let cy = header.center().y;
            painter.text(
                egui::pos2(click_rect.left() + 9.0, cy),
                Align2::LEFT_CENTER,
                if open { "▾" } else { "▸" },
                egui::FontId::new(11.0, egui::FontFamily::Proportional),
                theme::ink_faint(),
            );
            let title = if zh { "收藏" } else { "Favorites" };
            let title_font = egui::FontId::new(12.5, egui::FontFamily::Proportional);
            painter.text(egui::pos2(click_rect.left() + 23.0, cy), Align2::LEFT_CENTER, title, title_font.clone(), theme::ink_dim());
            let tw = painter.layout_no_wrap(title.to_string(), title_font, theme::ink()).size().x;
            let count_x = click_rect.left() + 23.0 + tw + 6.0;
            if count_x + 20.0 < click_rect.right() {
                painter.text(
                    egui::pos2(count_x, cy),
                    Align2::LEFT_CENTER,
                    count.to_string(),
                    egui::FontId::new(10.5, egui::FontFamily::Proportional),
                    theme::ink_faint(),
                );
            }
            app.saved_rt.hits.push(SavedHit { kind: SavedHitKind::FavHeader, id: String::new(), rect: click_rect });
            focus_ids.push(id);
            if row_activate(&resp, activate_key) {
                actions.push(SavedAction::ToggleFavoritesOpen);
            }

            // 当前文档一键收藏 / 取消收藏
            if let Some(rel) = &cur_rel {
                let on = cur_fav_id.is_some();
                let btn = Rect::from_center_size(egui::pos2(header.right() - 13.0, cy), Vec2::new(24.0, SAVED_HEADER_H - 6.0));
                let bid = egui::Id::new("f30_saved_toggle_current");
                let bname = if on {
                    if zh { "取消收藏当前文档".to_string() } else { "Remove current document from favorites".to_string() }
                } else if zh {
                    "收藏当前文档".to_string()
                } else {
                    "Favorite current document".to_string()
                };
                let br = a11y::interact_with(ui, btn, bid, Sense::click(), Role::Button, bname.clone(), |b| {
                    b.set_toggled(if on { Toggled::True } else { Toggled::False });
                });
                if br.hovered() {
                    painter.rect_filled(btn.shrink(2.0), egui::Rounding::same(theme::RADIUS_SMALL), theme::hover());
                }
                paint_focus_ring(&painter, btn.shrink(1.0), &br);
                hand(ui, &br);
                let br = br.on_hover_text(if on {
                    if zh { "取消收藏当前文档" } else { "Remove current document from favorites" }
                } else if zh {
                    "收藏当前文档（加入左栏「收藏」）"
                } else {
                    "Favorite current document (adds it under Favorites)"
                });
                painter.text(
                    btn.center(),
                    Align2::CENTER_CENTER,
                    if on { "★" } else { "☆" },
                    egui::FontId::new(14.0, egui::FontFamily::Proportional),
                    if on { theme::accent() } else if br.hovered() { theme::ink() } else { theme::ink_dim() },
                );
                let rel_id = rel.clone();
                app.saved_rt.hits.push(SavedHit { kind: SavedHitKind::FavToggleCurrent, id: rel_id.clone(), rect: btn });
                focus_ids.push(bid);
                if row_activate(&br, activate_key) {
                    actions.push(SavedAction::ToggleCurrent);
                }
            }
        }
        y += SAVED_HEADER_H;
        if open {
            if favs.is_empty() {
                let rr = Rect::from_min_size(egui::pos2(inner_left, y), Vec2::new(inner_w, SAVED_NOTE_H));
                if rr.top() >= rect.top() - 0.5 && rr.bottom() <= rect.bottom() + 0.5 {
                    let msg = if zh { "还没有收藏的文档（点上方 ☆ 收藏当前文档）" } else { "No favorite documents yet (use the star above)" };
                    let f = egui::FontId::new(11.0, egui::FontFamily::Proportional);
                    let txt = ellipsis(&painter, msg, &f, rr.width() - 28.0);
                    painter.text(egui::pos2(rr.left() + 23.0, rr.center().y), Align2::LEFT_CENTER, txt, f, theme::ink_faint());
                }
                y += SAVED_NOTE_H;
            } else {
                for fav in &favs {
                    let rr = Rect::from_min_size(egui::pos2(inner_left, y + 1.0), Vec2::new(inner_w, SAVED_ROW_H - 2.0));
                    if rr.top() >= rect.top() - 0.5 && rr.bottom() <= rect.bottom() + 0.5 && inner_w > 30.0 {
                        let btn_w = 22.0_f32.min(inner_w * 0.25);
                        let item_rect = Rect::from_min_max(rr.min, egui::pos2((rr.right() - btn_w).max(rr.left() + 1.0), rr.bottom()));
                        let btn_rect = Rect::from_min_max(egui::pos2((rr.right() - btn_w).max(rr.left()), rr.top()), rr.max);
                        let (icon, icon_color, state_txt, state_color, a11y_state) = match &fav.state {
                            FavoriteState::Ok => ("★", theme::accent(), String::new(), theme::ink_faint(), if zh { "可打开".to_string() } else { "available".to_string() }),
                            FavoriteState::Dangling => (
                                "?",
                                theme::danger_soft(),
                                if zh { "缺失" } else { "missing" }.to_string(),
                                theme::danger_soft(),
                                if zh { "文档缺失，不可打开".to_string() } else { "missing, cannot open".to_string() },
                            ),
                            FavoriteState::Archived { .. } => (
                                "▣",
                                theme::ink_dim(),
                                if zh { "已归档" } else { "archived" }.to_string(),
                                theme::ink_dim(),
                                if zh { "已归档，不可直接打开".to_string() } else { "archived, cannot open directly".to_string() },
                            ),
                            FavoriteState::Invalid { .. } => (
                                "!",
                                theme::danger_soft(),
                                if zh { "失效" } else { "invalid" }.to_string(),
                                theme::danger_soft(),
                                if zh { "路径失效".to_string() } else { "invalid path".to_string() },
                            ),
                        };
                        let cy = rr.center().y;
                        let name = if zh {
                            format!("收藏：{}，{}", fav.display_name, a11y_state)
                        } else {
                            format!("Favorite: {}, {}", fav.display_name, a11y_state)
                        };
                        let id = egui::Id::new(("f30_saved_fav", fav.id.as_str()));
                        let resp = a11y::interact_with(ui, item_rect, id, Sense::click(), Role::ListItem, name, |_| {});
                        if resp.hovered() {
                            crate::ui::glass::row_bg(&painter, item_rect, theme::hover());
                        }
                        paint_focus_ring(&painter, item_rect, &resp);
                        hand(ui, &resp);
                        let tip = match &fav.state {
                            FavoriteState::Ok => format!("{}", fav.path),
                            FavoriteState::Dangling => {
                                if zh { format!("{}（文档不在工程里了，条目保留）", fav.path) } else { format!("{} (missing; entry kept)", fav.path) }
                            }
                            FavoriteState::Archived { archived_rel } => {
                                if zh { format!("{}（已归档到 {archived_rel}）", fav.path) } else { format!("{} (archived at {archived_rel})", fav.path) }
                            }
                            FavoriteState::Invalid { reason } => format!("{}（{reason}）", fav.path),
                        };
                        let resp = resp.on_hover_text(tip);
                        painter.text(egui::pos2(item_rect.left() + 10.0, cy), Align2::LEFT_CENTER, icon, egui::FontId::new(12.0, egui::FontFamily::Proportional), icon_color);
                        let state_font = egui::FontId::new(10.5, egui::FontFamily::Proportional);
                        let state_w = if state_txt.is_empty() {
                            0.0
                        } else {
                            painter.layout_no_wrap(state_txt.clone(), state_font.clone(), theme::ink()).size().x + 8.0
                        };
                        let text_left = item_rect.left() + 25.0;
                        let max_w = (item_rect.right() - state_w - 6.0 - text_left).max(0.0);
                        let title_font = egui::FontId::new(13.0, egui::FontFamily::Proportional);
                        let shown = ellipsis(&painter, &fav.display_name, &title_font, max_w);
                        painter.text(
                            egui::pos2(text_left, cy),
                            Align2::LEFT_CENTER,
                            shown,
                            title_font,
                            if fav.state == FavoriteState::Ok { theme::ink() } else { theme::ink_dim() },
                        );
                        if !state_txt.is_empty() {
                            painter.text(
                                egui::pos2(item_rect.right() - 4.0, cy),
                                Align2::RIGHT_CENTER,
                                state_txt,
                                state_font,
                                state_color,
                            );
                        }
                        app.saved_rt.hits.push(SavedHit { kind: SavedHitKind::Favorite, id: fav.id.clone(), rect: item_rect });
                        if row_activate(&resp, activate_key) {
                            actions.push(SavedAction::OpenFavorite(fav.id.clone()));
                        }

                        // 行尾「取消收藏」
                        let rid = egui::Id::new(("f30_saved_fav_remove", fav.id.as_str()));
                        let rname = if zh { format!("取消收藏「{}」", fav.display_name) } else { format!("Remove favorite \"{}\"", fav.display_name) };
                        let rbtn = a11y::interact_with(ui, btn_rect, rid, Sense::click(), Role::Button, rname.clone(), |_| {});
                        if rbtn.hovered() {
                            painter.rect_filled(btn_rect.shrink(2.0), egui::Rounding::same(theme::RADIUS_SMALL), theme::hover());
                        }
                        paint_focus_ring(&painter, btn_rect.shrink(1.0), &rbtn);
                        hand(ui, &rbtn);
                        let rbtn = rbtn.on_hover_text(rname);
                        painter.text(
                            btn_rect.center(),
                            Align2::CENTER_CENTER,
                            "×",
                            egui::FontId::new(13.0, egui::FontFamily::Proportional),
                            if rbtn.hovered() { theme::ink() } else { theme::ink_faint() },
                        );
                        app.saved_rt.hits.push(SavedHit { kind: SavedHitKind::FavRemove, id: fav.id.clone(), rect: btn_rect });
                        focus_ids.push(rid);
                        if row_activate(&rbtn, activate_key) {
                            actions.push(SavedAction::RemoveFavorite(fav.id.clone()));
                        }
                    }
                    y += SAVED_ROW_H;
                }
            }
        }
    }

    // ---- 保存的搜索：节标题 + 条目（运行 / 行内重命名 / 删除） ----
    {
        let open = app.saved_rt.searches_open;
        let count = searches.len();
        let active_id = app.saved_rt.active_search.as_ref().map(|(id, _)| id.clone());
        let header = Rect::from_min_size(egui::pos2(inner_left, y), Vec2::new(inner_w, SAVED_HEADER_H - 2.0));
        if header.top() >= rect.top() - 0.5 && header.bottom() <= rect.bottom() + 0.5 && inner_w > 20.0 {
            let id = egui::Id::new("f30_saved_search_header");
            let name = if zh {
                format!("保存的搜索，{count} 项，{}", if open { "已展开" } else { "已折叠" })
            } else {
                format!("Saved searches, {count} item(s), {}", if open { "expanded" } else { "collapsed" })
            };
            let resp = a11y::interact_with(ui, header, id, Sense::click(), Role::Button, name, |b| {
                b.set_expanded(open);
            });
            if resp.hovered() {
                crate::ui::glass::row_bg(&painter, header, theme::hover());
            }
            paint_focus_ring(&painter, header, &resp);
            hand(ui, &resp);
            let resp = resp.on_hover_text(if zh { "保存的搜索（点击折叠/展开）" } else { "Saved searches (click to expand/collapse)" });
            let cy = header.center().y;
            painter.text(
                egui::pos2(header.left() + 9.0, cy),
                Align2::LEFT_CENTER,
                if open { "▾" } else { "▸" },
                egui::FontId::new(11.0, egui::FontFamily::Proportional),
                theme::ink_faint(),
            );
            let title = if zh { "保存的搜索" } else { "Saved searches" };
            let title_font = egui::FontId::new(12.5, egui::FontFamily::Proportional);
            painter.text(egui::pos2(header.left() + 23.0, cy), Align2::LEFT_CENTER, title, title_font.clone(), theme::ink_dim());
            let tw = painter.layout_no_wrap(title.to_string(), title_font, theme::ink()).size().x;
            let count_x = header.left() + 23.0 + tw + 6.0;
            if count_x + 20.0 < header.right() {
                painter.text(
                    egui::pos2(count_x, cy),
                    Align2::LEFT_CENTER,
                    count.to_string(),
                    egui::FontId::new(10.5, egui::FontFamily::Proportional),
                    theme::ink_faint(),
                );
            }
            app.saved_rt.hits.push(SavedHit { kind: SavedHitKind::SearchHeader, id: String::new(), rect: header });
            focus_ids.push(id);
            if row_activate(&resp, activate_key) {
                actions.push(SavedAction::ToggleSearchesOpen);
            }
        }
        y += SAVED_HEADER_H;
        if open {
            if searches.is_empty() {
                let rr = Rect::from_min_size(egui::pos2(inner_left, y), Vec2::new(inner_w, SAVED_NOTE_H));
                if rr.top() >= rect.top() - 0.5 && rr.bottom() <= rect.bottom() + 0.5 {
                    let msg = if zh { "还没有保存的搜索（在工程搜索里点「保存搜索」）" } else { "No saved searches yet (use Save search in project search)" };
                    let f = egui::FontId::new(11.0, egui::FontFamily::Proportional);
                    let txt = ellipsis(&painter, msg, &f, rr.width() - 28.0);
                    painter.text(egui::pos2(rr.left() + 23.0, rr.center().y), Align2::LEFT_CENTER, txt, f, theme::ink_faint());
                }
                y += SAVED_NOTE_H;
            } else {
                let renaming_id = app.saved_rt.rename.as_ref().map(|r| r.id.clone());
                let mut rename_seen = false;
                for s in &searches {
                    if renaming_id.as_deref() == Some(s.id.as_str()) {
                        rename_seen = true;
                        let rr = Rect::from_min_size(egui::pos2(inner_left, y + 1.0), Vec2::new(inner_w, SAVED_EDIT_H - 2.0));
                        if rr.top() >= rect.top() - 0.5 && rr.bottom() <= rect.bottom() + 0.5 && inner_w > 30.0 {
                            if let Some(mut rn) = app.saved_rt.rename.clone() {
                                let was_focused = rn.had_focus;
                                let pool = rr.shrink2(Vec2::new(4.0, 2.0));
                                let focused_now = app
                                    .saved_rt
                                    .rename_edit_id
                                    .map(|id| ui.memory(|m| m.has_focus(id)))
                                    .unwrap_or(false);
                                let fill = if focused_now { theme::accent_wash() } else { theme::surface_2() };
                                painter.rect_filled(pool, egui::Rounding::same(theme::RADIUS_SMALL), fill);
                                let edit_name = if zh { format!("重命名保存的搜索：{}", s.name) } else { format!("Rename saved search: {}", s.name) };
                                let edit = ui.put(
                                    pool.shrink2(Vec2::new(8.0, 3.0)),
                                    egui::TextEdit::singleline(&mut rn.buf)
                                        .id_source("f30_saved_rename_edit")
                                        .frame(false)
                                        .margin(egui::Margin::same(0.0))
                                        .desired_width(f32::INFINITY)
                                        .font(egui::FontId::new(13.0, egui::FontFamily::Proportional))
                                        .text_color(theme::ink()),
                                );
                                let edit_id = edit.id;
                                app.saved_rt.rename_edit_id = Some(edit_id);
                                a11y::name_input(ui.ctx(), edit_id, edit_name);
                                if rn.focus_pending {
                                    edit.request_focus();
                                    rn.focus_pending = false;
                                }
                                let edit_focus = edit.has_focus();
                                rn.had_focus = rn.had_focus || edit_focus;
                                app.saved_rt.rename = Some(rn.clone());
                                if enter_early && !composing {
                                    app.saved_commit_rename();
                                    ui.ctx().memory_mut(|m| m.surrender_focus(edit_id));
                                } else if esc_early && !composing {
                                    app.saved_cancel_rename();
                                    ui.ctx().memory_mut(|m| m.surrender_focus(edit_id));
                                } else if was_focused && !edit_focus && !rn.focus_pending {
                                    // 输入框失焦且没按 Enter/Esc → 点了别处，取消（避免键盘一直被 SidebarRename 层扣住）
                                    app.saved_cancel_rename();
                                }
                                if let Some(err) = app.saved_rt.rename.as_ref().and_then(|r| r.error.clone()) {
                                    let er = Rect::from_min_size(egui::pos2(inner_left + 6.0, y + SAVED_EDIT_H), Vec2::new(inner_w - 8.0, 18.0));
                                    if er.bottom() <= rect.bottom() + 0.5 {
                                        let f = egui::FontId::new(11.0, egui::FontFamily::Proportional);
                                        let txt = ellipsis(&painter, &err, &f, er.width());
                                        painter.text(egui::pos2(er.left(), er.center().y), Align2::LEFT_CENTER, txt, f, theme::danger_soft());
                                    }
                                    y += 18.0;
                                }
                            }
                        }
                        y += SAVED_EDIT_H;
                        if app.saved_rt.rename.as_ref().and_then(|r| r.error.as_ref()).is_some() && rr.bottom() + 18.0 > rect.bottom() + 0.5 {
                            // 错误行被滚出视口也保留高度，滚动位置才不跳
                        }
                        continue;
                    }
                    let rr = Rect::from_min_size(egui::pos2(inner_left, y + 1.0), Vec2::new(inner_w, SAVED_ROW_H - 2.0));
                    if rr.top() >= rect.top() - 0.5 && rr.bottom() <= rect.bottom() + 0.5 && inner_w > 40.0 {
                        let btn_w = 21.0_f32.min(inner_w * 0.14);
                        let item_rect = Rect::from_min_max(rr.min, egui::pos2((rr.right() - 2.0 * btn_w).max(rr.left() + 1.0), rr.bottom()));
                        let rename_rect = Rect::from_min_max(egui::pos2(item_rect.right(), rr.top()), egui::pos2((item_rect.right() + btn_w).min(rr.right()), rr.bottom()));
                        let del_rect = Rect::from_min_max(rename_rect.max, rr.max);
                        let cy = rr.center().y;
                        let active = active_id.as_deref() == Some(s.id.as_str());
                        let name = if zh {
                            format!("保存的搜索：{}，运行", s.name)
                        } else {
                            format!("Saved search: {}, run", s.name)
                        };
                        let id = egui::Id::new(("f30_saved_search", s.id.as_str()));
                        let resp = a11y::interact_with(ui, item_rect, id, Sense::click(), Role::ListItem, name, |b| {
                            b.set_selected(active);
                        });
                        if active {
                            painter.rect_filled(item_rect, egui::Rounding::same(theme::RADIUS_SMALL), theme::row_active());
                            crate::ui::glass::bar(&painter, item_rect, theme::morandi(0));
                        } else if resp.hovered() {
                            crate::ui::glass::row_bg(&painter, item_rect, theme::hover());
                        }
                        paint_focus_ring(&painter, item_rect, &resp);
                        hand(ui, &resp);
                        let tip = {
                            let mut bits: Vec<String> = Vec::new();
                            bits.push(format!("「{}」", s.query.text));
                            bits.push(if s.query.case_sensitive {
                                if zh { "区分大小写".into() } else { "match case".into() }
                            } else if zh { "不区分大小写".into() } else { "ignore case".into() });
                            if s.query.whole_word {
                                bits.push(if zh { "全词".into() } else { "whole word".into() });
                            }
                            match &s.query.scope {
                                Scope::Project => bits.push(if zh { "全库".into() } else { "whole project".into() }),
                                Scope::File(p) => bits.push(if zh { format!("单篇：{p}") } else { format!("file: {p}") }),
                            }
                            bits.push(if zh { "点击运行".into() } else { "click to run".into() });
                            bits.join(" · ")
                        };
                        let resp = resp.on_hover_text(tip);
                        let glyph_color = if active { theme::accent() } else { theme::ink_dim() };
                        paint_search_glyph(&painter, item_rect.left() + 12.0, cy, glyph_color);
                        let tf = egui::FontId::new(13.0, egui::FontFamily::Proportional);
                        let shown = ellipsis(&painter, &s.name, &tf, (item_rect.width() - 25.0 - 4.0).max(0.0));
                        painter.text(
                            egui::pos2(item_rect.left() + 25.0, cy),
                            Align2::LEFT_CENTER,
                            shown,
                            tf,
                            if active { theme::ink() } else { theme::ink_dim() },
                        );
                        app.saved_rt.hits.push(SavedHit { kind: SavedHitKind::Search, id: s.id.clone(), rect: item_rect });
                        focus_ids.push(id);
                        if row_activate(&resp, activate_key) {
                            actions.push(SavedAction::RunSearch(s.id.clone()));
                        }

                        // 重命名按钮
                        let rnid = egui::Id::new(("f30_saved_search_rename_btn", s.id.as_str()));
                        let rnname = if zh {
                            format!("重命名保存的搜索「{}」", s.name)
                        } else {
                            format!("Rename saved search \"{}\"", s.name)
                        };
                        let rb = a11y::interact_with(ui, rename_rect, rnid, Sense::click(), Role::Button, rnname.clone(), |_| {});
                        if rb.hovered() {
                            painter.rect_filled(rename_rect.shrink(1.5), egui::Rounding::same(theme::RADIUS_SMALL), theme::hover());
                        }
                        paint_focus_ring(&painter, rename_rect.shrink(1.0), &rb);
                        hand(ui, &rb);
                        let rb = rb.on_hover_text(rnname);
                        painter.text(
                            rename_rect.center(),
                            Align2::CENTER_CENTER,
                            "改",
                            egui::FontId::new(11.0, egui::FontFamily::Proportional),
                            if rb.hovered() || rb.has_focus() { theme::ink() } else { theme::ink_faint() },
                        );
                        app.saved_rt.hits.push(SavedHit { kind: SavedHitKind::SearchRename, id: s.id.clone(), rect: rename_rect });
                        focus_ids.push(rnid);
                        if row_activate(&rb, activate_key) {
                            actions.push(SavedAction::BeginRename(s.id.clone()));
                        }

                        // 删除按钮
                        let dlid = egui::Id::new(("f30_saved_search_delete", s.id.as_str()));
                        let dlname = if zh {
                            format!("删除保存的搜索「{}」", s.name)
                        } else {
                            format!("Delete saved search \"{}\"", s.name)
                        };
                        let db = a11y::interact_with(ui, del_rect, dlid, Sense::click(), Role::Button, dlname.clone(), |_| {});
                        if db.hovered() {
                            painter.rect_filled(del_rect.shrink(1.5), egui::Rounding::same(theme::RADIUS_SMALL), theme::hover());
                        }
                        paint_focus_ring(&painter, del_rect.shrink(1.0), &db);
                        hand(ui, &db);
                        let db = db.on_hover_text(dlname);
                        painter.text(
                            del_rect.center(),
                            Align2::CENTER_CENTER,
                            "×",
                            egui::FontId::new(13.0, egui::FontFamily::Proportional),
                            if db.hovered() || db.has_focus() { theme::ink() } else { theme::ink_faint() },
                        );
                        app.saved_rt.hits.push(SavedHit { kind: SavedHitKind::SearchDelete, id: s.id.clone(), rect: del_rect });
                        focus_ids.push(dlid);
                        if row_activate(&db, activate_key) {
                            actions.push(SavedAction::DeleteSearch(s.id.clone()));
                        }
                    }
                    y += SAVED_ROW_H;
                }
                // 正在重命名的条目被外部删掉了（refresh 后）/ 原来就没有它 → 收起输入行，别扣着键盘
                if renaming_id.is_some() && !rename_seen && app.saved_rt.rename.is_some() {
                    app.saved_cancel_rename();
                }
            }
        }
    }

    // ---- 底部说明行：错误优先，其次成功操作说明 ----
    let (fb_text, fb_color, is_err) = if let Some(err) = app.saved_rt.error.clone() {
        (err, theme::danger_soft(), true)
    } else if let Some(note) = app.saved_rt.notice.clone() {
        (note, theme::ink_dim(), false)
    } else {
        (String::new(), theme::ink_faint(), false)
    };
    if !fb_text.is_empty() {
        let rr = Rect::from_min_size(egui::pos2(inner_left, y), Vec2::new(inner_w, SAVED_NOTE_H));
        if rr.top() >= rect.top() - 0.5 && rr.bottom() <= rect.bottom() + 0.5 && inner_w > 20.0 {
            let f = egui::FontId::new(11.0, egui::FontFamily::Proportional);
            let id = if is_err { egui::Id::new("f30_saved_error") } else { egui::Id::new("f30_saved_notice") };
            let name = if is_err {
                if zh { format!("保存操作失败：{fb_text}") } else { format!("Save action failed: {fb_text}") }
            } else {
                fb_text.clone()
            };
            let resp = a11y::interact_with(ui, rr, id, Sense::hover(), Role::Label, name, |_| {});
            let _ = resp.on_hover_text(fb_text.clone());
            painter.text(egui::pos2(rr.left() + 4.0, rr.center().y), Align2::LEFT_CENTER, if is_err { "!" } else { "·" }, f.clone(), fb_color);
            let txt = ellipsis(&painter, &fb_text, &f, rr.width() - 18.0);
            painter.text(egui::pos2(rr.left() + 16.0, rr.center().y), Align2::LEFT_CENTER, txt, f, fb_color);
            if is_err {
                app.saved_rt.error_rect = Some(rr);
            } else {
                app.saved_rt.notice_rect = Some(rr);
            }
        }
        y += SAVED_NOTE_H;
    }
    let _ = y;

    // ---- 结算点击 / 键盘激活 ----
    for act in actions {
        match act {
            SavedAction::ToggleFavoritesOpen => {
                app.saved_rt.favorites_open = !app.saved_rt.favorites_open;
            }
            SavedAction::ToggleSearchesOpen => {
                app.saved_rt.searches_open = !app.saved_rt.searches_open;
            }
            SavedAction::ToggleCurrent => {
                app.toggle_current_favorite();
                ui.ctx().memory_mut(|m| m.surrender_focus(egui::Id::new("f30_saved_toggle_current")));
            }
            SavedAction::OpenFavorite(id) => {
                app.open_favorite(&id);
                ui.ctx().memory_mut(|m| m.surrender_focus(egui::Id::new(("f30_saved_fav", id.as_str()))));
            }
            SavedAction::RemoveFavorite(id) => {
                app.remove_favorite_ui(&id);
                ui.ctx().memory_mut(|m| m.surrender_focus(egui::Id::new(("f30_saved_fav_remove", id.as_str()))));
            }
            SavedAction::RunSearch(id) => {
                app.run_saved_search(&id);
                ui.ctx().memory_mut(|m| m.surrender_focus(egui::Id::new(("f30_saved_search", id.as_str()))));
            }
            SavedAction::BeginRename(id) => {
                app.saved_begin_rename(&id);
                // 焦点从按钮转交给下一帧的重命名输入框
                ui.ctx().memory_mut(|m| m.surrender_focus(egui::Id::new(("f30_saved_search_rename_btn", id.as_str()))));
            }
            SavedAction::DeleteSearch(id) => {
                app.delete_saved_search(&id);
                ui.ctx().memory_mut(|m| m.surrender_focus(egui::Id::new(("f30_saved_search_delete", id.as_str()))));
            }
        }
    }

    // ---- 键盘归属：焦点落在这些虚拟节点上时，编辑器让出键盘（沿用 SidebarRename 层）；
    //      点面板外面或按 Esc 就把焦点交还。 ----
    if esc_early && !composing && app.saved_rt.rename.is_none() {
        if let Some(f) = ui.memory(|m| m.focused()) {
            if focus_ids.contains(&f) {
                ui.ctx().memory_mut(|m| m.surrender_focus(f));
            }
        }
    }
    let clicked_outside = ui.input(|i| {
        i.pointer.any_click()
            && i.pointer.interact_pos().map(|p| !rect.contains(p)).unwrap_or(false)
    });
    if clicked_outside && app.saved_rt.rename.is_none() {
        if let Some(f) = ui.memory(|m| m.focused()) {
            if focus_ids.contains(&f) {
                ui.ctx().memory_mut(|m| m.surrender_focus(f));
            }
        }
    }
    let focused = ui.memory(|m| m.focused());
    app.saved_rt.sidebar_focus = focused.map(|f| focus_ids.contains(&f)).unwrap_or(false);
    if owned_at_start && app.key_owner() != KeyOwner::Layer(ModalLayer::SidebarRename) {
        ui.ctx().input_mut(|i| {
            i.events.retain(|ev| {
                !matches!(
                    ev,
                    egui::Event::Key { .. }
                        | egui::Event::Text(_)
                        | egui::Event::Paste(_)
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Ime(_)
                )
            });
        });
    }
}

#[derive(Debug, Clone)]
enum SavedAction {
    ToggleFavoritesOpen,
    ToggleSearchesOpen,
    ToggleCurrent,
    OpenFavorite(String),
    RemoveFavorite(String),
    RunSearch(String),
    BeginRename(String),
    DeleteSearch(String),
}

impl LumenApp {
    /// 取消一条收藏（侧栏行尾「×」）。失败时错误可见；成功后说明行/提示条给出被移除的显示名。
    pub fn remove_favorite_ui(&mut self, id: &str) -> bool {
        self.saved_ensure();
        let zh = zh_of(self);
        let Some(store) = self.saved_rt.store.as_mut() else {
            return false;
        };
        match store.remove_favorite(id) {
            Ok(doc) => {
                let name = doc.display_name();
                self.saved_rt.error = None;
                let msg = if zh { format!("已取消收藏「{name}」") } else { format!("Removed \"{name}\" from favorites") };
                self.saved_rt.notice = Some(msg.clone());
                self.toasts.push(crate::ui::toast::Toast::info(msg, self.ui_now));
                true
            }
            Err(e) => {
                let msg = e.explain(zh);
                self.saved_fail(msg);
                false
            }
        }
    }
}
