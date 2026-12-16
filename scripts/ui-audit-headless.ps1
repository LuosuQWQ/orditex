#requires -Version 5.1
<#
.SYNOPSIS
    orditex 无头 UI 审计 · 一键跑 + 中文摘要。

.DESCRIPTION
    跑 crates/orditex-gui/tests/ui_audit.rs（十项审计用例），把输出抓下来，
    按 FINDING 行统计 P0/P1/P2，打印中文摘要，并把原始输出写到 work\ui-audit\test-output.txt。

    **测试红了不是回归**：这些用例是审计断言，红一条就是发现一个问题。
    用例里带 --test-threads=1：主题是进程级原子量，串行跑才不会被别的用例串色。

.PARAMETER NoFail
    即使发现 P0/P1 也返回 0（CI 里当体检雷达、不拦流水线时用）。

.PARAMETER Only
    只跑名字里含该子串的用例（调试用），例如 -Only a05。

.EXAMPLE
    .\scripts\ui-audit-headless.ps1
    .\scripts\ui-audit-headless.ps1 -NoFail
    .\scripts\ui-audit-headless.ps1 -Only a08
#>
[CmdletBinding()]
param(
    [switch]$NoFail,
    [string]$Only = ''
)

# 中文注释必须存成 UTF-8 with BOM，否则 PS 5.1 会按 ANSI 读，把中文全读成乱码、脚本解析失败。
# （这个项目已经踩过一次，见 docs 里的记录。）

$ErrorActionPreference = 'Stop'
try { [Console]::OutputEncoding = [Text.Encoding]::UTF8 } catch { }

$root = Split-Path -Parent $PSScriptRoot
if (-not (Test-Path (Join-Path $root 'Cargo.toml'))) {
    Write-Host "找不到 Cargo.toml：$root 不像项目根" -ForegroundColor Red
    exit 2
}

$outDir = Join-Path $root 'work\ui-audit'
$outFile = Join-Path $outDir 'test-output.txt'
if (-not (Test-Path $outDir)) { New-Item -ItemType Directory -Path $outDir -Force | Out-Null }

# 测试会改主题 / 可能触发 config.save()：这个开关让它别动用户真实的 config.json
$env:ORDITEX_NO_CONFIG_WRITE = '1'

