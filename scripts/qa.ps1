# 一键把验收问卷跑起来：确保服务在、重新生成表单、打开浏览器。
#   .\scripts\qa.ps1              # 起服务 + 生成 + 打开
#   .\scripts\qa.ps1 -NoOpen      # 不起浏览器
param([switch]$NoOpen)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$py = "C:\Users\Administrator\.dsh\dsh-runtimes\dsh-primary-runtime\dependencies\python\python.exe"
if (-not (Test-Path $py)) { $py = "python" }

$alive = $false
try {
    $r = Invoke-WebRequest -Uri "http://127.0.0.1:8788/api/answers" -UseBasicParsing -TimeoutSec 2
    $alive = $true
} catch { $alive = $false }

if (-not $alive) {
    Start-Process -FilePath $py -ArgumentList "work\qa\server.py" -WorkingDirectory $root -WindowStyle Hidden
    Start-Sleep -Seconds 2
    try { Invoke-WebRequest -Uri "http://127.0.0.1:8788/" -UseBasicParsing -TimeoutSec 3 | Out-Null; $alive = $true } catch {}
}

& $py (Join-Path $root "work\qa\mkform.py")
$items = (Get-Content (Join-Path $root "work\qa\items.json") -Raw | ConvertFrom-Json)
"问卷就绪：$($items.Count) 条  服务" + $(if ($alive) { "已在跑" } else { "启动失败" })

if (-not $NoOpen) {
    # 带时间戳参数，绕过浏览器缓存（踩过一次"问卷还是老的"）
    $url = "http://127.0.0.1:8788/?v=" + [DateTimeOffset]::Now.ToUnixTimeSeconds()
    Start-Process $url
    "已打开 $url"
}
if (-not $alive) { exit 1 }
