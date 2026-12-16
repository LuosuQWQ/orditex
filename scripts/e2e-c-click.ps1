# e2e-c-click.ps1 —— 私有桌面 orditex 窗口的批量点击注入（与 hd_click 同一机制：PostMessage，客户端坐标）
# 用途：需要几十次连续点击（如 20 次保存）时，一次脚本跑完，省掉几十个工具往返。
param(
  [Parameter(Mandatory=$true)][int]$Hwnd,
  [Parameter(Mandatory=$true)][string]$Seq,     # "740,400;178,133" 分号分隔的点击序列
  [int]$DelayMs = 140,
  [int]$DownGapMs = 30,
  [int]$MaxDelayMs = 4000                       # 每次点击后最长随机等待（模拟人手）
)
Add-Type -Namespace W -Name U -MemberDefinition @"
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
"@
function P([int]$x,[int]$y){ ([IntPtr](($y -shl 16) -bor ($x -band 0xFFFF))) }
$WM_MOUSEMOVE=0x0200; $WM_LBUTTONDOWN=0x0201; $WM_LBUTTONUP=0x0202
$h=[IntPtr]$Hwnd
$i=0
foreach($p in $Seq.Split(';')){
  if($p.Trim() -eq ''){ continue }
  $xy=$p.Split(','); $x=[int]$xy[0]; $y=[int]$xy[1]; $i++
  # 连发 prime-move / move / down / up（egui 每帧采样指针状态，必须让它是"移动过来再按下"）
  [void][W.U]::PostMessage($h,$WM_MOUSEMOVE,[IntPtr]0,(P ($x-6) ($y-4)))
  Start-Sleep -Milliseconds 45
  [void][W.U]::PostMessage($h,$WM_MOUSEMOVE,[IntPtr]0,(P $x $y))
  Start-Sleep -Milliseconds 45
  [void][W.U]::PostMessage($h,$WM_LBUTTONDOWN,[IntPtr]1,(P $x $y))
  Start-Sleep -Milliseconds $DownGapMs
  [void][W.U]::PostMessage($h,$WM_LBUTTONUP,[IntPtr]0,(P $x $y))
  Start-Sleep -Milliseconds $DelayMs
  Write-Output ("click #{0} at ({1},{2})" -f $i,$x,$y)
}
