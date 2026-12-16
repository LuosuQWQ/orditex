//! docx → md：只承诺支持子集，超出子集逐条进降级报告。

use std::collections::HashMap;
use std::path::Path;

use orditex_core::{OrditexError, Result};

use crate::md::{self, Align, Block, Inline, ListItem, Table};
use crate::xml::{self, Element, NS_A, NS_R, NS_W, NS_WP};

use super::pkg;
use super::report::{DegradationKind, DegradationReport};

#[derive(Debug, Clone)]
pub struct ImportResult {
    pub blocks: Vec<Block>,
    pub markdown: String,
    pub report: DegradationReport,
}

impl ImportResult {
    /// md + 末尾报告注释（需要把报告一起交给用户时用）。
    pub fn markdown_with_report(&self) -> String {
        format!("{}{}", self.markdown, self.report.to_markdown_comment())
    }
}

pub fn docx_to_md(path: &Path) -> Result<ImportResult> {
    let data = pkg::read_file(path)?;
    docx_to_md_bytes(&data)
}

pub fn docx_to_md_bytes(data: &[u8]) -> Result<ImportResult> {
    if pkg::has_entry(data, "EncryptionInfo") || pkg::has_entry(data, "EncryptedPackage") {
        return Err(OrditexError::read_only("docx 已加密（IRM/密码）；请先在 Word 中解密/另存"));
    }
    let doc_xml = pkg::read_entry_text(data, pkg::DOCUMENT_XML)?
        .ok_or_else(|| OrditexError::unsupported("docx 缺少 word/document.xml"))?;
    let styles_xml = pkg::read_entry_text(data, pkg::STYLES_XML)?;
    let numbering_xml = pkg::read_entry_text(data, pkg::NUMBERING_XML)?;
    let rels_xml = pkg::read_entry_text(data, pkg::DOC_RELS)?;

    let doc = xml::parse(&doc_xml)
        .map_err(|e| OrditexError::general(format!("解析 word/document.xml 失败：{e}")))?;
    let styles = styles_xml
        .as_deref()
        .and_then(|s| xml::parse(s).ok())
        .map(|d| Styles::parse(&d.root))
        .unwrap_or_default();
    let numbering = numbering_xml
        .as_deref()
        .and_then(|s| xml::parse(s).ok())
        .map(|d| Numbering::parse(&d.root))
        .unwrap_or_default();
    let rels = rels_xml
        .as_deref()
        .and_then(|s| xml::parse(s).ok())
        .map(|d| parse_rels(&d.root))
        .unwrap_or_default();

    let mut report = DegradationReport::default();
    let blocks = parse_body(&doc.root, &styles, &numbering, &rels, &mut report)?;
    let markdown = md::to_markdown(&blocks);
    Ok(ImportResult { blocks, markdown, report })
}

// ---------------------------------------------------------------------------
// styles / numbering / relationships
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct StyleInfo {
    name: String,
    based_on: Option<String>,
    outline: Option<u8>,
    kind: String,
    /// 样式自带的编号定义：Word 的 List Bullet / List Number 就是挂在样式上的。
    num_id: Option<String>,
    num_ilvl: Option<u32>,
}

#[derive(Debug, Clone, Default)]
struct Styles {
    map: HashMap<String, StyleInfo>,
}

impl Styles {
    fn parse(root: &Element) -> Self {
        let mut map = HashMap::new();
        for s in root.children_named(NS_W, "style") {
            let Some(id) = s.attr("styleId") else { continue };
            let name = s
                .child(NS_W, "name")
                .and_then(|n| n.attr("val"))
                .unwrap_or("")
                .to_string();
            let based_on = s.child(NS_W, "basedOn").and_then(|b| b.attr("val")).map(String::from);
            let outline = s
                .child(NS_W, "pPr")
                .and_then(|p| p.child(NS_W, "outlineLvl"))
                .and_then(|o| o.attr("val"))
                .and_then(|v| v.parse::<u8>().ok());
            let num_pr = s.child(NS_W, "pPr").and_then(|p| p.child(NS_W, "numPr"));
            let num_id = num_pr
                .and_then(|n| n.child(NS_W, "numId"))
                .and_then(|n| n.attr("val"))
                .map(String::from);
            let num_ilvl = num_pr
                .and_then(|n| n.child(NS_W, "ilvl"))
                .and_then(|n| n.attr("val"))
                .and_then(|v| v.parse::<u32>().ok());
            let kind = s.attr("type").unwrap_or("paragraph").to_string();
            map.insert(
                id.to_string(),
                StyleInfo { name, based_on, outline, kind, num_id, num_ilvl },
            );
        }
        Self { map }
    }

    fn get(&self, id: &str) -> Option<&StyleInfo> {
        self.map.get(id)
    }

