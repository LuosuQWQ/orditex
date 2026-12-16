# e2e-a 点击/多击/缓冲拖动 + WAL 重放工具（每个 step 脚本 dot-source 它）
$ErrorActionPreference = "Continue"

function _LL([int]$x, [int]$y) { [IntPtr](($y -shl 16) -bor ($x -band 0xFFFF)) }
function PM([IntPtr]$h,[int]$x,[int]$y,[int]$w) { [void][E2eWin]::PostMessageW($h,0x0200,[IntPtr]$w,(_LL $x $y)) }
function PD([IntPtr]$h,[int]$x,[int]$y) { [void][E2eWin]::PostMessageW($h,0x0201,[IntPtr]1,(_LL $x $y)) }
function PU([IntPtr]$h,[int]$x,[int]$y) { [void][E2eWin]::PostMessageW($h,0x0202,[IntPtr]0,(_LL $x $y)) }

# 一次 click = move,down,up 同一个 burst（不留空隙给 WM_MOUSELEAVE 清掉位置）
function Burst-Click([IntPtr]$h,[int]$x,[int]$y) {
    PM $h ($x-1) $y 0
    PM $h $x $y 0
    PD $h $x $y
    PU $h $x $y
}
# 多次点击：每次一个 burst，burst 之间 sleep（保证每次点击落在不同帧）
function Multi-Click([IntPtr]$h,[int]$x,[int]$y,[int]$n,[int]$GapMs=70) {
    for ($i=0; $i -lt $n; $i++) {
        Burst-Click $h $x $y
        if ($i -lt $n-1) { Start-Sleep -Milliseconds $GapMs }
    }
    Start-Sleep -Milliseconds 250
}
# 三拍拖动：press burst / move burst / release
function Burst-Drag([IntPtr]$h,[int]$x1,[int]$y1,[int]$x2,[int]$y2,[int]$Steps=12) {
    PM $h ($x1-1) $y1 0
    PM $h $x1 $y1 0
    PD $h $x1 $y1
    Start-Sleep -Milliseconds 120
    for ($i=1; $i -le $Steps; $i++) {
        $x = [int]($x1 + ($x2-$x1)*$i/$Steps); $y = [int]($y1 + ($y2-$y1)*$i/$Steps)
        PM $h $x $y 1
    }
    Start-Sleep -Milliseconds 120
    PU $h $x2 $y2
    Start-Sleep -Milliseconds 250
}

# 打一个字符（WM_KEYDOWN+WM_CHAR+WM_KEYUP），vsc 是虚拟键码
function Type-Char([IntPtr]$h,[int]$vk,[int]$scan,[string]$ch) {
    $lp = [IntPtr](($scan -shl 16) -bor 1)
    [void][E2eWin]::PostMessageW($h,0x0100,[IntPtr]$vk,$lp)
    Start-Sleep -Milliseconds 25
    [void][E2eWin]::PostMessageW($h,0x0102,[IntPtr]$vk,$lp)
    Start-Sleep -Milliseconds 25
    [void][E2eWin]::PostMessageW($h,0x0101,[IntPtr]$vk,[IntPtr](0xC0000000 -bor ($scan -shl 16) -bor 1))
    Start-Sleep -Milliseconds 150
}
function Type-Text([IntPtr]$h,[string]$s) {
    $map = @{ 'a'=@(0x41,0x1E); 'b'=@(0x42,0x30); 'c'=@(0x43,0x2E); 'd'=@(0x44,0x20); 'e'=@(0x45,0x12);
              'f'=@(0x46,0x21); 'g'=@(0x47,0x22); 'h'=@(0x48,0x23); 'i'=@(0x49,0x17); 'j'=@(0x4A,0x24);
              'k'=@(0x4B,0x25); 'l'=@(0x4C,0x26); 'm'=@(0x4D,0x32); 'n'=@(0x4E,0x31); 'o'=@(0x4F,0x18);
              'p'=@(0x50,0x19); 'q'=@(0x51,0x10); 'r'=@(0x52,0x13); 's'=@(0x53,0x1F); 't'=@(0x54,0x14);
              'u'=@(0x55,0x16); 'v'=@(0x56,0x2F); 'w'=@(0x57,0x11); 'x'=@(0x58,0x2D); 'y'=@(0x59,0x15);
              'z'=@(0x5A,0x2C); ' '=@(0x20,0x39); '1'=@(0x31,0x02); '2'=@(0x32,0x03); '3'=@(0x33,0x04) }
    foreach ($c in $s.ToCharArray()) {
        $k = $map[[string]$c]
        if ($null -ne $k) { Type-Char $h $k[0] $k[1] ([string]$c) }
    }
}
function Key-Down([IntPtr]$h,[int]$vk,[int]$scan) {
    [void][E2eWin]::PostMessageW($h,0x0100,[IntPtr]$vk,[IntPtr](($scan -shl 16) -bor 1)); Start-Sleep -Milliseconds 40
}
function Key-Up([IntPtr]$h,[int]$vk,[int]$scan) {
    [void][E2eWin]::PostMessageW($h,0x0101,[IntPtr]$vk,[IntPtr](0xC0000000 -bor ($scan -shl 16) -bor 1)); Start-Sleep -Milliseconds 60
}

# ---- WAL 重放：文件字节 + .orditex/wal/<key>.wal 的 start/end/text 拼接 ----
function Get-Buf([string]$file, [string]$walPath) {
    $b = [IO.File]::ReadAllBytes($file)
    $sb = New-Object System.Collections.Generic.List[byte]
    $sb.AddRange($b)
    if (Test-Path $walPath) {
        foreach ($line in (Get-Content $walPath -Encoding UTF8)) {
            if ([string]::IsNullOrWhiteSpace($line)) { continue }
            $o = $line | ConvertFrom-Json
            $ins = [Text.Encoding]::UTF8.GetBytes([string]$o.text)
            $s = [int]$o.start; $e = [int]$o.end
            $sb.RemoveRange($s, $e - $s)
            if ($ins.Length -gt 0) { $sb.InsertRange($s, $ins) }
        }
    }
    return [Text.Encoding]::UTF8.GetString($sb.ToArray())
}
function Wal-Tail([string]$walPath,[int]$n=3) {
    if (-not (Test-Path $walPath)) { "(no wal)" ; return }
    Get-Content $walPath -Encoding UTF8 | Select-Object -Last $n
}
