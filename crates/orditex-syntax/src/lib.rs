//! # orditex-syntax
//!
//! 渲染层的地基：Markdown 结构 + 词法着色 + 三档显示 + 显示列映射。
//! 只做**只读**变换：绝不修改文本。
//!
//! - [`span`]：一行的语义切分（正文 / 标记 / 代码 / 链接）
//! - [`colmap`]：显示列 ↔ 源码字节，三档共用同一套生成器
//! - [`layout`]：软换行与命中测试
//! - [`highlight`]：5 语言词法着色
//! - [`parse`]：块级解析
//! - [`pairs`] / [`paste`]：自动配对、粘贴清洗

pub mod block;
pub mod colmap;
pub mod emph;
pub mod highlight;
pub mod layout;
pub mod pairs;
pub mod paste;
pub mod segments;
pub mod words;
pub mod span;

pub use colmap::ColMap;
pub use emph::{EmphChain, EmphLink, Mark};
pub use layout::{hit_test, layout, layout_line_measured, Row};
pub use segments::{render_segments, render_segments_link, render_to_src_byte, src_to_render_byte, Role, Seg};
pub use span::{heading_level, line_spans, line_spans_link, Span, SpanKind};

/// 两档显示（设计清单 B8；2026-12-14 修订：三档 → 两档）
///
/// 为什么砍掉「仅当前行显示」：那一档存在的理由是**块级渲染**——代码块 / 表格 / 公式
/// 渲染出来之后，只有光标所在块需要露出源码才好改。这三样已经整体撤掉（见 docs/25 第九节），
/// 剩下的全是行内标记（`##`、`**`、`` ` ``…），"隐藏 / 显示"两态就够了，
/// 少一档也少掉一半状态组合。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderMode {
    /// 标记不占宽（自己绘制的编辑器才能做到）
    Hidden,
    /// 全显示，标记按灰度淡化
    All,
    /// 只有光标所在行显示标记，其余行按 Hidden 渲染。
    ///
    /// 设计清单 U12 的第三档：写作时想看到当前段落的源码、又不想满屏 `**`。
    /// 之前 `line_hidden` 的 `_is_cursor_line` 参数占着位、枚举却只有两档，
    /// 真机验收（D-04）点"显示档位"只会在两档之间来回跳。
    CursorLine,
}

impl RenderMode {
    /// 某一具体行该用「隐藏」还是「全显示」（`is_cursor_line` 保留参数位，
    /// 将来若要加回"光标行露源码"不必再改签名）
    pub fn line_hidden(self, is_cursor_line: bool) -> bool {
        match self {
            RenderMode::Hidden => true,
            RenderMode::All => false,
            RenderMode::CursorLine => !is_cursor_line,
        }
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            RenderMode::Hidden => "隐藏标记",
            RenderMode::All => "全显示",
            RenderMode::CursorLine => "仅当前行",
        }
    }

    /// 英文标签（切英文时用）
    pub fn label_en(self) -> &'static str {
        match self {
            RenderMode::Hidden => "Hidden marks",
            RenderMode::All => "All marks",
            RenderMode::CursorLine => "Marks on cursor line",
        }
    }

    pub fn label(self, zh: bool) -> &'static str {
        if zh { self.label_zh() } else { self.label_en() }
    }

    /// 切下一档：全显示 → 隐藏标记 → 仅当前行 → 全显示
    pub fn next(self) -> Self {
        match self {
            RenderMode::All => RenderMode::Hidden,
            RenderMode::Hidden => RenderMode::CursorLine,
            RenderMode::CursorLine => RenderMode::All,
        }
    }
}


