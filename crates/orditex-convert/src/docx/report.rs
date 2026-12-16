//! docx → md 的降级报告。
//!
//! 原则（docs/06 规则 2）：落在外观/Word 专属列里的内容，转 md 时**不静默丢**：
//! 能保留近似形式的保留（图片路径、单元格文本、`<br>`），不能保留的逐条记录。

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DegradationKind {
    MergedCell,
    VerticalMerge,
    NestedTable,
    MultiLineCell,
    ColumnWidth,
    Image,
    Field,
    Revision,
    Footnote,
    UnknownStyle,
    /// 列表编号在 numbering.xml 里查不到：符号退化成 `- `，但退化本身要留痕。
    ListNumbering,
    UnsupportedContent,
}

impl DegradationKind {
    pub fn slug(self) -> &'static str {
        match self {
            DegradationKind::MergedCell => "merged_cell",
            DegradationKind::VerticalMerge => "vertical_merge",
            DegradationKind::NestedTable => "nested_table",
            DegradationKind::MultiLineCell => "multi_line_cell",
            DegradationKind::ColumnWidth => "column_width",
            DegradationKind::Image => "image",
            DegradationKind::Field => "field",
            DegradationKind::Revision => "revision",
            DegradationKind::Footnote => "footnote",
            DegradationKind::UnknownStyle => "unknown_style",
            DegradationKind::ListNumbering => "list_numbering",
            DegradationKind::UnsupportedContent => "unsupported_content",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            DegradationKind::MergedCell => "合并单元格",
            DegradationKind::VerticalMerge => "纵向合并",
            DegradationKind::NestedTable => "嵌套表格",
            DegradationKind::MultiLineCell => "多行单元格",
            DegradationKind::ColumnWidth => "列宽",
            DegradationKind::Image => "图片",
            DegradationKind::Field => "域",
            DegradationKind::Revision => "修订",
            DegradationKind::Footnote => "脚注",
            DegradationKind::UnknownStyle => "未知样式",
            DegradationKind::ListNumbering => "列表编号",
            DegradationKind::UnsupportedContent => "不支持的内容",
        }
    }

    /// 汇总句里用的短说法：`3 处降级，其中 2 处丢图` 比 `2 处图片` 更像人话。
    pub fn summary_noun(self, lang: &str) -> &'static str {
        let zh = is_zh(lang);
        match self {
            DegradationKind::MergedCell => {
                if zh {
                    "合并单元格"
                } else {
                    "merged cells"
                }
            }
            DegradationKind::VerticalMerge => {
                if zh {
                    "纵向合并"
                } else {
                    "vertical merges"
                }
            }
            DegradationKind::NestedTable => {
                if zh {
                    "嵌套表格"
                } else {
                    "nested tables"
                }
            }
            DegradationKind::MultiLineCell => {
                if zh {
                    "多行单元格"
                } else {
                    "multi-line cells"
                }
            }
            DegradationKind::ColumnWidth => {
                if zh {
                    "列宽"
                } else {
                    "column widths"
                }
            }
            DegradationKind::Image => {
                if zh {
                    "丢图"
                } else {
                    "images dropped"
                }
            }
            DegradationKind::Field => {
                if zh {
                    "域"
                } else {
                    "fields"
                }
            }
            DegradationKind::Revision => {
                if zh {
                    "修订"
                } else {
                    "revisions"
                }
            }
            DegradationKind::Footnote => {
                if zh {
                    "脚注"
                } else {
                    "footnotes"
                }
            }
            DegradationKind::UnknownStyle => {
                if zh {
                    "样式"
                } else {
                    "unknown styles"
                }
            }
            DegradationKind::ListNumbering => {
                if zh {
                    "列表编号"
                } else {
                    "list numbering"
                }
            }
            DegradationKind::UnsupportedContent => {
                if zh {
                    "其他内容"
                } else {
                    "other content"
                }
            }
        }
    }
}

