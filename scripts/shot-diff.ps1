# 金标图回归：重新截图并与 tests\snapshots 里的基准比像素。
#   .\scripts\shot-diff.ps1            # 比对，超阈值就失败
#   .\scripts\shot-diff.ps1 -Update    # 刷新基准
param([switch]$Update, [int]$Tolerance = 200)
$root = Split-Path $PSScriptRoot -Parent
$fixture = Join-Path $root "tests\snapshots\fixture-glyph.md"
$modes = @{ "hidden" = "render-hidden"; "cursorline" = "render-cursorline"; "all" = "render-all" }
$py = Join-Path (Split-Path (Get-Command python -ErrorAction SilentlyContinue).Source -Parent) "python.exe"
$fail = 0
foreach ($m in $modes.Keys) {
  $name = $modes[$m]
  $tmp = Join-Path $root "work\snap-$name.png"
  & (Join-Path $PSScriptRoot "shot.ps1") -File $fixture -Out $tmp -Render $m | Out-Null
  $golden = Join-Path $root "tests\snapshots\$name.png"
  if ($Update -or -not (Test-Path $golden)) {
    Copy-Item $tmp $golden -Force
    "更新基准 $name"
    continue
  }
  $diff = & "C:\Users\Administrator\.dsh\dsh-runtimes\dsh-primary-runtime\dependencies\python\python.exe" -c @"
from PIL import Image, ImageChops
import sys
a = Image.open(r'$golden').convert('RGB'); b = Image.open(r'$tmp').convert('RGB')
if a.size != b.size:
    print('SIZE'); sys.exit(0)
# 只比编辑区：侧栏的选中态/滚动位置不是我们要守的东西
BOX = (197, 36, 1279, 774)
a = a.crop(BOX); b = b.crop(BOX)
d = ImageChops.difference(a, b)
n = sum(1 for p in d.getdata() if p != (0,0,0))
print(n)
"@
  if ($diff -eq "SIZE") { "FAIL $name 尺寸变了"; $fail++; continue }
  if ([int]$diff -gt $Tolerance) { "FAIL $name 差异像素 $diff > $Tolerance"; $fail++ }
  else { "ok   $name 差异 $diff" }
}
if ($fail -gt 0) { exit 1 } else { "全部通过" }
