//! 命令 → 命令行形态的映射：位置参数表 + 从 `CommandSpec::params_schema` 生成的参数说明。
//!
//! **不手写维护命令清单**：命令名 / 中文标题 / 危险级 / 参数都来自 `CommandId::ALL`。

use orditex_core::{CommandId, Danger};

/// schema 里的一个参数。
#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    /// 类型原文：`string` / `int` / `bool` / `1..6` / `doc|folder` …
    pub ty: String,
    pub optional: bool,
    pub desc: &'static str,
}

/// 参数的中文说明（只补说明，不补参数本身）。
pub fn param_desc(name: &str) -> &'static str {
    match name {
        "path" => "文档路径（相对工程根或相对当前目录）",
        "range" => "区间锚点，如 L12:3-L12:18",
        "at" => "位置锚点，如 L12:3 / byte:1024 / after:某句 / end",
        "text" => "文本内容；取 `-` 时读 stdin",
        "from" => "来源文件；取 `-` 时读 stdin",
        "to" => "目标路径",
        "expect_hash" => "调用方声明的当前内容 hash（FNV-1a 16 位十六进制）；不符即退出码 3",
        "context" => "上下文行数",
        "level" => "标题层级 1..6",
        "lang" => "代码块语言标记",
        "url" => "链接地址",
        "rows" => "表格行数",
        "cols" => "表格列数",
        "dir" => "工程目录",
        "title" => "标题 / 名称",
        "parent" => "父节点路径（空串表示工程根）",
        "kind" => "节点类型：doc 或 folder",
        "index" => "目标序号（0 起）",
        "label" => "标签 / 快照备注（节点：卷 / 线标签，空串清空）",
        "status" => "文档状态：draft / revising / final（也认 草稿 / 修订 / 定稿）；空串清空",
        "synopsis" => "摘要（可多行；取 `-` 读 stdin；空串清空）",
        "keywords" => "关键词：逗号 / 顿号 / 空格分隔，可重复给多次 --keywords；全空清空",
        "on" => "true / false",
        "query" => "查询串",
        "regex" => "按正则解释（子集：. ^ $ * + ? [] \\d \\w \\s，无分组与分支）",
        "limit" => "条数上限",
        "interval_ms" => "监听轮询间隔（毫秒）",
        "settle_ms" => "变化后静置多久再确认（毫秒）；把一次保存的多段状态合成一条事件",
        "root" => "搜索 / 监听的根目录",
        "dry_run" => "只报告不写盘",
        "target" => "导出目标格式：md / docx / html / plain",
        "out" => "输出文件路径",
        "preset" => "编译预设名（project.json 的 presets）",
        "id" => "快照 id",
        "json_lines" => "JSON Lines 输出",
        _ => "",
    }
}

/// 从 schema 片段解析参数（保序：手写解析，不用 serde_json 的字母序 Map）。
pub fn params(id: CommandId) -> Vec<Param> {
    let raw = id.spec().params_schema.trim();
    let body = raw.trim_start_matches('{').trim_end_matches('}');
    let mut out = Vec::new();
    for piece in body.split(',') {
        let piece = piece.trim();
        if piece.is_empty() {
            continue;
        }
        let Some((k, v)) = piece.split_once(':') else { continue };
        let name = k.trim().trim_matches('"').to_string();
        if name.is_empty() {
            continue;
        }
        let ty_raw = v.trim().trim_matches('"').to_string();
        let optional = ty_raw.ends_with('?');
        let ty = ty_raw.trim_end_matches('?').to_string();
        out.push(Param { desc: param_desc(&name), name, ty, optional });
    }
    out
}

