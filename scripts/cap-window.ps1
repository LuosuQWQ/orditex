# cap-window.ps1 - 截取窗口到 PNG。默认后台抓（PrintWindow），不抢焦点、不打扰前台
# 用法: .\scripts\cap-window.ps1 -ProcessName Scrivener -OutFile out\refs\scrivener.png
#   -Restore     窗口最小化时先还原
#   -Foreground  后台抓不到（GPU 合成窗口会返回空白）时，抢前台后抓屏 —— 会打断你
param(
  [Parameter(Mandatory=$true)][string]$ProcessName,
  [Parameter(Mandatory=$true)][string]$OutFile,
  [switch]$Restore,
  [switch]$Foreground,
  [int]$MinContent = 8,
  [int]$ProcessId = 0,
  [switch]$MinimizeAfter
)
$OutFile = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutFile)
Add-Type -AssemblyName System.Drawing
if (-not ("WinCap3" -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot "win-capture.cs") }
[WinCap3]::SetProcessDPIAware() | Out-Null

if ($ProcessId -ne 0) {
  $proc = Get-Process -Id $ProcessId -ErrorAction SilentlyContinue
} else {
  $proc = Get-Process -Name $ProcessName -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1
}
if (-not $proc) { Write-Output "NO_WINDOW for $ProcessName"; exit 1 }
$h = $proc.MainWindowHandle
if ($Restore -and [WinCap3]::IsIconic($h)) { [WinCap3]::ShowWindow($h, 9) | Out-Null; Start-Sleep -Milliseconds 800 }

$r = New-Object WinCap3+RECT
[WinCap3]::GetWindowRect($h, [ref]$r) | Out-Null
$w = $r.R - $r.L
$ht = $r.B - $r.T
New-Item -ItemType Directory -Force -Path (Split-Path $OutFile) | Out-Null

function Measure-Content($bmp) {
  $c0 = $bmp.GetPixel(0, 0)
  $diff = 0
  $total = 0
  for ($y = 0; $y -lt $bmp.Height; $y += 13) {
    for ($x = 0; $x -lt $bmp.Width; $x += 13) {
      $c = $bmp.GetPixel($x, $y)
      $total = $total + 1
      if (([math]::Abs($c.R - $c0.R) + [math]::Abs($c.G - $c0.G) + [math]::Abs($c.B - $c0.B)) -gt 18) { $diff = $diff + 1 }
    }
  }
  if ($total -eq 0) { return 0 }
  return [math]::Round(100.0 * $diff / $total, 1)
}

# 1) 后台抓
$bmp = New-Object System.Drawing.Bitmap($w, $ht)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$hdc = $g.GetHdc()
$ok = [WinCap3]::PrintWindowFull($h, $hdc)
$g.ReleaseHdc($hdc)
$g.Dispose()
$ratio = Measure-Content $bmp

if ($ok -and $ratio -ge $MinContent) {
  $bmp.Save($OutFile, [System.Drawing.Imaging.ImageFormat]::Png)
  $bmp.Dispose()
  Write-Output ("OK(bg) {0} {1}x{2} content={3}% title={4}" -f $OutFile, $w, $ht, $ratio, $proc.MainWindowTitle)
  if ($MinimizeAfter) { [WinCap3]::ShowWindow($h, 6) | Out-Null }
  exit 0
}
$bmp.Dispose()

if (-not $Foreground) {
  Write-Output ("BLANK(bg) content={0}% ok={1} size={2}x{3} app={4}" -f $ratio, $ok, $w, $ht, $ProcessName)
  exit 2
}

# 2) 兜底: 抢前台 + 抓屏
$forced = $false
for ($i = 0; $i -lt 4 -and -not $forced; $i++) { $forced = [WinCap3]::ForceForeground($h); Start-Sleep -Milliseconds 400 }
Start-Sleep -Milliseconds 900
$r2 = New-Object WinCap3+RECT
[WinCap3]::GetWindowRect($h, [ref]$r2) | Out-Null
$w = $r2.R - $r2.L
$ht = $r2.B - $r2.T
$bmp2 = New-Object System.Drawing.Bitmap($w, $ht)
$g2 = [System.Drawing.Graphics]::FromImage($bmp2)
$g2.CopyFromScreen($r2.L, $r2.T, 0, 0, (New-Object System.Drawing.Size($w, $ht)))
$bmp2.Save($OutFile, [System.Drawing.Imaging.ImageFormat]::Png)
$g2.Dispose()
$bmp2.Dispose()
Write-Output ("OK(fg) {0} {1}x{2} forced={3} title={4}" -f $OutFile, $w, $ht, $forced, $proc.MainWindowTitle)
if ($MinimizeAfter) { [WinCap3]::ShowWindow($h, 6) | Out-Null }
exit 0