Push-Location $root
try {
    Write-Host ''
    Write-Host '=== orditex 无头 UI 审计 ===' -ForegroundColor Cyan
    Write-Host ("项目：{0}" -f $root)
    Write-Host '注意：用例红了代表「发现了问题」，不是回归。' -ForegroundColor Yellow
    Write-Host ''

    $cargoArgs = @('test', '-p', 'orditex-gui', '--test', 'ui_audit', '--', '--nocapture', '--test-threads=1')
    if ($Only -ne '') { $cargoArgs += $Only }

    # cargo 会把警告写到 stderr；`2>&1` 在 PS 5.1 里会变成 ErrorRecord，配上
    # ErrorActionPreference=Stop 就直接中断。所以改成进程级重定向：Rust 的 stdout
    # 在拿到文件句柄时写的是 UTF-8 字节，读回来中文不会坏。
    $so = Join-Path $outDir '.stdout.txt'
    $se = Join-Path $outDir '.stderr.txt'
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $proc = Start-Process -FilePath 'cargo' -ArgumentList $cargoArgs -NoNewWindow -Wait -PassThru `
        -RedirectStandardOutput $so -RedirectStandardError $se
    $code = $proc.ExitCode
    $sw.Stop()
    $stdout = if (Test-Path $so) { [IO.File]::ReadAllText($so, [Text.Encoding]::UTF8) } else { '' }
    $stderr = if (Test-Path $se) { [IO.File]::ReadAllText($se, [Text.Encoding]::UTF8) } else { '' }
    $text = $stdout + "`r`n" + $stderr
    [IO.File]::WriteAllText($outFile, $text, (New-Object Text.UTF8Encoding($false)))
    Remove-Item $so, $se -ErrorAction SilentlyContinue

    # 编译失败：cargo 的错误行在 out 里，别继续解析
    if ($text -match '(?m)^error\[E\d+\]|^error: could not compile') {
        Write-Host '编译失败（不是审计结论）：' -ForegroundColor Red
        ($out | Where-Object { $_ -match '^error' } | Select-Object -First 8) | ForEach-Object { Write-Host "  $_" }
        Write-Host ''
        Write-Host "完整输出：$outFile"
        exit 2
    }

    # ---- 抓 FINDING 行（含缩进的续行）----
    $findings = New-Object System.Collections.ArrayList
    $last = $null
    foreach ($line in ($text -split "`r?`n")) {
        if ($line -match '^FINDING (P[012]) (\S+) \| (.*)$') {
            $last = [pscustomobject]@{
                Level = $Matches[1]
                Id    = $Matches[2]
                Msg   = $Matches[3]
                More  = New-Object System.Collections.ArrayList
            }
            [void]$findings.Add($last)
        }
        elseif ($null -ne $last -and $line -match '^ {4,}\S') {
            [void]$last.More.Add($line.Trim())
        }
    }
    $p0 = @($findings | Where-Object { $_.Level -eq 'P0' })
    $p1 = @($findings | Where-Object { $_.Level -eq 'P1' })
    $p2 = @($findings | Where-Object { $_.Level -eq 'P2' })

    # ---- 用例结果 ----
    $passed = 0; $failed = 0
    if ($text -match 'test result: \w+\. (\d+) passed; (\d+) failed') {
        $passed = [int]$Matches[1]; $failed = [int]$Matches[2]
    }

    # ---- 每一项审计的结论（AUDIT aNN 行）----
    $perAudit = @()
    foreach ($line in ($text -split "`r?`n")) {
        if ($line -match '^AUDIT (\S+): (.*)$') { $perAudit += ($Matches[1] + ' · ' + $Matches[2]) }
    }
    $failedNames = @()
    foreach ($line in ($text -split "`r?`n")) {
        if ($line -match '^(a\d\db?_\S+) \.\.\.') { $failedNames += $Matches[1] }
        if ($line -match '^    (a\d\db?_\S+)$') { $failedNames += $Matches[1] }
    }

    Write-Host ("耗时 {0:N1}s · 用例 通过 {1} / 失败 {2}" -f $sw.Elapsed.TotalSeconds, $passed, $failed)
    Write-Host ''
    Write-Host '---- 问题计数 ----' -ForegroundColor Cyan
    Write-Host ("  P0（崩溃/丢数据）  {0}" -f $p0.Count) -ForegroundColor $(if ($p0.Count) { 'Red' } else { 'Green' })
    Write-Host ("  P1（功能错）        {0}" -f $p1.Count) -ForegroundColor $(if ($p1.Count) { 'Yellow' } else { 'Green' })
    Write-Host ("  P2（观感/次要）     {0}" -f $p2.Count) -ForegroundColor Gray
    Write-Host ("  合计 FINDING 行     {0}" -f $findings.Count)
    Write-Host ''

    if ($perAudit.Count -gt 0) {
        Write-Host '---- 每项审计 ----' -ForegroundColor Cyan
        foreach ($a in $perAudit) { Write-Host ("  " + $a) }
        Write-Host ''
    }

    if ($findings.Count -gt 0) {
        Write-Host '---- 最严重的几条 ----' -ForegroundColor Cyan
        $sorted = @($p0) + @($p1) + @($p2)
        $n = 0
        foreach ($fd in $sorted) {
            if ($n -ge 12) { Write-Host ("  …… 其余 {0} 条见报告" -f ($findings.Count - $n)); break }
            $color = switch ($fd.Level) { 'P0' { 'Red' } 'P1' { 'Yellow' } default { 'Gray' } }
            Write-Host ("  [{0}] {1}  {2}" -f $fd.Level, $fd.Id, $fd.Msg) -ForegroundColor $color
            foreach ($m in $fd.More) { Write-Host ("        " + $m) -ForegroundColor DarkGray }
            $n++
        }
        Write-Host ''
    }

    Write-Host ("完整输出：{0}" -f $outFile)
    Write-Host ("发现清单：{0}" -f (Join-Path $outDir 'headless-report.md'))
    Write-Host ''

    # 退出码约定：0 = 没有 P0/P1（只有 P2 也算过）；1 = 有 P0/P1 待修；2 = 编译/环境问题
    if (($p0.Count + $p1.Count) -gt 0) {
        if ($NoFail) {
            Write-Host ("结论：有 {0} 条 P0/P1（-NoFail，返回 0）" -f ($p0.Count + $p1.Count)) -ForegroundColor Yellow
            exit 0
        }
        Write-Host ("结论：有 {0} 条 P0/P1 待修" -f ($p0.Count + $p1.Count)) -ForegroundColor Red
        exit 1
    }
    Write-Host ("结论：无 P0/P1，{0} 条 P2 见报告" -f $p2.Count) -ForegroundColor Green
    exit 0
}
finally {
    Pop-Location
}