fn is_zh(lang: &str) -> bool {
    lang.trim().to_ascii_lowercase().starts_with("zh")
}

#[derive(Debug, Clone, Serialize)]
pub struct Degradation {
    pub kind: DegradationKind,
    /// 位置：第几段（或第几张表第几行第几列）、第几个 run。
    pub location: String,
    /// 原因：为什么这处表达不了，以及降级成了什么。
    pub detail: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct DegradationReport {
    pub items: Vec<Degradation>,
}

impl DegradationReport {
    pub fn add(&mut self, kind: DegradationKind, location: impl Into<String>, detail: impl Into<String>) {
        let location = location.into();
        let detail = detail.into();
        // 同一位置同一类只记一次，避免逐 run 刷屏。
        if self
            .items
            .iter()
            .any(|d| d.kind == kind && d.location == location && d.detail == detail)
        {
            return;
        }
        self.items.push(Degradation { kind, location, detail });
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn of_kind(&self, kind: DegradationKind) -> impl Iterator<Item = &Degradation> {
        self.items.iter().filter(move |d| d.kind == kind)
    }

    pub fn count_of(&self, kind: DegradationKind) -> usize {
        self.of_kind(kind).count()
    }

    /// 一行说清规模，例如 `3 处降级，其中 2 处丢图、1 处合并单元格`。
    /// GUI 状态栏/提示条只需要这一句；lang 只影响措辞，不影响的分类口径与排序。
    pub fn summary(&self, lang: &str) -> String {
        let zh = is_zh(lang);
        if self.items.is_empty() {
            return if zh {
                "无降级：全部内容在支持子集内".to_string()
            } else {
                "no degradation: everything is inside the supported subset".to_string()
            };
        }
        // 按次数降序排，同次数保持首次出现顺序：同一份文档每次跑出的汇总句必须一模一样，
        // 否则 GUI 上会莫名抖动，也不好写断言。
        let mut counts: Vec<(DegradationKind, usize)> = Vec::new();
        for d in &self.items {
            match counts.iter_mut().find(|(k, _)| *k == d.kind) {
                Some((_, n)) => *n += 1,
                None => counts.push((d.kind, 1)),
            }
        }
        counts.sort_by(|a, b| b.1.cmp(&a.1));

        const SHOWN: usize = 3;
        let shown = counts.len().min(SHOWN);
        let parts: Vec<String> = counts[..shown]
            .iter()
            .map(|(k, n)| {
                if zh {
                    format!("{n} 处{}", k.summary_noun(lang))
                } else {
                    format!("{n} {}", k.summary_noun(lang))
                }
            })
            .collect();
        let mut body = parts.join(if zh { "、" } else { ", " });
        if counts.len() > shown {
            body.push_str(if zh { " 等" } else { ", etc." });
        }
        if zh {
            format!("{} 处降级，其中 {body}", self.items.len())
        } else {
            format!("{} degradations, including {body}", self.items.len())
        }
    }

    /// 纯文本报告（CLI / 日志）。
    pub fn to_text(&self) -> String {
        if self.items.is_empty() {
            return "降级报告：无（全部内容在支持子集内）\n".to_string();
        }
        let mut s = format!("降级报告：{} 项\n", self.items.len());
        for d in &self.items {
            s.push_str(&format!("- [{}] {}：{}\n", d.kind.slug(), d.location, d.detail));
        }
        s
    }

    /// 附在 md 末尾的 HTML 注释（不污染正文，agent/搜索可忽略）。
    pub fn to_markdown_comment(&self) -> String {
        if self.items.is_empty() {
            return String::new();
        }
        let mut s = String::from("\n<!-- orditex 降级报告\n");
        for d in &self.items {
            s.push_str(&format!("- [{}] {}：{}\n", d.kind.slug(), d.location, d.detail));
        }
        s.push_str("-->\n");
        s
    }
}