    /// 顺着 basedOn 链找样式上的编号（numId, ilvl）。
    /// Word 段落的列表格式常挂在样式上，段落自己只有 pStyle；不跟这条链，
    /// 整篇列表就会导成普通段落——这正是"符号丢了"的主因。
    fn numbering(&self, id: &str) -> Option<(String, Option<u32>)> {
        if id.is_empty() {
            return None;
        }
        let mut cur = id.to_string();
        for _ in 0..8 {
            let s = self.map.get(&cur)?;
            if let Some(nid) = &s.num_id {
                return Some((nid.clone(), s.num_ilvl));
            }
            cur = match &s.based_on {
                Some(b) => b.clone(),
                None => return None,
            };
        }
        None
    }

    fn heading_level(&self, id: &str) -> Option<u8> {
        if id.is_empty() {
            return None;
        }
        if let Some(rest) = id.strip_prefix("Heading") {
            if let Ok(n) = rest.parse::<u8>() {
                if (1..=6).contains(&n) {
                    return Some(n);
                }
            }
        }
        let mut cur = id.to_string();
        for _ in 0..8 {
            let s = self.map.get(&cur)?;
            if let Some(o) = s.outline {
                if o < 6 {
                    return Some(o + 1);
                }
            }
            let lower = s.name.to_ascii_lowercase();
            if let Some(rest) = lower.strip_prefix("heading ") {
                if let Ok(n) = rest.trim().parse::<u8>() {
                    if (1..=6).contains(&n) {
                        return Some(n);
                    }
                }
            }
            cur = match &s.based_on {
                Some(b) => b.clone(),
                None => return None,
            };
        }
        None
    }

    fn is_quote(&self, id: &str) -> bool {
        if id.is_empty() {
            return false;
        }
        let mut cur = id.to_string();
        for _ in 0..8 {
            if cur.eq_ignore_ascii_case("quote") || cur.eq_ignore_ascii_case("blockquote") {
                return true;
            }
            let Some(s) = self.map.get(&cur) else {
                return cur.to_ascii_lowercase().contains("quote");
            };
            let name = s.name.to_ascii_lowercase();
            if name == "quote" || name.contains("quote") {
                return true;
            }
            cur = match &s.based_on {
                Some(b) => b.clone(),
                None => return false,
            };
        }
        false
    }

    /// 返回 Some(lang)：代码段样式；lang 可能是空串。
    fn code_lang(&self, id: &str) -> Option<String> {
        if id.is_empty() {
            return None;
        }
        if let Some(lang) = id.strip_prefix("CodeLang-") {
            return Some(lang.to_string());
        }
        let mut cur = id.to_string();
        for _ in 0..8 {
            let lower = cur.to_ascii_lowercase();
            if lower == "code" || lower == "sourcecode" {
                return Some(String::new());
            }
            let Some(s) = self.map.get(&cur) else { return None };
            let name = s.name.to_ascii_lowercase();
            if name == "code" || name.starts_with("code ") {
                let lang = s.name.split_whitespace().nth(1).unwrap_or("");
                return Some(lang.to_string());
            }
            cur = match &s.based_on {
                Some(b) => b.clone(),
                None => return None,
            };
        }
        None
    }

    fn is_code_char(&self, id: &str) -> bool {
        if id.is_empty() {
            return false;
        }
        if id.starts_with("CodeChar") || id.eq_ignore_ascii_case("codechar") {
            return true;
        }
        let mut cur = id.to_string();
        for _ in 0..8 {
            let Some(s) = self.map.get(&cur) else { return false };
            if s.kind == "character" {
                let n = s.name.to_ascii_lowercase();
                if n.contains("code") {
                    return true;
                }
            }
            cur = match &s.based_on {
                Some(b) => b.clone(),
                None => return false,
            };
        }
        false
    }
}

#[derive(Debug, Clone, Default)]
struct Level {
    fmt: String,
    start: u64,
}

#[derive(Debug, Clone, Default)]
struct AbstractNum {
    levels: HashMap<u32, Level>,
}

#[derive(Debug, Clone, Default)]
struct Numbering {
    abstracts: HashMap<String, AbstractNum>,
    nums: HashMap<String, (String, HashMap<u32, u64>)>,
}

impl Numbering {
    fn parse(root: &Element) -> Self {
        let mut abstracts = HashMap::new();
        for a in root.children_named(NS_W, "abstractNum") {
            let Some(id) = a.attr("abstractNumId") else { continue };
            let mut an = AbstractNum::default();
            for lvl in a.children_named(NS_W, "lvl") {
                let ilvl = lvl.attr("ilvl").and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
                let fmt = lvl
                    .child(NS_W, "numFmt")
                    .and_then(|n| n.attr("val"))
                    .unwrap_or("decimal")
                    .to_string();
                let start = lvl
                    .child(NS_W, "start")
                    .and_then(|n| n.attr("val"))
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(1);
                an.levels.insert(ilvl, Level { fmt, start });
            }
            abstracts.insert(id.to_string(), an);
        }
        let mut nums = HashMap::new();
        for n in root.children_named(NS_W, "num") {
            let Some(id) = n.attr("numId") else { continue };
            let Some(abs) = n.child(NS_W, "abstractNumId").and_then(|a| a.attr("val")) else {
                continue;
            };
            let mut overrides = HashMap::new();
            for ov in n.children_named(NS_W, "lvlOverride") {
                let ilvl = ov.attr("ilvl").and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
                if let Some(start) = ov
                    .child(NS_W, "startOverride")
                    .and_then(|s| s.attr("val"))
                    .and_then(|v| v.parse::<u64>().ok())
                {
                    overrides.insert(ilvl, start);
                }
            }
            nums.insert(id.to_string(), (abs.to_string(), overrides));
        }
        Self { abstracts, nums }
    }

