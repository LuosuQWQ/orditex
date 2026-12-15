param([Parameter(Mandatory=$true)][int]$Hwnd)
Add-Type -Namespace WS -Name Q -MemberDefinition @"
[DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr h);
[DllImport("user32.dll")] public static extern bool IsHungAppWindow(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr GetLastActivePopup(IntPtr h);
[DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
[DllImport("user32.dll")] public static extern int GetWindowTextLength(IntPtr h);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, System.Text.StringBuilder s, int n);
[DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, uint cmd);
"@
$h=[IntPtr]$Hwnd
"exists=" + [WS.Q]::IsWindow($h)
"enabled=" + [WS.Q]::IsWindowEnabled($h)
"hung=" + [WS.Q]::IsHungAppWindow($h)
$p=[WS.Q]::GetLastActivePopup($h)
"lastActivePopup=" + $p
if($p -ne [IntPtr]::Zero -and $p -ne $h){
  $sb=New-Object System.Text.StringBuilder 512
  [void][WS.Q]::GetWindowText($p,$sb,512)
  "popupTitle=" + $sb.ToString()
}
