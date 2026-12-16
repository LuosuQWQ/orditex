//! 测试与基准共用的脚手架。临时目录只落在 `work/index-test/` 下（沙箱限制）。
#![allow(dead_code)]

use std::path::{Path, PathBuf};

use orditex_index::{Index, IndexOptions};

pub fn work_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../work/index-test")
}

/// 干净的空工程目录。
pub fn fresh(name: &str) -> PathBuf {
    let p = work_root().join(name);
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

pub fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(p, text).unwrap();
}

pub fn read(root: &Path, rel: &str) -> String {
    let p = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
    std::fs::read_to_string(p).unwrap()
}

pub fn index_path(root: &Path, rel: &str) -> PathBuf {
    root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR))
}

pub fn open(root: &Path) -> Index {
    Index::open(root).unwrap()
}

pub fn open_with(root: &Path, opts: IndexOptions) -> Index {
    Index::open_with(root, opts).unwrap()
}

// ------------------------------------------------------------------ 语料

const P1: &[&str] = &[
    "海风从窗缝里挤进来，把桌上的稿纸吹得哗啦响。",
    "他说这句话的时候，眼睛一直看着门外，好像在等什么人。",
    "那年夏天的雨下得格外久，屋檐下积了一层薄薄的水洼。",
    "她把笔搁下，想了想，又拿起来，在纸角写了一行小字。",
    "窗外的梧桐叶子落了一地，踩上去有细碎的响声。",
    "桌上摊着一本旧笔记，边角已经卷起来了。",
    "路灯亮起来的时候，整条街都变得很安静。",
    "他记得那天的时间是下午四点二十三分。",
];

const P2: &[&str] = &[
    "The harbor was quiet that morning, and nobody was waiting there.",
    "She wrote the sentence again, then crossed it out twice.",
    "A cold wind came through the door and lifted the paper from the table.",
    "Nobody could explain why the clock in the hall had stopped at four.",
    "He counted the steps out loud, then counted them again.",
    "The letter arrived later than anyone expected, and it changed nothing.",
];

const RARE: &str = "谜语人";
const COMMON: &str = "时间";

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        let i = (self.next() % v.len() as u64) as usize;
        &v[i]
    }
}

/// 生成（或复用）一批小文件组成的语料工程。
///
/// 每篇约 400~700 字节，混排中英文；`RARE` 落在每三篇中的一篇，`COMMON` 几乎每篇都有。
pub fn corpus(name: &str, files: usize, seed: u64) -> PathBuf {
    let root = work_root().join(name);
    let marker = root.join(".corpus.json");
    let want = format!("{{\"files\":{files},\"seed\":{seed},\"version\":1}}");
    if let Ok(got) = std::fs::read_to_string(&marker) {
        if got.trim() == want {
            return root;
        }
    }
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut rng = Rng(seed | 1);
    let dirs = [
        "第一卷", "第二卷", "第三卷", "第四卷", "第五卷", "第六卷", "第七卷", "第八卷", "第九卷", "第十卷",
    ];
    for i in 0..files {
        let dir = dirs[i % dirs.len()];
        let mut text = String::with_capacity(720);
        text.push_str(&format!("# 第 {i} 篇\n\n"));
        for k in 0..3 {
            text.push_str(rng.pick(P1));
            if k == 1 && i % 3 == 0 {
                text.push_str(RARE);
                text.push('。');
            }
            if k == 0 {
                text.push_str(COMMON);
            }
            text.push('\n');
        }
        text.push('\n');
        for _ in 0..2 {
            text.push_str(rng.pick(P2));
            text.push(' ');
        }
        text.push_str("\n\n");
        write(&root, &format!("{dir}/篇-{i:06}.md"), &text);
    }
    std::fs::write(&marker, want).unwrap();
    root
}