    /// 判断不出格式时返回 `NumKind::Unknown` 而不是偷偷当无序：
    /// 调用方要能把"为什么退化"写进降级报告。
    fn resolve(&self, num_id: &str, ilvl: u32) -> NumKind {
        let Some((abs_id, overrides)) = self.nums.get(num_id) else {
            return NumKind::Unknown;
        };
        let Some(abs) = self.abstracts.get(abs_id) else {
            return NumKind::Unknown;
        };
        let Some(level) = abs.levels.get(&ilvl) else {
            return NumKind::Unknown;
        };
        match level.fmt.as_str() {
            // numFmt=none 视觉上本来就没有符号，算"判断不出"比硬当无序更诚实。
            "none" => NumKind::Unknown,
            "bullet" => NumKind::Bullet,
            _ => NumKind::Ordered(overrides.get(&ilvl).copied().unwrap_or(level.start)),
        }
    }
}

/// numId + ilvl 解析出来的编号类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NumKind {
    Bullet,
    Ordered(u64),
    /// numbering.xml 里查不到这个 numId/ilvl，或该层没有 numFmt。
    Unknown,
}

fn parse_rels(root: &Element) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for r in root.children_named(xml::NS_PKG_REL, "Relationship") {
        if let (Some(id), Some(target)) = (r.attr("Id"), r.attr("Target")) {
            map.insert(id.to_string(), target.to_string());
        }
    }
    map
}

// ---------------------------------------------------------------------------
// body → blocks
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct RunFmt {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
}

#[derive(Debug)]
enum Classified {
    Heading(u8, Vec<Inline>),
    Paragraph(Vec<Inline>, bool), // (inlines, is_quote)
    List { ordered: bool, level: u32, start: u64, inlines: Vec<Inline>, quote: bool },
    Code { lang: String, lines: Vec<String> },
    Hr,
    Table(Table),
    Empty,
}

struct WalkCtx<'a> {
    styles: &'a Styles,
    numbering: &'a Numbering,
    rels: &'a HashMap<String, String>,
    report: &'a mut DegradationReport,
    /// 当前容器在文档里的位置（"段落 3" / "表 2 第 1 行第 3 列"）。
    /// 报告条目必须让用户在原文里找得到那一处，否则报告等于没说。
    scope: String,
    /// 当前容器里第几个 run：图片/域/脚注是逐 run 的降级，只说第几段定位不到。
    run_no: usize,
    /// 第几张表：多张表都写"表 1"时用户没法照着报告改。
    table_no: usize,
}

impl WalkCtx<'_> {
    /// 当前位置（不含 run）。
    fn loc(&self) -> &str {
        &self.scope
    }

    /// 进入容器（段落或单元格）时重置：位置换了，run 计数从头数。
    fn enter(&mut self, scope: String) {
        self.scope = scope;
        self.run_no = 0;
    }

    /// 当前 run 的位置，并把计数推进到下一个 run。
    fn next_run_loc(&mut self) -> String {
        self.run_no += 1;
        format!("{} 第 {} 个 run", self.scope, self.run_no)
    }
}

fn parse_body(
    root: &Element,
    styles: &Styles,
    numbering: &Numbering,
    rels: &HashMap<String, String>,
    report: &mut DegradationReport,
) -> Result<Vec<Block>> {
    let body = root
        .child(NS_W, "body")
        .ok_or_else(|| OrditexError::general("docx 缺少 w:body"))?;
    let mut elems: Vec<&Element> = Vec::new();
    collect_block_elems(body, &mut elems);
    // 一个 ctx 走完整个 body：段落号/表号是文档级计数，逐段新建会让"表 N"永远从 1 开始。
    let mut ctx = WalkCtx {
        styles,
        numbering,
        rels,
        report,
        scope: String::new(),
        run_no: 0,
        table_no: 0,
    };
    let mut classified = Vec::new();
    for (idx, e) in elems.iter().enumerate() {
        if e.is(NS_W, "p") {
            ctx.enter(format!("段落 {}", idx + 1));
            classified.push(parse_paragraph(e, &mut ctx));
        } else if e.is(NS_W, "tbl") {
            ctx.enter(format!("段落 {}", idx + 1));
            if let Some(t) = parse_table(e, &mut ctx) {
                classified.push(Classified::Table(t));
            }
        }
    }
    Ok(assemble(classified))
}

