//! F-31 内置新建模板：纯 Markdown 的写作骨架（中文 / 英文两套）。
//!
//! 这一层只有数据和纯函数：模板目录、名字、一句说明、正文、欢迎页样张用的预览行，
//! 以及装进文档后光标该停在哪里。画与点都在 `ui/welcome.rs`，
//! 真正把模板装进文档的是 `OrditexApp::new_doc_from_template`。
//!
//! 模板正文是给人直接接着写的东西：一小段能用的示例、几处下一步提示，剩下的留给作者。
//! 纯 UTF-8 文本，不依赖任何文件、网络或转换器。

use crate::i18n::Lang;

/// 内置模板。`id` 是稳定标识（测试、会话与后续入口都用它），发布后不要改。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TemplateKind {
    /// 一页白纸
    Blank,
    /// 小说章节：场景提示 + 起笔示例 + 分场骨架
    NovelChapter,
    /// 人物卡：基本信息到小传
    CharacterCard,
    /// 会议纪要：议题、结论、待办
    MeetingNotes,
    /// 周报：进展、问题、下周计划
    WeeklyReport,
}

/// 样张预览：欢迎页把这几行真的排在稿纸横格上（不是图标，也不是假文）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Specimen {
    /// 大标题（模板 H1 去掉 `# `）；空串 = 空白稿纸
    pub title: &'static str,
    /// 标题下两行小字，取自模板正文里的原文；空串 = 留白一格
    pub lines: [&'static str; 2],
}

impl TemplateKind {
    /// 欢迎页的展示顺序：先是白纸，再是四张内容样张。
    pub const ALL: [TemplateKind; 5] = [
        TemplateKind::Blank,
        TemplateKind::NovelChapter,
        TemplateKind::CharacterCard,
        TemplateKind::MeetingNotes,
        TemplateKind::WeeklyReport,
    ];

