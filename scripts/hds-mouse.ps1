# hds-mouse.ps1 — 给 hds 的盲点击补上 WM_MOUSEMOVE
# 只在私有桌面的目标窗口上 PostMessage，不动真实光标（不抢用户鼠标）。
# 用法:
#   .\hds-mouse.ps1 -Hwnd 12345 -Ops "move:400:150;click"
#   .\hds-mouse.ps1 -Hwnd 12345 -Ops "move:120:300;down;move:300:300;up"
param([Parameter(Mandatory)][long]$Hwnd, [Parameter(Mandatory)][string]$Ops, [int]$Delay = 80)

Add-Type -Namespace W -Name U -MemberDefinition @"
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern IntPtr GetWindowLongPtr(IntPtr h, int i);
public static IntPtr P(int x, int y) { return (IntPtr)((y << 16) | (x & 0xFFFF)); }
"@
$WM_MOUSEMOVE = 0x0200; $WM_LBUTTONDOWN = 0x0201; $WM_LBUTTONUP = 0x0202
$WM_MK_LBUTTON = 0x0001
$h = [IntPtr]$Hwnd
foreach ($op in $Ops.Split(';')) {
  if (-not $op.Trim()) { continue }
  $p = $op.Trim().Split(':')
  switch ($p[0]) {
    'move' { $null = [W.U]::PostMessage($h, $WM_MOUSEMOVE, [IntPtr]::Zero, [W.U]::P([int]$p[1], [int]$p[2])) }
    'drag' { $null = [W.U]::PostMessage($h, $WM_MOUSEMOVE, [IntPtr]$WM_MK_LBUTTON, [W.U]::P([int]$p[1], [int]$p[2])) }
    'click' {
      $x = [int]$p[1]; $y = [int]$p[2]
      $null = [W.U]::PostMessage($h, $WM_MOUSEMOVE, [IntPtr]::Zero, [W.U]::P($x, $y))
      Start-Sleep -Milliseconds $Delay
      $null = [W.U]::PostMessage($h, $WM_LBUTTONDOWN, [IntPtr]1, [W.U]::P($x, $y))
      Start-Sleep -Milliseconds 40
      $null = [W.U]::PostMessage($h, $WM_LBUTTONUP, [IntPtr]::Zero, [W.U]::P($x, $y))
    }
    'down' { $x = [int]$p[1]; $y = [int]$p[2]
      $null = [W.U]::PostMessage($h, $WM_MOUSEMOVE, [IntPtr]::Zero, [W.U]::P($x, $y)); Start-Sleep -Milliseconds $Delay
      $null = [W.U]::PostMessage($h, $WM_LBUTTONDOWN, [IntPtr]1, [W.U]::P($x, $y)) }
    'up' { $x = [int]$p[1]; $y = [int]$p[2]
      $null = [W.U]::PostMessage($h, $WM_MOUSEMOVE, [IntPtr]$WM_MK_LBUTTON, [W.U]::P($x, $y)); Start-Sleep -Milliseconds $Delay
      $null = [W.U]::PostMessage($h, $WM_LBUTTONUP, [IntPtr]::Zero, [W.U]::P($x, $y)) }
  }
  Start-Sleep -Milliseconds $Delay
}
'posted'
