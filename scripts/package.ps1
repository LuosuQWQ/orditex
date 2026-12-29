# 打包：纯绿色双 exe（orditex.exe + orditex-cli.exe）；安装/卸载关联用 exe --install/--uninstall。
#   .\scripts\package.ps1
#   .\scripts\package.ps1 -SkipBuild -ArtifactDir .\target\package-isolated\release
#     -SkipBuild 必须显式给出可信的隔离产物目录（直接包含两个 exe），绝不回退共享 target\release。
param(
    [switch]$SkipBuild,
    [string]$ArtifactDir = ""
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Push-Location $root
try {
    # 版本在工作区根的 Cargo.toml（crate 里写的是 version.workspace = true）
    $ver = (Select-String -Path "Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
    "版本: $ver"

    $isolatedRoot = Join-Path $root "target\package-isolated"
    if (-not $SkipBuild) {
        if (-not [string]::IsNullOrWhiteSpace($ArtifactDir)) {
            throw "-ArtifactDir 只与 -SkipBuild 一起使用；正常打包固定构建到隔离目录 $isolatedRoot\release"
        }
        "构建到隔离目录: $isolatedRoot"
        # 2026-12-15: 连 CLI 一起编，避免 zip 里是旧 orditex-cli.exe。
        # P0-05：只写隔离 target；不结束用户进程；占用/失败由 cargo 非零返回并明确抛出。
        & cargo build --release -p orditex-gui -p orditex-cli --target-dir $isolatedRoot
        if ($LASTEXITCODE -ne 0) { throw "构建失败" }
        $artifactDir = Join-Path $isolatedRoot "release"
    } else {
        if ([string]::IsNullOrWhiteSpace($ArtifactDir)) {
            throw "使用 -SkipBuild 必须显式提供 -ArtifactDir（可信的隔离产物目录，直接包含 orditex.exe 和 orditex-cli.exe）；不会回退到共享 target\release"
        }
        $artifactDir = [IO.Path]::GetFullPath($ArtifactDir)
        $sharedRelease = [IO.Path]::GetFullPath((Join-Path $root "target\release")).TrimEnd('\', '/')
        $sharedDebug = [IO.Path]::GetFullPath((Join-Path $root "target\debug")).TrimEnd('\', '/')
        $given = $artifactDir.TrimEnd('\', '/')
        if ($given -ieq $sharedRelease -or $given -ieq $sharedDebug) {
            throw "-SkipBuild 的 -ArtifactDir 不能指向共享 target\release 或 target\debug；请使用隔离构建产物目录"
        }
    }
    $artifactDir = [IO.Path]::GetFullPath($artifactDir)
    if (-not (Test-Path -LiteralPath $artifactDir -PathType Container)) { throw "隔离产物目录不存在: $artifactDir" }

    # 权限：受限构建环境（如 DSH 的 Low 完整性工作区）产出的 exe 会继承 Low Mandatory Label，
    # Windows 会以低完整性令牌启动它，连用户自己的「文档」目录都写不了。
    # 发布前只把隔离产物和发布输出目录标回 Medium，不触碰共享 target\release。
    $bins = @((Join-Path $artifactDir "orditex.exe"), (Join-Path $artifactDir "orditex-cli.exe"))
    foreach ($bin in $bins) {
        if (-not (Test-Path -LiteralPath $bin -PathType Leaf)) { throw "缺少隔离产物二进制: $bin" }
        & icacls.exe $bin /setintegritylevel Medium | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "设置隔离产物完整性级别失败: $bin" }
    }
    $outDir = Join-Path $root "out"
    if (Test-Path $outDir) {
        & icacls.exe $outDir /setintegritylevel "(OI)(CI)Medium" | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "设置输出目录完整性级别失败: $outDir" }
    }

    $stage = Join-Path $root "out\orditex-$ver"
    if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
    New-Item -ItemType Directory -Force -Path $stage | Out-Null

    # 最终发布只含两个自包含 exe：拼写词表内嵌、图标已嵌入资源、文件关联内建 --install/--uninstall。
    # 不再携带 dict/ico/README/ps1 等外部资源或脚本。
    foreach ($name in @("orditex.exe", "orditex-cli.exe")) {
        $src = Join-Path $artifactDir $name
        if (-not (Test-Path -LiteralPath $src -PathType Leaf)) { throw "缺少发布二进制: $src" }
        Copy-Item -LiteralPath $src -Destination (Join-Path $stage $name)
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
