# Orditex 第三方依赖与本地补丁说明

> 状态：只做来源、许可元数据与本地差异的事实核对；主项目许可证由作者选定为 MIT，本说明不修改第三方源码/授权文件、不生成发布包。本说明不是法律意见。
> 核对日期：2026-12-29；发布复核：2026-12-30（v0.2.1 仅 workspace 版本与本项目代码变化，第三方依赖版本未变）。对象：v0.2.0 基线 `48573cd754c9bff299f0c9fc0c09e033308c7e2d` 的 `Cargo.lock`/`vendor/wgpu`，同一批第三方依赖用于 v0.2.1；若之后依赖或 vendor 又变，以最新锁定文件和实际分发产物重新核对。

## 1. 实际分发目标与边界

- 正式分发目标是 **Windows 10/11 x64** 的两个自包含 exe：`orditex.exe`（GUI）与 `orditex-cli.exe`（CLI）；[README](../README.md#下载) 说明压缩包只含这两个文件，没有安装器、脚本或外部资源文件。当前主机 `rustc -vV` 的 host 是 `x86_64-pc-windows-msvc`；[scripts/package.ps1](../scripts/package.ps1) 用 `cargo build --release -p orditex-gui -p orditex-cli --target-dir <隔离目录>` 构建（未显式传 `--target`，沿用主机三元组），打包阶段只复制这两个 exe 并断言目录只有 `.exe`。
- [README](../README.md#下载) 还要求系统具备支持 DirectX 12 的显卡/驱动，以及已安装的 Microsoft Visual C++ 2015-2022 x64 运行库（`VCRUNTIME140.dll`，多数系统随其它软件已有）。这些是**系统前置**，不随 Zip 分发；本说明不把系统 VC 运行库列为随包第三方文件。
- 以下依赖和许可是**当前 `Cargo.lock` 与本地源码/缓存元数据**的口径；没有从已发布 Zip 反查完整链接清单，也没有生成 SBOM 或证明发布包与工作区每个字节一一对应。v0.2.1 包由当前工作区在 `scripts/package.ps1` 隔离 target 构建，哈希见 README；后续发布应从实际 Windows 构建产物和锁定依赖生成 SBOM 再核对。

## 2. 直接第三方依赖（Cargo.lock 锁定版本）

许可值来自各锁定 crate 的 `Cargo.toml` `license` 字段（本机 Cargo registry 缓存中可读到的当前依赖元数据），是上游声明，不是本说明给出的法律结论；「使用方」指代码直接声明/编译进的目标类型。Rust 第三方依赖通常在构建时静态编译进 exe，而非以 DLL 随包分发。

| Crate | 锁定版本 | 上游许可元数据 | 主要使用方 / 分类 |
|---|---:|---|---|
| `serde` | 1.0.230 | MIT OR Apache-2.0 | GUI、CLI、store/convert/index/core 等运行期 |
| `serde_json` | 1.0.157 | MIT OR Apache-2.0 | GUI、CLI、store/convert/index/core 等运行期 |
| `egui` | 0.29.1 | MIT OR Apache-2.0 | GUI 运行期（egui 界面栈） |
| `eframe` | 0.29.1 | MIT OR Apache-2.0 | GUI 运行期；启用 `default_fonts`、`wgpu`、`accesskit` 特性 |
| `wgpu` | 22.1.0 | MIT OR Apache-2.0 | GUI 运行期；由本仓库 `vendor/wgpu` 路径补丁提供，见第 4 节 |
| `rfd` | 0.14.1 | MIT | GUI 运行期（原生文件对话框） |
| `raw-window-handle` | 0.6.2 | MIT OR Apache-2.0 OR Zlib | GUI 运行期（文件对话框父窗口句柄） |
| `image` | 0.25.10 | MIT OR Apache-2.0 | GUI 与 convert（CLI 也经 convert）；仅 `png`、`jpeg` 特性 |
| `regex` | 1.13.2 | MIT OR Apache-2.0 | GUI 与 store 运行期 |
| `ab_glyph` | 0.2.32 | Apache-2.0 | GUI 运行期（字体字节校验） |
| `ttf-parser` | 0.25.1 | MIT OR Apache-2.0 | GUI 运行期（读取真实字重/字体表） |
| `pinyin` | 0.11.0 | MIT | GUI 运行期（字体选择筛选，`plain` 特性） |
| `ropey` | 1.6.1 | MIT | core 运行期（两目标共享） |
| `sha2` | 0.10.9 | MIT OR Apache-2.0 | core 运行期（两目标共享） |
| `lz4_flex` | 0.11.7 | MIT | core/store/index 运行期（两目标共享） |
| `encoding_rs` | 0.8.44 | (Apache-2.0 OR MIT) AND BSD-3-Clause | store 运行期（两目标共享） |
| `walkdir` | 2.5.1 | Unlicense/MIT | store/index 运行期 |
| `zip` | 9.9.0 | MIT | store/convert 运行期（仅 `deflate-flate2` 特性） |
| `flate2` | 1.1.11 | MIT OR Apache-2.0 | store/convert 运行期 |
| `memchr` | 2.8.4 | Unlicense OR MIT | index 运行期 |
| `winres` | 0.1.12 | MIT | **仅 GUI build-dependencies**（构建时写 Windows 资源，不是运行期链接库，也不单独进入发布 Zip） |

说明：上表是 workspace 各 `Cargo.toml` 直接声明的第三方依赖汇总，不是完整的传递闭包。`orditex-*` 内部 workspace crate 及 `orditex-spell` 的词表不是第三方 crate；`eframe` 启用的 `default_fonts` 会带入内嵌字体（第 3 节）。

## 3. 内嵌资源与字体

### 3.1 产品源码显式嵌入

- **应用图标**：`assets/orditex.ico` 由 [crates/orditex-gui/build.rs](../crates/orditex-gui/build.rs) 通过 `winres` 嵌进 GUI 资源；`assets/orditex-icon-256.png` 由 [main.rs](../crates/orditex-gui/src/main.rs) `include_bytes!` 使用。仓库历史只记录从旧名迁移/rename 到 Orditex，未找到独立来源或第三方许可说明，**图标版权/许可待作者核实**。
- **英文词表**：`crates/orditex-spell/dict/en_common.dic`（crate README 记为 3634 词、约 25KB）经 [orditex-spell/src/lib.rs](../crates/orditex-spell/src/lib.rs) `include_str!` 编入 `orditex.exe`。它由 crate 内 [gen-dict.py](../crates/orditex-spell/scripts/gen-dict.py) 的 `SECTIONS` 生成；脚本注释称离线自生成，未注明第三方词源/许可，仓库历史未见独立来源；**按项目自有资源处理，但版权归属/许可待作者确认，不宣称为第三方词库**。`orditex-cli` 不依赖 `orditex-spell`，该词表只嵌入 GUI。
- **系统字体**：[fonts.rs](../crates/orditex-gui/src/fonts.rs) 明写「不打包字体，运行时从 Windows 目录加载」；候选路径是 `C:\Windows\Fonts\...` 等系统字体。它们是运行环境资源，不随 Zip 分发（未发现 `assets/` 或产品源码中额外打包 `.ttf/.ttc/.otf`）。

### 3.2 经 `egui`/`epaint` 内嵌的默认字体

`orditex-gui` 的 `eframe` 特性含 `default_fonts`，传递启用 `egui/default_fonts` -> `epaint` 的 `epaint_default_fonts 0.29.1`。该 crate 以其源码 `include_bytes!` 嵌入四个字体，**会进入 GUI 可执行文件**（仅 GUI，不是 CLI 直接依赖）：

| 字体文件（`epaint_default_fonts 0.29.1`） | 上游来源/版权声明 | 许可文本（crate 包内） |
|---|---|---|
| `Hack-Regular.ttf` | The Hack Project / Source Foundry Authors（含 DejaVu 公有领域与 Bitstream Vera 部分） | `Hack-Regular.txt`：MIT（Copyright 2018 Source Foundry Authors），并载 DejaVu/Bitstream Vera 说明 |
| `Ubuntu-Light.ttf` | Ubuntu 字体，Ubuntu design | `UFL.txt`：Ubuntu Font Licence 1.0 |
| `NotoEmoji-Regular.ttf` | Noto Emoji / Google Fonts | `OFL.txt`：SIL Open Font License 1.1 |
| `emoji-icon-font.ttf` | John Slegers / emoji-icon-font | `emoji-icon-font-mit-license.txt`：MIT（Copyright 2014 John Slegers） |

`epaint_default_fonts 0.29.1` 的 `Cargo.toml` 许可表达式为 `(MIT OR Apache-2.0) AND OFL-1.1 AND LicenseRef-UFL-1.0`，上游仓库为 https://github.com/emilk/egui/tree/master/crates/epaint_default_fonts 。其字体许可全文位于 crates.io 包内（本仓库没有逐份复制到 `vendor/`；是否需随发布包附带由作者/发布合规负责人确认，本说明不改授权文件）。

## 4. `vendor/wgpu` 的来源、许可与补丁范围

- **来源与锁**：[Cargo.toml](../Cargo.toml) 的 `[patch.crates-io]` 把 `wgpu` 指向 `vendor/wgpu`；`Cargo.lock` 中 `wgpu` 为 `22.1.0`（路径补丁，无 registry checksum）。`vendor/wgpu/Cargo.toml` 记录：name `wgpu`、version `22.1.0`、authors `gfx-rs developers`、repository `https://github.com/gfx-rs/wgpu`、license `MIT OR Apache-2.0`。本机 crates.io 缓存中上游包 `.cargo_vcs_info.json` 为 git `5c5c8b1d4d2d965fbd10b290ee26f4e7eb158d7c`（`path_in_vcs: wgpu`）。
- **仓库内许可文本**：[vendor/wgpu/LICENSE.MIT](../vendor/wgpu/LICENSE.MIT)（Copyright (c) 2021 The gfx-rs developers，MIT）与 [vendor/wgpu/LICENSE.APACHE](../vendor/wgpu/LICENSE.APACHE)（Apache License 2.0 全文）随 vendor 保留，未修改。
- **可核查的本地差异**：与 crates.io `wgpu 22.1.0` 包对比，vendor 有 142 个共同文件，**仅 `Cargo.toml` 1 个文件不同；`src/`、README、两份 LICENSE 等 141 个共同文件逐字节一致**；仅上游包多出 `.cargo_vcs_info.json`、`.cargo-ok`、`Cargo.toml.orig` 三个打包附带文件。核对记录存于本地 `work/s04-docs/wgpu-vendor-vs-upstream.txt`（工作区证据，不入库）。
- **差异内容（仅构建特性配置）**：
  1. 顶层 `metal` 特性由上游 `["wgc?/metal"]` 改为 `[]`；`webgpu` 由 `["naga?/wgsl-out"]` 改为 `[]`。
  2. Windows/Unix 共用 `wgpu-core` 目标依赖的 `features` 由 `["vulkan"]` 改为 `[]`。
  3. Windows 目标 `wgpu-hal` 的 features 由 `["dxc_shader_compiler", "renderdoc", "windows_rs"]` 改为仅 `["windows_rs"]`。
  4. Windows 目标 `wgpu-core` 的 features 由 `["gles"]` 改为 `[]`。
- **口径修正**：提交 `066ff057` 的标题写到 "drop unused Vulkan/GLES/RenderDoc/DXC code"，但以上与 crates.io 包的实际逐文件比对表明当前 vendor 的**源码文件与上游一致，差异只在 `Cargo.toml` 特性开关**（对 Windows 目标关闭 Vulkan/GLES/DXC/RenderDoc 等未用后端配置；其它平台的目标段仍保留原上游条目）。因此可核实的补丁范围是「本地 vendor 包的 Cargo 特性裁剪」，不是已经删除/改写上游 Rust 源码。不要把提交标题当作源码已改写证明。

## 5. 传递依赖与开发/测试依赖：当前能确认到哪一步

- `Cargo.lock` 共 **414** 个 package 条目：**9 个路径包**（8 个 `orditex-*` workspace crate + `vendor/wgpu`）与 **405 个 registry 条目**。其中 registry 条目里，本地 Cargo registry 缓存能读到 `Cargo.toml` 许可字段的有 **215** 个，**190** 个因本机未缓存该锁定版本而未能取得许可元数据；逐项扫描见本地 `work/s04-docs/cargo-lock-license-scan.csv`（工作区证据）。
- 405 个 registry 条目**不等于随 Windows 发布的内容**：锁文件包含其它目标平台（Linux/macOS/Android/WASM）、平台条件依赖、构建依赖、测试/过程宏等；本机没有完成一次从实际 Windows release 构建产物出发的完整链接闭包。本机尝试 `cargo metadata --locked --offline` 因缺少 `accesskit_atspi_common 0.9.3` 缓存失败，不能用它宣称完整 SBOM。
- 已知直接/关键传递栈包括：`eframe/egui/epaint/egui-wgpu/egui-winit 0.29.1`、`epaint_default_fonts 0.29.1`（内嵌字体）、`winit 0.30.13`、`accesskit 0.16.3` 与 Windows 平台 crate、`wgpu-core 22.1.0`/`wgpu-hal 22.0.0`/`wgpu-types 22.0.0`、图像编解码（如 `png 0.18.1`、`zune-jpeg 0.5.15`）及 zip/deflate 等。**这些传递 crate 的许可全文、版权与通知义务尚未逐项收集；许可表达式元数据不等于已审阅每份 LICENSE 文本。**
- 构建期 `winres` 只用于写 `orditex.exe` 的 Windows 资源；它不随 Zip 分发。`Cargo.toml` 的 `[profile.release]` 只影响本项目的优化/符号策略，不改变第三方许可。`orditex-cli` 不依赖 GUI 专属的 egui/eframe/wgpu/rfd/ab_glyph/ttf-parser/pinyin/spell；因此不能把 GUI 的整个依赖闭包写成 CLI 的随包内容。

## 6. 待核项（已记录，后续版本继续补齐）

1. **主项目许可证**：作者已选定 **MIT**。仓库根新增 [LICENSE](../LICENSE)，版权人为 `Copyright (c) 2026 LuosuQWQ`；workspace/Cargo 元数据写 `license = "MIT"`；`crates/orditex-gui/build.rs` 的 Windows 资源字段同步为 `LegalCopyright = "Copyright (c) 2026 LuosuQWQ"`。不修改第三方源码、授权文件或发布包。
2. **完整 Windows 运行时闭包与许可文本**：需在完整依赖缓存/联网环境对实际锁定工作区执行 `cargo metadata --locked` / `cargo tree --target x86_64-pc-windows-msvc`，核对实际链接入两个 exe 的传递依赖、各许可全文/版权/通知，以及是否有 NOTICE 复制义务；当前 190/405 本地缓存缺失、`cargo metadata --offline` 失败，属未核。
3. **内嵌字体的随包告知**：上表四个 `epaint_default_fonts` 字体的许可全文仅在上游 crate 内；需要发布负责人确定发布包/关于页/仓库如何满足告知与许可附带要求（本轮未改 UI、未复制第三方授权文本到仓库、未改发布包）。
4. **图标来源/版权**：`assets/orditex.ico`、`orditex-icon-256.png` 的来源记录待补；不把历史 rename 当作原创证明。
5. **英文词表来源/版权**：`en_common.dic` 生成脚本自述自编，但缺少来源与许可声明，需作者确认内部资产所有权；不作为第三方词库宣称。
6. **发布包与工作区对应关系**：`v0.2.0` / `v0.2.1` 发布 zip 的精确 SBOM/内含第三方版本尚未核；当前 vendor 比对针对 crates.io `wgpu 22.1.0` 本地缓存。后续发布应以锁定依赖与实际构建产物重新核对。

## 7. 本地核对证据索引（工作区，不入库）

- `work/s04-docs/distribution-facts.txt`：host target、打包脚本行为、核对当时根目录 LICENSE 状态（v0.2.1 已补齐 MIT LICENSE）、vendor 许可文件清单。
- `work/s04-docs/wgpu-vendor-vs-upstream.txt`：vendor 与本地 crates.io `wgpu 22.1.0` 逐文件对比及 Cargo.toml 差异行。
- `work/s04-docs/cargo-lock-license-scan.csv`：`Cargo.lock` 414 个条目、本地缓存许可字段扫描（含 cache-miss 标记）。
- `work/s04-docs/S04-evidence.md`：T13-A/B/C/F 的更正前后事实、变更位置、链接检查与未运行项总表。