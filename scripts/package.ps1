# 打包：纯绿色双 exe（orditex.exe + orditex-cli.exe）；安装/卸载关联用 exe --install/--uninstall。
#   .\scripts\package.ps1            # 打当前版本
#   .\scripts\package.ps1 -SkipBuild # 复用已有 exe
param([switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Push-Location $root
try {
    # 版本在工作区根的 Cargo.toml（crate 里写的是 version.workspace = true）
    $ver = (Select-String -Path "Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
    "版本: $ver"

    if (-not $SkipBuild) {
        Get-Process orditex -ErrorAction SilentlyContinue | Stop-Process -Force
        Start-Sleep -Milliseconds 500
        # 2026-12-15: 连 CLI 一起编——以前只编 GUI，CLI 改了要手工 release 编它，否则 zip 里是旧 orditex-cli.exe
        & cargo build --release -p orditex-gui -p orditex-cli
        if ($LASTEXITCODE -ne 0) { throw "构建失败" }
    }

    # 权限：受限构建环境（如 DSH 的 Low 完整性工作区）产出的 exe 会继承 Low Mandatory Label，
    # Windows 会以低完整性令牌启动它，连用户自己的「文档」目录都写不了。
    # 发布前把二进制和输出目录显式标回 Medium，普通用户双击即可正常保存/新建工程。
    foreach ($bin in @("target\release\orditex.exe", "target\release\orditex-cli.exe")) {
        if (Test-Path $bin) { & icacls.exe $bin /setintegritylevel Medium | Out-Null }
    }
    $outDir = Join-Path $root "out"
    if (Test-Path $outDir) { & icacls.exe $outDir /setintegritylevel "(OI)(CI)Medium" | Out-Null }

    $stage = Join-Path $root "out\orditex-$ver"
    if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
    New-Item -ItemType Directory -Force -Path $stage | Out-Null

    # 最终发布只含两个自包含 exe：拼写词表内嵌、图标已嵌入资源、文件关联内建 --install/--uninstall。
    # 不再携带 dict/ico/README/ps1 等外部资源或脚本。
    foreach ($name in @("orditex.exe", "orditex-cli.exe")) {
        $src = Join-Path "target\release" $name
        if (-not (Test-Path $src)) { throw "缺少发布二进制: $src" }
        Copy-Item $src (Join-Path $stage $name)
    }
    $staged = @(Get-ChildItem -LiteralPath $stage -Force)
    if ($staged.Count -ne 2 -or ($staged | Where-Object { $_.Extension -ne ".exe" })) { throw "发布目录必须只包含两个 exe" }

    $zip = Join-Path $root "out\orditex-$ver-win64.zip"
    if (Test-Path $zip) { Remove-Item $zip -Force }
    Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip
    "打包完成:"
    Get-ChildItem $stage | ForEach-Object { "  $($_.Name)  $([math]::Round($_.Length/1KB,0)) KB" }
    "  -> $zip  $([math]::Round((Get-Item $zip).Length/1MB,2)) MB"
} finally { Pop-Location }