/// 位置参数（按顺序绑定到 params 里的名字）。空表表示全部走 `--flag`。
pub fn positionals(id: CommandId) -> &'static [&'static str] {
    match id.spec().id {
        "doc.read" | "doc.stat" | "doc.patch" | "doc.insert" | "doc.delete" | "doc.write"
        | "doc.save" | "doc.save_as" | "doc.close" => &["path"],
        "fmt.bold" | "fmt.italic" | "fmt.strike" | "fmt.inline_code" | "fmt.heading"
        | "fmt.list_bullet" | "fmt.list_ordered" | "fmt.quote" | "fmt.code_block" | "fmt.link"
        | "fmt.table" | "fmt.clear" => &["path"],
        "proj.new" => &["dir"],
        "proj.open" => &["dir"],
        "proj.info" => &["dir"],
        "node.create" => &["parent"],
        "node.rename" | "node.move" | "node.reorder" | "node.delete" | "node.meta.get"
        | "node.meta.set" | "node.favorite" => &["path"],
        "search" => &["query"],
        "replace" => &["query"],
        "snapshot.create" | "snapshot.list" => &["path"],
        "snapshot.diff" | "snapshot.restore" => &["path", "id"],
        "export" => &["path", "out"],
        "gui.open" => &["path"],
        "gui.status" => &[],
        "watch" => &["root"],
        _ => &[],
    }
}

/// 位置参数是否为必填（由 schema 的 `?` 推断）。
pub fn positional_required(id: CommandId, param: &str) -> bool {
    params(id)
        .into_iter()
        .find(|p| p.name == param)
        .map(|p| !p.optional)
        .unwrap_or(false)
}

/// 该命令是否声明了 `expect_hash` 参数。
pub fn declares_expect_hash(id: CommandId) -> bool {
    params(id).iter().any(|p| p.name == "expect_hash")
}

/// 守卫是否强制 `--expect-hash`。
///
/// 契约说「L2 必须 expect_hash + yes」。唯一例外是 `replace`：它一次改多个文件，
/// 没有单一 hash 可声明，因此只要求 `--yes`（并且建议先 `--dry-run`）。
pub fn requires_hash(id: CommandId) -> bool {
    id.danger() == orditex_core::Danger::Irreversible && id.spec().id != "replace"
}

/// 用法行：`orditex-cli doc.patch <path> --range <range> --text <text> [--expect-hash <hash>]`
pub fn usage(id: CommandId) -> String {
    let mut s = format!("orditex-cli {}", id.spec().id);
    let pos = positionals(id);
    let ps = params(id);
    for p in &ps {
        if pos.contains(&p.name.as_str()) {
            if p.optional {
                s.push_str(&format!(" [<{}>]", p.name));
            } else {
                s.push_str(&format!(" <{}>", p.name));
            }
        }
    }
    for p in &ps {
        if pos.contains(&p.name.as_str()) {
            continue;
        }
        // --dry-run / --yes / --json 是通用旗标，统一在末尾出现一次
        if matches!(p.name.as_str(), "dry_run" | "json" | "yes") {
            continue;
        }
        let flag = p.name.replace('_', "-");
        let body = match p.ty.as_str() {
            "bool" | "dry_run" => format!("--{flag}"),
            _ => format!("--{flag} <{}>", p.ty),
        };
        if p.optional {
            s.push_str(&format!(" [{body}]"));
        } else {
            s.push_str(&format!(" {body}"));
        }
    }
    s.push_str(" [--json] [--dry-run] [--yes]");
    s
}

