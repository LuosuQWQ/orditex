# 打包：便携版（zip）+ 文件关联注册脚本。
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
        Get-Process lumen -ErrorAction SilentlyContinue | Stop-Process -Force
        Start-Sleep -Milliseconds 500
        # 2026-12-15: 连 CLI 一起编——以前只编 GUI，CLI 改了要手工 release 编它，否则 zip 里是旧 lumen-lum.exe
        & cargo build --release -p lumen-gui -p lumen-cli
        if ($LASTEXITCODE -ne 0) { throw "构建失败" }
    }

    # 权限：受限构建环境（如 DSH 的 Low 完整性工作区）产出的 exe 会继承 Low Mandatory Label，
    # Windows 会以低完整性令牌启动它，连用户自己的「文档」目录都写不了。
    # 发布前把二进制和输出目录显式标回 Medium，普通用户双击即可正常保存/新建工程。
    foreach ($bin in @("target\release\lumen.exe", "target\release\lumen-lum.exe")) {
        if (Test-Path $bin) { & icacls.exe $bin /setintegritylevel Medium | Out-Null }
    }
    $outDir = Join-Path $root "out"
    if (Test-Path $outDir) { & icacls.exe $outDir /setintegritylevel "(OI)(CI)Medium" | Out-Null }

    $stage = Join-Path $root "out\lumen-$ver"
    if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
    New-Item -ItemType Directory -Force -Path $stage | Out-Null

    Copy-Item "target\release\lumen.exe" (Join-Path $stage "lumen.exe")
    if (Test-Path "target\release\lumen-lum.exe") { Copy-Item "target\release\lumen-lum.exe" (Join-Path $stage "lumen-lum.exe") }
    if (Test-Path "assets\lumen.ico") { Copy-Item "assets\lumen.ico" (Join-Path $stage "lumen.ico") }
    # 拼写词表：运行时从 exe 旁边的 dict/ 找
    $dict = Join-Path $stage "dict"
    New-Item -ItemType Directory -Force -Path $dict | Out-Null
    Copy-Item "crates\lumen-spell\dict\*.dic" $dict -ErrorAction SilentlyContinue

    $readmePath = Join-Path $root "work\pkg-readme.md"
    $installPath = Join-Path $root "work\pkg-install.ps1"
    $uninstallPath = Join-Path $root "work\pkg-uninstall.ps1"
    Copy-Item $readmePath (Join-Path $stage "README.md")
    Copy-Item $installPath (Join-Path $stage "install.ps1")
    Copy-Item $uninstallPath (Join-Path $stage "uninstall.ps1")

    $zip = Join-Path $root "out\lumen-$ver-win64.zip"
    if (Test-Path $zip) { Remove-Item $zip -Force }
    Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip
    "打包完成:"
    Get-ChildItem $stage | ForEach-Object { "  $($_.Name)  $([math]::Round($_.Length/1KB,0)) KB" }
    "  -> $zip  $([math]::Round((Get-Item $zip).Length/1MB,2)) MB"
} finally { Pop-Location }
