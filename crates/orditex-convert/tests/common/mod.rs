//! 测试公用件：自带 SHA-256（避免再拉一个 dev 依赖），以及 docx 包内逐条比对。

#![allow(dead_code)]

/// 标准 SHA-256。只在测试里用，故不追求速度。
pub fn sha256(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ ((!v[4]) & v[6]);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v[7] = v[6];
            v[6] = v[5];
            v[5] = v[4];
            v[4] = v[3].wrapping_add(t1);
            v[3] = v[2];
            v[2] = v[1];
            v[1] = v[0];
            v[0] = t1.wrapping_add(t2);
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

/// 工区根目录（本 crate 的 ../..）。
pub fn workspace_root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// 临时目录：只允许建在 work/convert-test 下（项目硬约束）。
pub fn scratch_dir(tag: &str) -> std::path::PathBuf {
    let dir = workspace_root().join("work/convert-test").join(tag);
    std::fs::create_dir_all(&dir).expect("建临时目录失败");
    dir
}

pub fn read_reference_docx(name: &str) -> Vec<u8> {
    let path = workspace_root().join("data").join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("读 {} 失败：{e}", path.display()))
}

/// 一个 docx 包的快照：条目名顺序 + 每条解压后内容的 sha256。
pub fn snapshot(data: &[u8]) -> Vec<(String, String, usize)> {
    let names = orditex_convert::docx::pkg::entry_names(data).expect("列 zip 条目");
    names
        .into_iter()
        .map(|n| {
            let bytes = orditex_convert::docx::pkg::read_entry(data, &n)
                .expect("读 zip 条目")
                .unwrap_or_else(|| panic!("条目 {n} 突然不见了"));
            (n, sha256(&bytes), bytes.len())
        })
        .collect()
}

/// 替换若干条目，其余原文照抄（造测试夹具用）。
/// 换 styles.xml 也得走这里：编号常常挂在段落样式上，只改 document.xml 测不到那条链。
pub fn rebuild_with_entries(data: &[u8], replacements: &[(&str, &str)]) -> Vec<u8> {
    let names = orditex_convert::docx::pkg::entry_names(data).expect("列 zip 条目");
    let mut entries = Vec::new();
    let mut done: Vec<&str> = Vec::new();
    for n in names {
        let bytes = orditex_convert::docx::pkg::read_entry(data, &n).unwrap().unwrap();
        match replacements.iter().find(|(name, _)| *name == n) {
            Some((name, text)) => {
                entries.push((n.clone(), text.as_bytes().to_vec()));
                done.push(name);
            }
            None => entries.push((n, bytes)),
        }
    }
    for (name, _) in replacements {
        assert!(done.contains(name), "原包里没有条目 {name}");
    }
    orditex_convert::docx::pkg::build_zip(&entries).expect("重建 docx")
}

/// 替换 document.xml，其余条目原文照抄（造测试夹具用）。
pub fn rebuild_with_document(data: &[u8], document_xml: &str) -> Vec<u8> {
    rebuild_with_entries(data, &[("word/document.xml", document_xml)])
}

/// 前 N 个字节相同的前缀长度与后缀长度，用来证明改动是局部的。
pub fn diff_window(a: &[u8], b: &[u8]) -> (usize, usize) {
    let mut head = 0usize;
    while head < a.len() && head < b.len() && a[head] == b[head] {
        head += 1;
    }
    let mut tail = 0usize;
    while tail < a.len() - head && tail < b.len() - head && a[a.len() - 1 - tail] == b[b.len() - 1 - tail] {
        tail += 1;
    }
    (head, b.len() - tail)
}

/// 手工拼一个最小合法 PDF（xref 偏移在运行时算），端到端验证 pdf-extract 接线。
pub fn tiny_pdf(title: &str, author: &str, lines: &[&str]) -> Vec<u8> {
    let mut content = String::from("BT /F1 14 Tf 20 150 Td 18 TL\n");
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            content.push_str("T*\n");
        }
        content.push_str(&format!("({l}) Tj\n"));
    }
    content.push_str("ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>"
            .to_string(),
        format!("<< /Length {} >>\nstream\n{}\nendstream", content.len(), content),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        format!("<< /Title ({title}) /Author ({author}) /Producer (orditex test) >>"),
    ];
    let mut out = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.push_str(&format!("{} 0 obj\n{}\nendobj\n", i + 1, o));
    }
    let xref = out.len();
    out.push_str(&format!("xref\n0 {}\n", objects.len() + 1));
    out.push_str("0000000000 65535 f \n");
    for off in &offsets {
        out.push_str(&format!("{off:010} 00000 n \n"));
    }
    out.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R /Info 6 0 R >>\nstartxref\n{xref}\n%%EOF\n",
        objects.len() + 1
    ));
    out.into_bytes()
}

/// 压缩后原始字节的快照：证明「其余 zip 条目逐字节照抄」不只是解压后相同。
pub fn raw_snapshot(data: &[u8]) -> Vec<(String, String, usize)> {
    let names = orditex_convert::docx::pkg::entry_names(data).expect("列 zip 条目");
    names
        .into_iter()
        .map(|n| {
            let bytes = orditex_convert::docx::pkg::read_entry_raw(data, &n)
                .expect("读原始条目")
                .unwrap_or_else(|| panic!("条目 {n} 突然不见了"));
            (n, sha256(&bytes), bytes.len())
        })
        .collect()
}
