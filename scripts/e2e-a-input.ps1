# e2e-a 输入辅助（必须在 e2e-a 私有桌面上运行：窗口句柄只在所属桌面有效）
$ErrorActionPreference = "Stop"

if (-not ("E2eWin" -as [type])) {
Add-Type -Namespace '' -Name E2eWin -MemberDefinition @"
[DllImport("user32.dll", SetLastError=true)] public static extern bool PostMessageW(IntPtr h, uint msg, IntPtr w, IntPtr l);
[DllImport("user32.dll", SetLastError=true)] public static extern IntPtr SendMessageW(IntPtr h, uint msg, IntPtr w, IntPtr l);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, System.Text.StringBuilder s, int n);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
[DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
private delegate bool EnumProc(IntPtr h, IntPtr l);
[DllImport("user32.dll")] private static extern bool EnumWindows(EnumProc cb, IntPtr l);
[DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr h);
[StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
[StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
public static System.Collections.ArrayList ListWindows(string proc) {
    var list = new System.Collections.ArrayList();
    EnumWindows(delegate(IntPtr h, IntPtr l) {
        if (!IsWindowVisible(h)) return true;
        uint pid; GetWindowThreadProcessId(h, out pid);
        string pn = "";
        try { pn = System.Diagnostics.Process.GetProcessById((int)pid).ProcessName; } catch { return true; }
        if (!string.Equals(pn, proc, System.StringComparison.OrdinalIgnoreCase)) return true;
        RECT r; GetWindowRect(h, out r);
        var sb = new System.Text.StringBuilder(300); GetWindowTextW(h, sb, 300);
        list.Add(new object[] { h.ToInt64(), pid, r.Left, r.Top, r.Right - r.Left, r.Bottom - r.Top, sb.ToString() });
        return true;
    }, IntPtr.Zero);
    return list;
}
"@
}

function Get-Geom([Parameter(Mandatory)][IntPtr]$Hwnd) {
    $r = New-Object E2eWin+RECT; [void][E2eWin]::GetWindowRect($Hwnd, [ref]$r)
    $c = New-Object E2eWin+RECT; [void][E2eWin]::GetClientRect($Hwnd, [ref]$c)
    $p = New-Object E2eWin+POINT; $p.X = 0; $p.Y = 0; [void][E2eWin]::ClientToScreen($Hwnd, [ref]$p)
    $sb = New-Object System.Text.StringBuilder 512; [void][E2eWin]::GetWindowTextW($Hwnd, $sb, 512)
    [pscustomobject]@{ Title=$sb.ToString(); WinX=$r.Left; WinY=$r.Top; WinW=($r.Right-$r.Left); WinH=($r.Bottom-$r.Top); ClientW=$c.Right; ClientH=$c.Bottom; ClientX=$p.X; ClientY=$p.Y }
}

# 找到 e2e-a 桌面上的 orditex 主窗口（取面积最大的那个）
function Find-Orditex {
    $rows = [E2eWin]::ListWindows("orditex")
    if ($rows.Count -eq 0) { throw "no orditex window on this desktop" }
    $best = $null
    foreach ($r in $rows) { if ($null -eq $best -or ($r[4]*$r[5]) -gt ($best[4]*$best[5])) { $best = $r } }
    [IntPtr][int64]$best[0]
}
function List-Orditex {
    foreach ($r in [E2eWin]::ListWindows("orditex")) {
        "{0} pid={1} rect=({2},{3},{4}x{5}) title='{6}'" -f $r[0],$r[1],$r[2],$r[3],$r[4],$r[5],$r[6]
    }
}

function _L([int]$x, [int]$y) { [IntPtr](($y -shl 16) -bor ($x -band 0xFFFF)) }
function Post-Move([IntPtr]$Hwnd,[int]$x,[int]$y,[bool]$Down=$false) { [void][E2eWin]::PostMessageW($Hwnd,0x0200,[IntPtr]($(if($Down){1}else{0})),(_L $x $y)) }
function Post-Down([IntPtr]$Hwnd,[int]$x,[int]$y) { [void][E2eWin]::PostMessageW($Hwnd,0x0201,[IntPtr]1,(_L $x $y)) }
function Post-Up([IntPtr]$Hwnd,[int]$x,[int]$y)   { [void][E2eWin]::PostMessageW($Hwnd,0x0202,[IntPtr]0,(_L $x $y)) }
function Post-RDown([IntPtr]$Hwnd,[int]$x,[int]$y) { [void][E2eWin]::PostMessageW($Hwnd,0x0204,[IntPtr]2,(_L $x $y)) }
function Post-RUp([IntPtr]$Hwnd,[int]$x,[int]$y)   { [void][E2eWin]::PostMessageW($Hwnd,0x0205,[IntPtr]0,(_L $x $y)) }

function Post-ClickAt([IntPtr]$Hwnd,[int]$x,[int]$y,[int]$WaitMs=80) {
    Post-Move $Hwnd ($x-1) $y $false; Start-Sleep -Milliseconds 15
    Post-Move $Hwnd $x $y $false; Start-Sleep -Milliseconds 30
    Post-Down $Hwnd $x $y; Start-Sleep -Milliseconds 30
    Post-Up $Hwnd $x $y; Start-Sleep -Milliseconds $WaitMs
}
function Post-Drag([IntPtr]$Hwnd,[int]$X1,[int]$Y1,[int]$X2,[int]$Y2,[int]$Steps=10,[int]$StepMs=25,[bool]$HoldUp=$false) {
    Post-Move $Hwnd $X1 $Y1 $false; Start-Sleep -Milliseconds 40
    Post-Down $Hwnd $X1 $Y1; Start-Sleep -Milliseconds 60
    for ($i=1; $i -le $Steps; $i++) {
        $x=[int]($X1+($X2-$X1)*$i/$Steps); $y=[int]($Y1+($Y2-$Y1)*$i/$Steps)
        Post-Move $Hwnd $x $y $true; Start-Sleep -Milliseconds $StepMs
    }
    if (-not $HoldUp) { Post-Up $Hwnd $X2 $Y2; Start-Sleep -Milliseconds 80 }
}
function Send-NcHitTest([IntPtr]$Hwnd,[int]$sx,[int]$sy) { [E2eWin]::SendMessageW($Hwnd,0x0084,[IntPtr]0,(_L $sx $sy)) }
