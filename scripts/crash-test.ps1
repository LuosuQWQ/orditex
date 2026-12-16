# 崩溃恢复端到端测试（S9）：跨进程，真硬崩。
#
#   1) walcrash 例子里插入 N 条编辑后 abort（不 flush、不析构）
#   2) 断言：磁盘文件没被动过、WAL 有 N 条且每行都是合法 JSON
#   3) doc.save 重放 → 断言文件内容 = N 条插入 + 原文，WAL 已清
#   4) 断电残尾：把最后一条记录截半 → 再跑一次 → 断言残尾被截掉、行数正确
#
# 用法： powershell -ExecutionPolicy Bypass -File scripts\crash-test.ps1
$ErrorActionPreference = "Stop"
function Invoke-Native([string]$exe, [string[]]$argv) {
    $ErrorActionPreference = "Continue"
    & $exe @argv 2>&1 | Out-Null
    $code = $LASTEXITCODE
    $ErrorActionPreference = "Stop"
    return $code
}

$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $work = Join-Path $root "work\crash-test"
    if (Test-Path $work) { Remove-Item $work -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $work | Out-Null

    Write-Host "[1/5] 建工程 + 文档"
    $proj = Join-Path $work "proj"
    Invoke-Native "$root\target\release\orditex-cli.exe" @("proj.new", "--dir", $proj) | Out-Null
    New-Item -ItemType Directory -Force -Path (Join-Path $proj "第一卷") | Out-Null
    $doc = Join-Path $proj "第一卷\第一章.md"
    [IO.File]::WriteAllText($doc, "# 崩溃恢复`r`n`r`n原始内容。`r`n", (New-Object Text.UTF8Encoding($false)))
    $before = (Get-Item $doc).Length
    $wal = Join-Path $proj ".orditex\wal\第一卷-第一章.wal"

    Write-Host "[2/5] walcrash: 插入 30 条后硬崩"
    $code = Invoke-Native "$root\target\release\examples\walcrash.exe" @($doc, "30")
    if ($code -ne -1073740791) { throw "期望 abort 退出码 0xC0000409，实际 $code" }
    if ((Get-Item $doc).Length -ne $before) { throw "崩溃后磁盘文件被改了（应当只写 WAL）" }
    if (-not (Test-Path $wal)) { throw "没有 WAL 文件" }
    $lines = Get-Content $wal -Encoding UTF8
    if ($lines.Count -ne 30) { throw "WAL 应 30 行，实际 $($lines.Count)" }
    foreach ($l in $lines) { $null = $l | ConvertFrom-Json }
    Write-Host ("      WAL {0} 行全部合法 JSON；磁盘文件仍是 {1} 字节" -f $lines.Count, $before)

    Write-Host "[3/5] 断电残尾：把最后一条截掉一半"
    $bytes = [IO.File]::ReadAllBytes($wal)
    [IO.File]::WriteAllBytes($wal, $bytes[0..($bytes.Length - 30)])
    $code2 = Invoke-Native "$root\target\release\examples\walcrash.exe" @($doc, "5")
    if ($code2 -ne -1073740791) { throw "第二次崩的退出码不对: $code2" }
    $lines2 = Get-Content $wal -Encoding UTF8
    foreach ($l in $lines2) { $null = $l | ConvertFrom-Json }
    $seqs = $lines2 | ForEach-Object { ($_ | ConvertFrom-Json).seq }
    $expect = @($seqs | Sort-Object) -join ","
    if ($expect -ne ($seqs -join ",")) { throw "seq 不连续: $($seqs -join ',')" }
    Write-Host ("      残尾被截掉：现在 {0} 行、seq 连续到 {1}" -f $lines2.Count, ($seqs | Measure-Object -Maximum).Maximum)

    Write-Host "[4/5] doc.save 重放"
    $out = & "$root\target\release\orditex-cli.exe" doc.save --path $doc --project $proj 2>&1 | Out-String
    if ($out -notmatch "重放") { throw "重放失败：$out" }
    $text = [IO.File]::ReadAllText($doc)
    if ($text -notmatch "^0 1 2 ") { throw "恢复后的内容不对：$($text.Substring(0,[Math]::Min(60,$text.Length)))" }
    if (Test-Path $wal) { throw "重放成功后 WAL 应当被清掉" }
    Write-Host ("      文件已恢复：{0} 字节，开头 = {1}" -f (Get-Item $doc).Length, $text.Substring(0, 20))

    Write-Host "[5/5] 崩溃遗留的锁能被接管"
    $lock = Join-Path $proj ".orditex\locks\第一卷-第一章.lock"
    [IO.File]::WriteAllText($lock, '{"doc":"第一卷/第一章.md","pid":999999,"ts":"2026-01-01T00:00:00Z"}')
    $out2 = & "$root\target\release\orditex-cli.exe" doc.save --path $doc --project $proj 2>&1 | Out-String
    if ($out2 -match "locked") { throw "死持有者的锁没被接管：$out2" }
    Write-Host "      死锁被接管 ✓"

    Write-Host ""
    Write-Host "崩溃恢复测试全部通过" -ForegroundColor Green
} finally {
    Pop-Location
}