fn collect_block_elems<'a>(e: &'a Element, out: &mut Vec<&'a Element>) {
    for c in e.child_elements() {
        if c.is(NS_W, "p") || c.is(NS_W, "tbl") {
            out.push(c);
        } else if c.is(NS_W, "sdt") {
            if let Some(content) = c.child(NS_W, "sdtContent") {
                collect_block_elems(content, out);
            }
        } else if c.is(NS_W, "customXml") {
            collect_block_elems(c, out);
        } else if c.local == "sectPr" {
            // 页面设置，不是正文
        }
    }
}

fn parse_paragraph(p: &Element, ctx: &mut WalkCtx<'_>) -> Classified {
    let ppr = p.child(NS_W, "pPr");
    let style_id = ppr
        .and_then(|x| x.child(NS_W, "pStyle"))
        .and_then(|x| x.attr("val"))
        .unwrap_or("");
    let jc = ppr
        .and_then(|x| x.child(NS_W, "jc"))
        .and_then(|x| x.attr("val"))
        .unwrap_or("");

    let num = parse_num_pr(ppr, style_id, ctx);

    let mut inlines = Vec::new();
    for c in p.child_elements() {
        if c.is(NS_W, "pPr") {
            continue;
        }
        walk_inline(c, RunFmt::default(), &mut inlines, ctx);
    }
    let inlines = normalize_inlines(inlines);

    let has_bottom_border = ppr
        .and_then(|x| x.child(NS_W, "pBdr"))
        .and_then(|x| x.child(NS_W, "bottom"))
        .is_some();
    if has_bottom_border && md::plain_text(&inlines).trim().is_empty() {
        return Classified::Hr;
    }

    if let Some(level) = ctx.styles.heading_level(style_id) {
        return Classified::Heading(level, inlines);
    }
    if let Some(lang) = ctx.styles.code_lang(style_id) {
        let text = md::plain_text(&inlines);
        let lines = text.split('\n').map(|s| s.to_string()).collect();
        return Classified::Code { lang, lines };
    }
    let quote = ctx.styles.is_quote(style_id);
    if let Some((ordered, level, start)) = num {
        return Classified::List { ordered, level, start, inlines, quote };
    }
    if inlines.is_empty() || md::plain_text(&inlines).trim().is_empty() {
        if style_id.is_empty() && jc.is_empty() {
            return Classified::Empty;
        }
        if !style_id.is_empty() && ctx.styles.get(style_id).is_none() {
            let loc = ctx.loc().to_string();
            ctx.report.add(
                DegradationKind::UnknownStyle,
                loc,
                format!("样式无法表达：未知样式 {style_id}，按普通段落处理"),
            );
        }
    }
    Classified::Paragraph(inlines, quote)
}

/// 段落上的 `w:numPr` → (ordered, ilvl, start)。
///
/// 三种情况必须分开，否则列表符号会静默消失：
/// - `numId=0` 是 Word 的"显式取消编号"：当成列表会凭空多出一个符号；
/// - 段落只写 `ilvl`、numId 挂在段落样式上（List Bullet/List Number 的常见写法）；
/// - numId 在 numbering.xml 里查不到 → 退化成 `- `，但退化本身要进报告。
fn parse_num_pr(
    ppr: Option<&Element>,
    style_id: &str,
    ctx: &mut WalkCtx<'_>,
) -> Option<(bool, u32, u64)> {
    let num_pr = ppr.and_then(|x| x.child(NS_W, "numPr"));
    let own_num = num_pr.and_then(|np| np.child(NS_W, "numId")).and_then(|e| e.attr("val"));
    let own_ilvl = num_pr
        .and_then(|np| np.child(NS_W, "ilvl"))
        .and_then(|e| e.attr("val"))
        .and_then(|v| v.parse::<u32>().ok());
    let (num_id, style_ilvl) = match own_num {
        Some("0") => return None,
        Some(v) => (v.to_string(), None),
        None => {
            let (id, lvl) = ctx.styles.numbering(style_id)?;
            if id == "0" {
                return None;
            }
            (id, lvl)
        }
    };
    let ilvl = own_ilvl.or(style_ilvl).unwrap_or(0);
    match ctx.numbering.resolve(&num_id, ilvl) {
        NumKind::Ordered(start) => Some((true, ilvl, start)),
        NumKind::Bullet => Some((false, ilvl, 1)),
        NumKind::Unknown => {
            let loc = ctx.loc().to_string();
            ctx.report.add(
                DegradationKind::ListNumbering,
                loc,
                format!(
                    "编号 numId={num_id} ilvl={ilvl} 在 numbering.xml 里查不到格式，列表符号按无序 `- ` 导入"
                ),
            );
            Some((false, ilvl, 1))
        }
    }
}

