# 只读的不变式检查（对应清单 G-12 / G-09 / J-01 / J-03）
$ErrorActionPreference = "Continue"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Fail($msg) { Write-Host "  ✗ $msg" -ForegroundColor Red; $script:bad++ }
function Ok($msg)   { Write-Host "  ✓ $msg" -ForegroundColor Green }

$bad = 0

Write-Host "`n[G-12] 颜色只在 theme.rs 里定义"
$hits = Get-ChildItem crates\orditex-gui\src -Recurse -Filter *.rs |
    Where-Object { $_.Name -ne "theme.rs" } |
    Select-String -Pattern 'Color32::from_rgb|Color32::from_rgba' -Encoding UTF8 |
    Where-Object { $_.Line -notmatch '^\s*//' }
if ($hits) { $hits | ForEach-Object { Fail "$($_.Filename):$($_.LineNumber) $($_.Line.Trim())" } }
else { Ok "ui/*.rs 里没有硬编码颜色" }

Write-Host "`n[G-09] 英文文案里没有中文"
$en = Get-Content crates\orditex-gui\src\i18n.rs -Raw -Encoding UTF8
$m = [regex]::Matches($en, '\(Lang::En,\s*\w+\)\s*=>\s*"([^"]*)"')
$cjk = $m | Where-Object { $_.Groups[1].Value -match '[\u4e00-\u9fff]' }
if ($cjk) { $cjk | ForEach-Object { Fail "英文里有中文: $($_.Groups[1].Value)" } }
else { Ok "$($m.Count) 条英文文案检查通过" }

Write-Host "`n[J-03] exe 体积"
foreach ($p in @("target\release\orditex.exe", "target\release\orditex-cli.exe")) {
    if (Test-Path $p) {
        $mb = [math]::Round((Get-Item $p).Length / 1MB, 2)
        if ($mb -le 15) { Ok "$p = $mb MB（目标 ≤15）" } else { Fail "$p = $mb MB 超过 15MB" }
    } else { Write-Host "  · $p 未构建（跳过）" -ForegroundColor DarkGray }
}

Write-Host "`n[J-01] 冷启动（debug 构建，release 会更小）"
$exe = "target\debug\orditex.exe"
if (Test-Path $exe) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    # 单实例会让"已有 orditex 在跑"时新进程直接退出，测出来是个假数（窗口永远等不到）。
    # 冷启动这条必须允许并存。
    $env:ORDITEX_ALLOW_MULTI = "1"
    $proc = Start-Process -FilePath $exe -PassThru
    for ($i = 0; $i -lt 100; $i++) {
        Start-Sleep -Milliseconds 20
        $proc.Refresh()
        if ($proc.MainWindowHandle -ne 0) { break }
    }
    $ms = $sw.ElapsedMilliseconds
    if ($ms -le 300) { Ok "窗口出现 ${ms}ms（目标 ≤300ms）" } else { Write-Host "  · ${ms}ms（debug 构建，release 另测）" -ForegroundColor Yellow }
    $proc | Stop-Process -Force -ErrorAction SilentlyContinue
    Remove-Item Env:\ORDITEX_ALLOW_MULTI -ErrorAction SilentlyContinue
} else { Write-Host "  · $exe 未构建（跳过）" -ForegroundColor DarkGray }

Write-Host ""
if ($bad -eq 0) { Write-Host "全部不变式通过" -ForegroundColor Green; exit 0 }
else { Write-Host "$bad 项不通过" -ForegroundColor Red; exit 1 }
