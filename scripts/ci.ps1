# 本地跑一遍 CI 干的事（没有 GitHub 时用这个）
#   .\scripts\ci.ps1
param([switch]$SkipRelease)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Push-Location $root
try {
    "== 1/4 全量测试 =="
    & cargo test --workspace
    if ($LASTEXITCODE -ne 0) { throw "测试失败" }

    "== 2/4 不变量 =="
    # CI 不拉起真实 GUI：--SkipGui 跳过 J-01 的冷启动测量；手工运行 check-invariants.ps1 仍保留原行为。
    & powershell -ExecutionPolicy Bypass -File (Join-Path $root "scripts\check-invariants.ps1") -SkipGui
    if ($LASTEXITCODE -ne 0) { throw "不变量检查失败" }

    if (-not $SkipRelease) {
        "== 3/4 release 构建 =="
        # P0-05：只写本次 CI 的隔离 target 目录；不结束用户进程，也不读写共享 target\release。
        # 目录被占用或构建失败时 cargo 返回非零，脚本明确失败退出。
        $ciTarget = Join-Path $root "target\ci-isolated"
        & cargo build --release -p orditex-gui --target-dir $ciTarget
        if ($LASTEXITCODE -ne 0) { throw "release 构建失败" }
    } else { "== 3/4 跳过 release ==" }

    "== 4/4 CLI 冒烟 =="
    $smoke = Join-Path $root "work\cli-smoke"
    if (Test-Path $smoke) {
        Get-ChildItem $smoke -Filter *.ps1 | ForEach-Object {
            "  -> $($_.Name)"
            & powershell -ExecutionPolicy Bypass -File $_.FullName | Out-Null
            if ($LASTEXITCODE -ne 0) { throw "冒烟失败: $($_.Name)" }
        }
    } else { "  （没有 work\cli-smoke，跳过）" }

    "CI 通过"
} finally { Pop-Location }