fn walk_inline(e: &Element, fmt: RunFmt, out: &mut Vec<Inline>, ctx: &mut WalkCtx<'_>) {
    if e.is(NS_W, "r") {
        // 逐 run 的降级（图片/域/脚注）要说清是这一段的第几个 run。
        let run_loc = ctx.next_run_loc();
        let mut f = fmt;
        if let Some(rpr) = e.child(NS_W, "rPr") {
            if let Some(b) = rpr.child(NS_W, "b") {
                f.bold = on(b);
            }
            if let Some(i) = rpr.child(NS_W, "i") {
                f.italic = on(i);
            }
            if rpr.child(NS_W, "strike").is_some() || rpr.child(NS_W, "dstrike").is_some() {
                f.strike = true;
            }
            if let Some(rs) = rpr.child(NS_W, "rStyle").and_then(|x| x.attr("val")) {
                if ctx.styles.is_code_char(rs) {
                    f.code = true;
                }
            }
        }
        for c in e.child_elements() {
            if c.is(NS_W, "rPr") {
                continue;
            }
            if c.is(NS_W, "t") {
                push_text(out, &c.direct_text(), f);
            } else if c.is(NS_W, "tab") {
                push_text(out, "\t", f);
            } else if c.is(NS_W, "br") || c.is(NS_W, "cr") {
                out.push(Inline::Break);
            } else if c.is(NS_W, "noBreakHyphen") {
                push_text(out, "-", f);
            } else if c.is(NS_W, "drawing") {
                if let Some(img) = image_inline(c, ctx, &run_loc) {
                    out.push(img);
                }
            } else if c.is(NS_W, "footnoteReference") || c.is(NS_W, "endnoteReference") {
                ctx.report.add(
                    DegradationKind::Footnote,
                    run_loc.clone(),
                    "脚注/尾注引用未转 md（正文中的标记已丢弃）",
                );
            } else if c.is(NS_W, "fldChar") || c.is(NS_W, "instrText") {
                ctx.report.add(
                    DegradationKind::Field,
                    run_loc.clone(),
                    "域（fldChar/instrText）未转 md；域结果文本若存在则保留",
                );
            } else if c.is(NS_W, "sym") {
                if let Some(ch) = c
                    .attr("char")
                    .and_then(|v| u32::from_str_radix(v, 16).ok())
                    .and_then(char::from_u32)
                {
                    push_text(out, &ch.to_string(), f);
                }
            }
        }
        return;
    }
    if e.is(NS_W, "hyperlink") {
        let url = e
            .attr_ns(NS_R, "id")
            .and_then(|id| ctx.rels.get(id))
            .cloned()
            .unwrap_or_default();
        let mut inner = Vec::new();
        for c in e.child_elements() {
            walk_inline(c, fmt, &mut inner, ctx);
        }
        let inner = normalize_inlines(inner);
        if !inner.is_empty() {
            if url.is_empty() {
                out.extend(inner);
            } else {
                out.push(Inline::Link { text: inner, url });
            }
        }
        return;
    }
    if e.is(NS_W, "del") {
        let loc = ctx.loc().to_string();
        ctx.report.add(
            DegradationKind::Revision,
            loc,
            "修订删除内容（w:del）未转 md",
        );
        return;
    }
    if e.is(NS_W, "ins")
        || e.is(NS_W, "smartTag")
        || e.is(NS_W, "sdt")
        || e.is(NS_W, "sdtContent")
        || e.is(NS_W, "customXml")
    {
        for c in e.child_elements() {
            walk_inline(c, fmt, out, ctx);
        }
        return;
    }
    if e.is(NS_W, "fldSimple") {
        let loc = ctx.loc().to_string();
        ctx.report.add(
            DegradationKind::Field,
            loc,
            "简单域（fldSimple）只保留可见文本",
        );
        for c in e.child_elements() {
            walk_inline(c, fmt, out, ctx);
        }
        return;
    }
    if e.is(NS_W, "bookmarkStart") || e.is(NS_W, "bookmarkEnd") || e.is(NS_W, "proofErr") {
        return;
    }
    if e.is(NS_W, "commentRangeStart") || e.is(NS_W, "commentReference") {
        let loc = ctx.loc().to_string();
        ctx.report.add(DegradationKind::UnsupportedContent, loc, "批注未转 md");
        return;
    }
    // 其他容器：继续向下找 run，避免漏文本。
    for c in e.child_elements() {
        walk_inline(c, fmt, out, ctx);
    }
}

fn on(el: &Element) -> bool {
    match el.attr("val") {
        None => true,
        Some(v) => !matches!(v, "0" | "false" | "off" | "none"),
    }
}

fn push_text(out: &mut Vec<Inline>, text: &str, fmt: RunFmt) {
    if text.is_empty() {
        return;
    }
    if fmt.code {
        out.push(Inline::Code(text.to_string()));
        return;
    }
    let mut node = Inline::Text(text.to_string());
    if fmt.strike {
        node = Inline::Strike(vec![node]);
    }
    if fmt.italic {
        node = Inline::Em(vec![node]);
    }
    if fmt.bold {
        node = Inline::Strong(vec![node]);
    }
    out.push(node);
}

#[derive(Clone, Copy)]
enum WrapKind {
    Strong,
    Em,
    Strike,
}