/// 单条命令的 `--help`。
pub fn command_help(id: CommandId) -> String {
    let spec = id.spec();
    let mut s = String::new();
    s.push_str(&format!("{}  {} / {}\n", spec.id, spec.title_zh, spec.title_en));
    s.push_str(&format!("危险级：{}\n", spec.danger.label()));
    s.push_str(&format!("用法：{}\n", usage(id)));
    let pos = positionals(id);
    let ps = params(id);
    let mut rows: Vec<(String, String, String, &'static str)> = Vec::new();
    for p in &ps {
        let flag = if pos.contains(&p.name.as_str()) {
            format!("<{}>", p.name)
        } else {
            format!("--{}", p.name.replace('_', "-"))
        };
        let ty = if p.ty.is_empty() { "bool".to_string() } else { p.ty.clone() };
        // bool 旗标都有默认值，不标"必填"（schema 里不带 ? 是给 MCP 用的）
        let need = if p.optional || ty == "bool" { "可选" } else { "必填" };
        rows.push((flag, ty, need.to_string(), p.desc));
    }
    if !rows.is_empty() {
        s.push_str("参数：\n");
        let w = rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(4);
        for (flag, ty, need, desc) in rows {
            s.push_str(&format!(
                "  {flag:<w$}  {ty:<18}  {need}  {desc}\n",
                w = w,
                ty = ty,
                need = need,
                desc = desc
            ));
        }
    }
    if spec.danger == Danger::Irreversible {
        if requires_hash(id) {
            s.push_str("守卫：L2 不可逆 —— 必须 --expect-hash <hash> 且 --yes；写前强制快照。\n");
        } else {
            s.push_str(
                "守卫：L2 不可逆（多目标）—— 必须 --yes；没有单一 hash 可声明，先 --dry-run 看范围。\n",
            );
        }
    } else if spec.danger == Danger::Reversible {
        s.push_str("守卫：L1 可逆 —— 写前自动快照；--expect-hash 可选。\n");
    } else {
        s.push_str("守卫：L0 只读 —— 无副作用。\n");
    }
    s.push_str("通用旗标：--json 机器可读 / --dry-run 只报告 / --yes 确认 / --expect-hash 内容校验\n");
    s
}

/// 退出码表（契约 04）。
pub const EXIT_TABLE: &[(i32, &str, &str)] = &[
    (0, "ok", "成功"),
    (1, "general", "参数错 / 内部错误"),
    (2, "not_found", "路径 / 锚点 / 命令不存在"),
    (3, "hash_mismatch", "expect_hash 与当前内容不符（或 L2 未给 hash）"),
    (4, "locked", "目标被 GUI 或另一进程持有写锁"),
    (5, "permission_denied", "只读文件 / 无权限"),
    (6, "unsupported_format", "扩展名不支持"),
    (7, "conflict", "冲突无法自动解决（如目标已存在）"),
    (8, "out_of_range", "偏移 / 行列越界"),
    (9, "read_only", "文档以只读模式打开（大文件默认只读）"),
];

/// 全局 `--help`：从 `CommandId::ALL` 生成，一条不少。
pub fn global_help() -> String {
    let mut s = String::new();
    s.push_str("orditex-cli —— orditex 的 CLI（agent 驱动编辑器的入口）\n\n");
    s.push_str("用法：orditex-cli <命令> [参数...] [--json]\n");
    s.push_str("      orditex-cli commands [--json]     列出全部命令\n");
    s.push_str("      orditex-cli <命令> --help         查看某条命令的参数\n");
    s.push_str("      orditex-cli audit [--date D]      读审计日志\n");
    s.push_str("\n表外命令（不属于 42 条动作；各自 --help 看详情）：\n");
    s.push_str("  trash.list                列出回收站条目（id / 原路径 / 删除时间 / 大小）\n");
    s.push_str("  trash.restore <id>        从回收站恢复（冲突默认拒绝；--as-new-name 自动换名）\n");
    s.push_str("  trash.delete <id> --yes   永久删除回收站单条（不可逆，必须 --yes 或 --force）\n");
    s.push_str("  trash.empty --yes         清空回收站（不可逆，必须 --yes 或 --force）\n");
    s.push_str("  archive.list              列出归档区文档（归档路径 / 原路径）\n");
    s.push_str("  archive.restore <path>    归档还原：移回原相对路径、清 archived 标记\n\n");
    s.push_str("  compile [--dir D] ...     成稿 Compile：按 Binder 顺序合成 md/docx/html + 字数汇总（compile --help）\n");
    s.push_str("  stats.show [--dir D]      写作统计：今日已写 / 各目标 / 当前章 / 逐章字数表（stats.show --help）\n");
    s.push_str("  stats.goal --daily N ...  设写作目标：--daily / --session / --chapter（0 = 清除；未给的项保持原值）\n");
    s.push_str("  stats.record --rel R --words N   上报一次字数（工具 / 测试用；口径同编辑器增量）\n\n");
    s.push_str("  saved.list / saved.add / saved.remove / saved.rename / saved.run   保存的搜索（.orditex/saved-searches.json；saved --help）\n");
    s.push_str("  saved.favorite.list / .add / .remove / .toggle                  收藏文档（.orditex/favorites.json；saved --help）\n\n");
    s.push_str(&format!("命令（{} 条，来自 CommandId::ALL）：\n", CommandId::ALL.len()));
    for id in CommandId::ALL {
        let spec = id.spec();
        s.push_str(&format!(
            "  {:<16} {:<8} {}\n",
            spec.id,
            spec.danger.label(),
            spec.title_zh
        ));
    }
    s.push_str("\n危险分级：L0 只读 / L1 可逆（自动快照）/ L2 不可逆（--expect-hash + --yes + 强制快照）\n");
    s.push_str("退出码：\n");
    for (code, slug, what) in EXIT_TABLE {
        s.push_str(&format!("  {code} {slug:<18} {what}\n"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_has_a_usage_line() {
        for id in CommandId::ALL {
            let id = *id;
            let ps = params(id);
            assert!(!usage(id).starts_with("orditex-cli  "));
            if !ps.is_empty() {
                assert!(!usage(id).is_empty());
            }
        }
    }

    #[test]
    fn doc_patch_signature() {
        let id = CommandId::DocPatch;
        let names: Vec<String> = params(id).into_iter().map(|p| p.name).collect();
        assert_eq!(names, vec!["path", "range", "text", "expect_hash"]);
        assert_eq!(positionals(id), &["path"]);
        assert!(usage(id).contains("--range <string>"));
    }

    #[test]
    fn irreversible_commands_with_hash_field_are_detected() {
        for id in CommandId::ALL {
            let id = *id;
            if id.danger() == Danger::Irreversible {
                let names: Vec<String> = params(id).into_iter().map(|p| p.name).collect();
                if names.contains(&"expect_hash".to_string()) {
                    assert!(declares_expect_hash(id), "{}", id.spec().id);
                }
            }
        }
    }

    #[test]
    fn global_help_lists_every_command() {
        let h = global_help();
        for id in CommandId::ALL {
            assert!(h.contains(id.spec().id), "帮助里缺 {}", id.spec().id);
        }
    }

    #[test]
    fn every_command_help_lists_its_params() {
        for id in CommandId::ALL {
            let id = *id;
            let h = command_help(id);
            assert!(h.contains(id.spec().id));
            for p in params(id) {
                let flag = if positionals(id).contains(&p.name.as_str()) {
                    p.name.clone()
                } else {
                    format!("--{}", p.name.replace('_', "-"))
                };
                assert!(h.contains(&flag), "{} 的帮助里缺参数 {flag}", id.spec().id);
            }
        }
    }

    #[test]
    fn only_replace_is_l2_without_hash() {
        let no_hash: Vec<&str> = CommandId::ALL
            .iter()
            .filter(|id| id.danger() == Danger::Irreversible && !requires_hash(**id))
            .map(|id| id.spec().id)
            .collect();
        // 只有 replace（多目标）豁免 hash；其余 L2 一律要求。
        // 注：`node.delete` 的 schema 片段里没写 expect_hash（P0 契约的小缺口），CLI 仍然强制。
        assert_eq!(no_hash, vec!["replace"]);
    }

    #[test]
    fn forty_two_commands() {
        assert_eq!(CommandId::ALL.len(), 42, "契约里的命令表就是 42 条");
    }
}