    /// 稳定 id（小写英文 + 连字符）。
    pub fn id(self) -> &'static str {
        match self {
            TemplateKind::Blank => "blank",
            TemplateKind::NovelChapter => "novel-chapter",
            TemplateKind::CharacterCard => "character-card",
            TemplateKind::MeetingNotes => "meeting-notes",
            TemplateKind::WeeklyReport => "weekly-report",
        }
    }

    /// 由稳定 id 找回模板；不认识的 id 返回 `None`。
    pub fn from_id(id: &str) -> Option<TemplateKind> {
        TemplateKind::ALL.iter().copied().find(|k| k.id() == id)
    }

    /// 模板名（欢迎页卡片标题，也是读屏名字的开头）。
    pub fn name(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (TemplateKind::Blank, Lang::Zh) => "空白文档",
            (TemplateKind::Blank, Lang::En) => "Blank document",
            (TemplateKind::NovelChapter, Lang::Zh) => "小说章节",
            (TemplateKind::NovelChapter, Lang::En) => "Novel chapter",
            (TemplateKind::CharacterCard, Lang::Zh) => "人物卡",
            (TemplateKind::CharacterCard, Lang::En) => "Character card",
            (TemplateKind::MeetingNotes, Lang::Zh) => "会议纪要",
            (TemplateKind::MeetingNotes, Lang::En) => "Meeting notes",
            (TemplateKind::WeeklyReport, Lang::Zh) => "周报",
            (TemplateKind::WeeklyReport, Lang::En) => "Weekly report",
        }
    }

    /// 一句人话说明：它帮你写下什么。
    pub fn blurb(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (TemplateKind::Blank, Lang::Zh) => "从一张白纸开始，写什么都可以。",
            (TemplateKind::Blank, Lang::En) => "Start from a clean sheet and write anything.",
            (TemplateKind::NovelChapter, Lang::Zh) => "起一个章节：场景、正文和结尾的钩子。",
            (TemplateKind::NovelChapter, Lang::En) => "Open a chapter with its scenes laid out.",
            (TemplateKind::CharacterCard, Lang::Zh) => "记下一个人：模样、性子、想要什么。",
            (TemplateKind::CharacterCard, Lang::En) => "Sketch who someone is and what they want.",
            (TemplateKind::MeetingNotes, Lang::Zh) => "记下定了什么、谁来做、什么时候交。",
            (TemplateKind::MeetingNotes, Lang::En) => "Capture decisions, owners, and deadlines.",
            (TemplateKind::WeeklyReport, Lang::Zh) => "说清这周的进展、卡点和下周打算。",
            (TemplateKind::WeeklyReport, Lang::En) => "Sum up progress, blockers, and next steps.",
        }
    }

    /// 模板正文（UTF-8 Markdown，行尾一律 LF，末尾带换行）。空白模板是空串。
    pub fn body(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (TemplateKind::Blank, _) => "",
            (TemplateKind::NovelChapter, Lang::Zh) => NOVEL_ZH,
            (TemplateKind::NovelChapter, Lang::En) => NOVEL_EN,
            (TemplateKind::CharacterCard, Lang::Zh) => CHARACTER_ZH,
            (TemplateKind::CharacterCard, Lang::En) => CHARACTER_EN,
            (TemplateKind::MeetingNotes, Lang::Zh) => MEETING_ZH,
            (TemplateKind::MeetingNotes, Lang::En) => MEETING_EN,
            (TemplateKind::WeeklyReport, Lang::Zh) => WEEKLY_ZH,
            (TemplateKind::WeeklyReport, Lang::En) => WEEKLY_EN,
        }
    }

    /// 欢迎页样张的三行预览（标题 + 两行小字）。空白模板是一张只有横格的白纸。
    pub fn specimen(self, lang: Lang) -> Specimen {
        match (self, lang) {
            (TemplateKind::Blank, _) => Specimen { title: "", lines: ["", ""] },
            (TemplateKind::NovelChapter, Lang::Zh) => Specimen {
                title: "第一章 标题",
                lines: ["雪是傍晚开始下的。", "沈青禾推开钟表铺的门，"],
            },
            (TemplateKind::NovelChapter, Lang::En) => Specimen {
                title: "Chapter 1: Title",
                lines: ["Snow fell at dusk.", "The brass bell rang once."],
            },
            (TemplateKind::CharacterCard, Lang::Zh) => Specimen {
                title: "姓名",
                lines: ["一句话：这个人是谁？", ""],
            },
            (TemplateKind::CharacterCard, Lang::En) => Specimen {
                title: "Name",
                lines: ["Who is this person?", ""],
            },
            (TemplateKind::MeetingNotes, Lang::Zh) => Specimen {
                title: "会议纪要：主题",
                lines: ["时间：　　　　　地点：", "参会人："],
            },
            (TemplateKind::MeetingNotes, Lang::En) => Specimen {
                title: "Meeting notes: Topic",
                lines: ["Date:        Place:", "Attendees:"],
            },
            (TemplateKind::WeeklyReport, Lang::Zh) => Specimen {
                title: "周报：本周",
                lines: ["本周进展", "下周计划"],
            },
            (TemplateKind::WeeklyReport, Lang::En) => Specimen {
                title: "Weekly report: This week",
                lines: ["Progress this week", "Plan for next week"],
            },
        }
    }

    /// 把这份模板装进文档后，光标与选区锚点应落在哪里：(cursor, anchor)，字节偏移。
    ///
    /// 内容模板会选中 H1 里的占位词（如「第一章 标题」的「标题」），直接打字就换成你的题目；
    /// 空白模板光标在开头 0，没有选区。具体规则见 [`caret_for`]。
    pub fn caret(self, lang: Lang) -> (usize, Option<usize>) {
        caret_for(self.body(lang))
    }
}

/// 模板正文装好后光标与选区应落在哪里：(cursor, anchor)，字节偏移。
///
/// 规则：选中 H1 里最后一段占位词（冒号或最后一个空格之后的那段）。于是
/// `# 第一章 标题` 选中「标题」，`# 会议纪要：主题` 选中「主题」，`# 姓名` 选中「姓名」，
/// `# Chapter 1: Title` 选中 `Title`，`# Weekly report: This week` 选中 `This week`。
/// 没有可选的占位词（包括空白模板）时，光标放在开头 0、不建选区。
pub fn caret_for(text: &str) -> (usize, Option<usize>) {
    match title_span(text) {
        Some((a, b)) => (b, Some(a)),
        None => (0, None),
    }
}