fn normalize_inlines(inlines: Vec<Inline>) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::new();
    for i in inlines {
        match i {
            Inline::Strong(v) => merge_wrapped(&mut out, normalize_inlines(v), WrapKind::Strong),
            Inline::Em(v) => merge_wrapped(&mut out, normalize_inlines(v), WrapKind::Em),
            Inline::Strike(v) => merge_wrapped(&mut out, normalize_inlines(v), WrapKind::Strike),
            Inline::Text(t) => {
                if t.is_empty() {
                    continue;
                }
                if let Some(Inline::Text(prev)) = out.last_mut() {
                    prev.push_str(&t);
                } else {
                    out.push(Inline::Text(t));
                }
            }
            other => out.push(other),
        }
    }
    out
}

fn merge_wrapped(out: &mut Vec<Inline>, inner: Vec<Inline>, kind: WrapKind) {
    if inner.is_empty() {
        return;
    }
    let same = matches!(
        (&out.last(), kind),
        (Some(Inline::Strong(_)), WrapKind::Strong)
            | (Some(Inline::Em(_)), WrapKind::Em)
            | (Some(Inline::Strike(_)), WrapKind::Strike)
    );
    if same {
        if let Some(last) = out.last_mut() {
            let prev = match last {
                Inline::Strong(v) | Inline::Em(v) | Inline::Strike(v) => v,
                _ => unreachable!(),
            };
            let mut combined = std::mem::take(prev);
            combined.extend(inner);
            *prev = normalize_inlines(combined);
            return;
        }
    }
    out.push(match kind {
        WrapKind::Strong => Inline::Strong(inner),
        WrapKind::Em => Inline::Em(inner),
        WrapKind::Strike => Inline::Strike(inner),
    });
}

fn image_inline(drawing: &Element, ctx: &mut WalkCtx<'_>, run_loc: &str) -> Option<Inline> {
    let blip = drawing.descendants(NS_A, "blip").into_iter().next()?;
    let embed = blip.attr_ns(NS_R, "embed").or_else(|| blip.attr("embed"))?;
    let target = ctx.rels.get(embed).cloned().unwrap_or_else(|| embed.to_string());
    let doc_pr = drawing.descendants(NS_WP, "docPr").into_iter().next();
    let descr = doc_pr.and_then(|d| d.attr("descr")).unwrap_or("");
    let title = doc_pr.and_then(|d| d.attr("title")).unwrap_or("");
    let name = doc_pr.and_then(|d| d.attr("name")).unwrap_or("图片");
    let src = if descr.is_empty() { target.as_str() } else { descr };
    let alt = if title.is_empty() {
        if name.is_empty() { "图片" } else { name }
    } else {
        title
    };
    ctx.report.add(
        DegradationKind::Image,
        run_loc.to_string(),
        format!("丢图：图片二进制未导出（md 无媒体文件），只留 ![]({src}) 引用"),
    );
    Some(Inline::Image { alt: alt.to_string(), src: src.to_string() })
}

// ---------------------------------------------------------------------------
// tables
// ---------------------------------------------------------------------------

fn parse_table(tbl: &Element, ctx: &mut WalkCtx<'_>) -> Option<Table> {
    ctx.table_no += 1;
    let tno = ctx.table_no;
    let grid = tbl.child(NS_W, "tblGrid");
    let widths: Vec<u64> = grid
        .map(|g| {
            g.children_named(NS_W, "gridCol")
                .filter_map(|c| c.attr("w").and_then(|v| v.parse::<u64>().ok()))
                .collect()
        })
        .unwrap_or_default();
    if widths.len() > 1 {
        let first = widths[0];
        if widths.iter().any(|w| *w != first) {
            ctx.report.add(
                DegradationKind::ColumnWidth,
                format!("表 {tno}"),
                format!("列宽无法表达：各列宽度不一致 {widths:?}，md 管道表不保留列宽"),
            );
        }
    }

    let trs: Vec<&Element> = tbl.children_named(NS_W, "tr").collect();
    if trs.is_empty() {
        ctx.report.add(
            DegradationKind::UnsupportedContent,
            format!("表 {tno}"),
            "空表格（无 w:tr），已跳过",
        );
        return None;
    }
    let mut cols = widths.len();
    if cols == 0 {
        cols = trs
            .iter()
            .map(|tr| tr.children_named(NS_W, "tc").count())
            .max()
            .unwrap_or(0);
    }
    if cols == 0 {
        ctx.report.add(
            DegradationKind::UnsupportedContent,
            format!("表 {tno}"),
            "表格无单元格，已跳过",
        );
        return None;
    }

    let mut rows: Vec<Vec<Vec<Inline>>> = Vec::new();
    let mut aligns: Vec<Align> = vec![Align::None; cols];
    for (ri, tr) in trs.iter().enumerate() {
        let mut row: Vec<Vec<Inline>> = Vec::new();
        let mut ci = 0usize;
        for tc in tr.children_named(NS_W, "tc") {
            let tcpr = tc.child(NS_W, "tcPr");
            let span = tcpr
                .and_then(|p| p.child(NS_W, "gridSpan"))
                .and_then(|g| g.attr("val"))
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(1)
                .max(1);
            let vmerge = tcpr
                .and_then(|p| p.child(NS_W, "vMerge"))
                .map(|v| v.attr("val").unwrap_or("continue").to_string());
            let cell_loc = format!("表 {tno} 第 {} 行第 {} 列", ri + 1, ci + 1);
            if span > 1 {
                ctx.report.add(
                    DegradationKind::MergedCell,
                    cell_loc.clone(),
                    format!("表格合并单元格无法表达：横向跨 {span} 列降级为文本，只保留首格文本、其余列补空"),
                );
            }
            if let Some(v) = &vmerge {
                ctx.report.add(
                    DegradationKind::VerticalMerge,
                    cell_loc.clone(),
                    format!("纵向合并（vMerge={v}）无法表达：md 无合并语义，按单元格文本/空格处理"),
                );
            }

            let (mut cell, align) = parse_cell(tc, ctx, &cell_loc);
            if ri == 0 && ci < cols {
                aligns[ci] = align;
            }
            if vmerge.as_deref() == Some("continue") {
                cell = Vec::new();
            }
            if cell.is_empty() {
                cell = vec![Inline::Text(String::new())];
            }
            row.push(cell);
            for _ in 1..span {
                row.push(vec![Inline::Text(String::new())]);
                ci += 1;
            }
            ci += 1;
        }
        if row.len() < cols {
            row.resize(cols, vec![Inline::Text(String::new())]);
        } else if row.len() > cols {
            row.truncate(cols);
        }
        rows.push(row);
    }
    if rows.is_empty() {
        return None;
    }
    let header = rows.remove(0);
    Some(Table { align: aligns, header, rows })
}

