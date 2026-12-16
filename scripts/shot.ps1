# 用 orditex 自己的截图能力抓一张"客户区"渲染图（毫秒级，不需要可见窗口）。
# 前提：用 --features screenshot 构建的 exe。
param(
  [string]$File = "",             # empty = start on the welcome page (no file opened)
  [Parameter(Mandatory=$true)][string]$Out,
  [string]$Render = "",     # hidden | line | all
  [string]$Exe = "",
  [string]$Find = "",             # open find bar with this query (draws hit highlights)
  [switch]$FindRegex,
  [string]$Theme = "",              # light | dark (screenshot the other palette)
  [string]$ProjectSearch = "",      # open the project search panel with this query
  [string]$Project = ""             # project root for --project-search
)
$root = Split-Path $PSScriptRoot -Parent
if (-not $Exe) { $Exe = Join-Path $root "target\shot\release\orditex.exe" }
if (-not (Test-Path $Exe)) { throw "没有截图版 exe：先 cargo build --release -p orditex-gui --features screenshot（CARGO_TARGET_DIR=target\shot）" }
$env:EFRAME_SCREENSHOT_TO = (Resolve-Path -LiteralPath (Split-Path $Out -Parent)).Path + "\" + (Split-Path $Out -Leaf)
try {
  $extra = @()
  if ($Find -ne "") { $extra += "--find=$Find" }
  if ($FindRegex) { $extra += "--find-regex" }
  if ($Theme -ne "") { $extra += "--theme=$Theme" }
  if ($Project -ne "") { $extra += "--project=$Project" }
  if ($ProjectSearch -ne "") { $extra += "--project-search=$ProjectSearch" }
  $cmdArgs = @()
  if ($File -ne "") { $cmdArgs += $File }
  if ($Render -ne "") { $cmdArgs += "--render=$Render" }
  $cmdArgs += $extra
  $quoted = @($cmdArgs | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } })
  $p = Start-Process -FilePath $Exe -ArgumentList $quoted -PassThru -Wait -NoNewWindow
} finally {
  Remove-Item Env:\EFRAME_SCREENSHOT_TO -ErrorAction SilentlyContinue
}
if (-not (Test-Path $Out)) { throw "没生成截图（exit=$($p.ExitCode)）" }
"OK $Out " + (Get-Item $Out).Length + " bytes"