/// H1 里占位词的字节区间 `(start, end)`；正文第一行不是 `# ` 一级标题、或标题没有可替换的
/// 文字时返回 `None`。
pub fn title_span(text: &str) -> Option<(usize, usize)> {
    let line = text.split('\n').next()?.trim_end_matches('\r');
    let rest = line.strip_prefix("# ")?;
    let end = line.trim_end().len();
    let mut start = 2usize;
    // 标题里最后一段是要作者替换的占位：优先取冒号（全角 / 半角）之后，其次最后一个空格之后。
    let mut cut: Option<usize> = None;
    for (i, ch) in rest.char_indices() {
        if ch == '：' || ch == ':' {
            cut = Some(i + ch.len_utf8());
        }
    }
    if let Some(c) = cut {
        start = 2 + c;
    } else if let Some(i) = rest.rfind(' ') {
        start = 2 + i + 1;
    }
    let bytes = line.as_bytes();
    while start < end && bytes[start] == b' ' {
        start += 1;
    }
    if start < end {
        Some((start, end))
    } else {
        None
    }
}

// ============================================================ 正文（中文）

const NOVEL_ZH: &str = r#"# 第一章 标题

> 视角：沈青禾
> 地点：钟表铺
> 时间：冬至傍晚

雪是傍晚开始下的。沈青禾推开钟表铺的门，檐下的铜铃只响了半声。

（接着往下写：她来这儿找什么？柜台后面的人是谁？）

## 第二场

（换一个时间或地点继续。如果这一章只发生在一间屋子里，就删掉这一节，让雪一直下到结尾。）
"#;

const CHARACTER_ZH: &str = r#"# 姓名

一句话：这个人是谁？

## 基本信息

- 年龄：
- 身份：
- 外貌：一个别人一眼就能记住的细节，比如左手总戴着半截旧手套。

## 性格

（平时是什么样？着急或者害怕的时候，又会变成什么样？）

## 动机

- 嘴上说想要的：
- 心里真正需要的：

## 人物关系

- 与主角：
- 与：

## 小传

（写三到五件塑造了这个人的事：最早的一件发生了什么，他因此学会了什么。）
"#;

const MEETING_ZH: &str = r#"# 会议纪要：主题

时间：　　　　　地点：
主持：　　　　　记录：
参会人：

## 议题

（这次要定下什么？按重要程度列出来，一件事一条。）

## 结论

（讨论后定下了什么？谁还有不同意见，也记一笔。）

## 待办

- 负责人：要交付的事，截止日期
"#;

const WEEKLY_ZH: &str = r#"# 周报：本周

一句话概括这一周：

## 本周进展

（做成了什么？尽量带上数字或结果。）

## 问题与风险

（卡在哪里、可能延误什么、已经试过哪些办法。）

## 下周计划

（下周要交的东西，按轻重排个序。）

## 需要支持

（要谁拍板、要什么资源？没有就删掉这一节。）
"#;

// ============================================================ 正文（English）

const NOVEL_EN: &str = r#"# Chapter 1: Title

> Point of view: Shen Qinghe
> Place: the clockmaker's shop
> Time: dusk, the eve of the winter solstice

Snow fell at dusk. Shen Qinghe pushed open the door. The brass bell rang once.

(Keep going: what has she come here to find? Who is behind the counter?)

## Scene two

(Switch to another time or place. If the whole chapter stays in one room, cut this section and let the snow fall to the last line.)
"#;

const CHARACTER_EN: &str = r#"# Name

Who is this person?

## Basics

- Age:
- Role:
- Appearance: one detail people remember, such as a glove worn on only the left hand.

## Personality

(How do they act day to day? What changes when they are frightened or under pressure?)

## Motivation

- What they say they want:
- What they actually need:

## Relationships

- With the protagonist:
- With:

## Backstory

(Write three to five moments that made this person. What happened first, and what did they learn from it?)
"#;

const MEETING_EN: &str = r#"# Meeting notes: Topic

Date:        Place:
Chair:       Notes by:
Attendees:

## Agenda

(What has to be settled today? List the points in order of importance.)

## Decisions

(What was agreed? Note any open objections too.)

## Action items

- Owner: what they will deliver, by when
"#;

const WEEKLY_EN: &str = r#"# Weekly report: This week

In one sentence, how did the week go?

## Progress this week

(What got done? Lead with outcomes, and add numbers where you can.)

## Problems and risks

(Where are you stuck, what might slip, and what have you already tried?)

## Plan for next week

(What will you deliver next week? Put it in order of importance.)

## Support needed

(Who needs to decide something, and what do you need? Delete this section if none.)
"#;