fn parse_cell(tc: &Element, ctx: &mut WalkCtx<'_>, cell_loc: &str) -> (Vec<Inline>, Align) {
    // 单元格里的 run 单独编号：位置写"第几段第几个 run"会指回表格块，用户找不到。
    ctx.enter(cell_loc.to_string());
    let mut paragraphs: Vec<Vec<Inline>> = Vec::new();
    let mut nested_text: Vec<String> = Vec::new();
    let mut align = Align::None;

    for c in tc.child_elements() {
        if c.is(NS_W, "p") {
            let mut inl = Vec::new();
            for run in c.child_elements() {
                if run.is(NS_W, "pPr") {
                    continue;
                }
                walk_inline(run, RunFmt::default(), &mut inl, ctx);
            }
            let inl = normalize_inlines(inl);
            if align == Align::None {
                if let Some(jc) = c
                    .child(NS_W, "pPr")
                    .and_then(|p| p.child(NS_W, "jc"))
                    .and_then(|j| j.attr("val"))
                {
                    align = match jc {
                        "center" => Align::Center,
                        "right" | "end" => Align::Right,
                        "left" | "start" => Align::Left,
                        _ => Align::None,
                    };
                }
            }
            paragraphs.push(inl);
        } else if c.is(NS_W, "tbl") {
            let loc = ctx.loc().to_string();
            ctx.report.add(
                DegradationKind::NestedTable,
                loc,
                "嵌套表格无法表达：已拍平为单元格内文本",
            );
            let mut texts = Vec::new();
            collect_table_text(c, &mut texts, ctx);
            nested_text.push(texts.join(" "));
        } else if c.is(NS_W, "sdt") {
            if let Some(content) = c.child(NS_W, "sdtContent") {
                for p in content.children_named(NS_W, "p") {
                    let mut inl = Vec::new();
                    for run in p.child_elements() {
                        if run.is(NS_W, "pPr") {
                            continue;
                        }
                        walk_inline(run, RunFmt::default(), &mut inl, ctx);
                    }
                    paragraphs.push(normalize_inlines(inl));
                }
            }
        }
    }

    if paragraphs.iter().filter(|p| !md::plain_text(p).trim().is_empty()).count() > 1 {
        let loc = ctx.loc().to_string();
        ctx.report.add(
            DegradationKind::MultiLineCell,
            loc,
            "单元格含多个段落，md 中用 <br> 连接",
        );
    }

    let non_empty: Vec<&Vec<Inline>> = paragraphs
        .iter()
        .filter(|p| !md::plain_text(p).trim().is_empty())
        .collect();
    let mut out: Vec<Inline> = match non_empty.len() {
        0 => Vec::new(),
        1 => non_empty[0].clone(),
        _ => {
            let joined = non_empty
                .iter()
                .map(|p| md::plain_text(p).trim().to_string())
                .collect::<Vec<_>>()
                .join("<br>");
            vec![Inline::Text(joined)]
        }
    };
    if !nested_text.is_empty() {
        let mut text = md::plain_text(&out);
        if !text.is_empty() {
            text.push_str("<br>");
        }
        text.push_str(&nested_text.join(" "));
        out = vec![Inline::Text(text)];
    }
    // 去掉首尾空文本，避免 md 表格出现无意义空白
    while matches!(out.last(), Some(Inline::Text(t)) if t.is_empty()) {
        out.pop();
    }
    (out, align)
}

fn collect_table_text(tbl: &Element, out: &mut Vec<String>, ctx: &mut WalkCtx<'_>) {
    for tr in tbl.children_named(NS_W, "tr") {
        for tc in tr.children_named(NS_W, "tc") {
            for p in tc.children_named(NS_W, "p") {
                let mut inl = Vec::new();
                for run in p.child_elements() {
                    walk_inline(run, RunFmt::default(), &mut inl, ctx);
                }
                let text = md::plain_text(&normalize_inlines(inl));
                if !text.trim().is_empty() {
                    out.push(text.trim().to_string());
                }
            }
            for nested in tc.children_named(NS_W, "tbl") {
                collect_table_text(nested, out, ctx);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// assemble
// ---------------------------------------------------------------------------

fn assemble(items: Vec<Classified>) -> Vec<Block> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < items.len() {
        match &items[i] {
            Classified::Empty => {
                i += 1;
            }
            Classified::Heading(level, inlines) => {
                out.push(Block::Heading { level: *level, inlines: inlines.clone() });
                i += 1;
            }
            Classified::Hr => {
                out.push(Block::ThematicBreak);
                i += 1;
            }
            Classified::Table(t) => {
                out.push(Block::Table(t.clone()));
                i += 1;
            }
            Classified::Paragraph(inlines, quote) => {
                if *quote {
                    let mut inner = Vec::new();
                    while i < items.len() {
                        match &items[i] {
                            Classified::Paragraph(v, true) => {
                                if !md::plain_text(v).trim().is_empty() {
                                    inner.push(Block::Paragraph(v.clone()));
                                }
                                i += 1;
                            }
                            Classified::Empty => i += 1,
                            _ => break,
                        }
                    }
                    if !inner.is_empty() {
                        out.push(Block::Quote(inner));
                    }
                } else {
                    if !md::plain_text(inlines).trim().is_empty() {
                        out.push(Block::Paragraph(inlines.clone()));
                    }
                    i += 1;
                }
            }
            Classified::Code { .. } => {
                let mut lines = Vec::new();
                let mut lang = String::new();
                while i < items.len() {
                    match &items[i] {
                        Classified::Code { lang: l, lines: ls } => {
                            if lang.is_empty() {
                                lang = l.clone();
                            }
                            lines.extend(ls.iter().cloned());
                            i += 1;
                        }
                        Classified::Empty => i += 1,
                        _ => break,
                    }
                }
                // 去掉首尾空行（Word 段落尾部的空行不是内容）
                while lines.first().is_some_and(|l| l.is_empty()) {
                    lines.remove(0);
                }
                while lines.last().is_some_and(|l| l.is_empty()) {
                    lines.pop();
                }
                if !lines.is_empty() {
                    out.push(Block::CodeBlock { lang, lines });
                }
            }
            Classified::List { ordered, quote, .. } => {
                let ordered0 = *ordered;
                let quote0 = *quote;
                let mut list_items = Vec::new();
                let mut start = 1u64;
                while i < items.len() {
                    match &items[i] {
                        Classified::List { ordered, level, start: s, inlines, quote } => {
                            if *ordered != ordered0 || *quote != quote0 {
                                break;
                            }
                            if list_items.is_empty() {
                                start = *s;
                            }
                            list_items.push(ListItem { level: *level as usize, inlines: inlines.clone() });
                            i += 1;
                        }
                        Classified::Empty => i += 1,
                        _ => break,
                    }
                }
                let list = Block::List { ordered: ordered0, start, items: list_items };
                if quote0 {
                    out.push(Block::Quote(vec![list]));
                } else {
                    out.push(list);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_merges_same_wrapper() {
        let v = vec![
            Inline::Strong(vec![Inline::Text("a".into())]),
            Inline::Strong(vec![Inline::Text("b".into())]),
            Inline::Em(vec![Inline::Text("c".into())]),
        ];
        assert_eq!(normalize_inlines(v), vec![Inline::Strong(vec![Inline::Text("ab".into())]), Inline::Em(vec![Inline::Text("c".into())])]);
    }

    #[test]
    fn styles_heading_and_code() {
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:pPr><w:outlineLvl w:val="1"/></w:pPr></w:style>
          <w:style w:type="paragraph" w:styleId="CodeLang-rust"><w:name w:val="Code rust"/></w:style>
          <w:style w:type="character" w:styleId="CodeChar"><w:name w:val="Code Char"/></w:style>
        </w:styles>"#;
        let doc = xml::parse(xml).unwrap();
        let s = Styles::parse(&doc.root);
        assert_eq!(s.heading_level("Heading2"), Some(2));
        assert_eq!(s.code_lang("CodeLang-rust"), Some("rust".into()));
        assert!(s.is_code_char("CodeChar"));
    }
}
