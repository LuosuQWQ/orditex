# test-build-isolation.ps1 -- 隔离脚本测试（P0-05）
# 不启动真实 Orditex/GUI：只用改名后的系统 timeout.exe 作为无关同名休眠进程，
# cargo 用函数桩替代，脚本在临时目录的副本上运行。
# 用法: powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\test-build-isolation.ps1
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$script:RepoRoot = Split-Path -Parent $PSScriptRoot
$script:Failures = New-Object System.Collections.Generic.List[string]
$global:OrditexIsolationTestState = $null
$script:LastThrown = $null

function Add-Check {
    param([bool]$Ok, [string]$Message)
    if ($Ok) { Write-Host ("PASS  " + $Message) -ForegroundColor Green }
    else { Write-Host ("FAIL  " + $Message) -ForegroundColor Red; [void]$script:Failures.Add($Message) }
}

function New-TempRoot {
    param([string]$Tag)
    $dir = Join-Path ([IO.Path]::GetTempPath()) ("orditex-iso-{0}-{1}-{2}" -f $Tag, $PID, [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $dir -Force | Out-Null
    return $dir
}

function New-ScriptRoot {
    param([string]$Tag)
    $root = New-TempRoot $Tag
    $scripts = Join-Path $root 'scripts'
    New-Item -ItemType Directory -Path $scripts -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $script:RepoRoot 'scripts\ci.ps1') -Destination (Join-Path $scripts 'ci.ps1')
    Copy-Item -LiteralPath (Join-Path $script:RepoRoot 'scripts\package.ps1') -Destination (Join-Path $scripts 'package.ps1')
    # 只记录参数、绝不启动 GUI 的 check-invariants 桩；ci.ps1 调用的是临时根下的这个桩。
    $stub = @(
        'param([switch]$SkipGui)',
        '$p = Join-Path $PSScriptRoot "checkinv-args.txt"',
        'Add-Content -LiteralPath $p -Value ("SkipGui=" + [bool]$SkipGui) -Encoding UTF8',
        'exit 0'
    ) -join "`r`n"
    [IO.File]::WriteAllText((Join-Path $scripts 'check-invariants.ps1'), $stub, (New-Object Text.UTF8Encoding($true)))
    return $root
}

function Initialize-PackageRoot {
    param([string]$Root)
    $utf8 = New-Object Text.UTF8Encoding($false)
    [IO.File]::WriteAllText((Join-Path $Root 'Cargo.toml'), "[package]`nname = `"iso-test`"`nversion = `"9.9.9-iso`"`n", $utf8)
    $rel = Join-Path $Root 'target\release'
    New-Item -ItemType Directory -Path $rel -Force | Out-Null
    foreach ($name in @('orditex.exe', 'orditex-cli.exe')) {
        [IO.File]::WriteAllText((Join-Path $rel $name), ('SHARED-SENTINEL-' + $name), $utf8)
    }
}

function Read-TextFile {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $null }
    return [IO.File]::ReadAllText($Path, [Text.Encoding]::UTF8)
}

function Test-ProcessAlive {
    param([int]$ProcessId)
    try {
        $p = [System.Diagnostics.Process]::GetProcessById($ProcessId)
        return (-not $p.HasExited)
    } catch { return $false }
}

function Start-DummyOrditex {
    param([string]$Root)
    $binDir = Join-Path $Root ('dummybin-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $binDir -Force | Out-Null
    $exe = Join-Path $binDir 'orditex.exe'
    Copy-Item -LiteralPath (Join-Path $env:SystemRoot 'System32\timeout.exe') -Destination $exe -Force
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $exe
    $psi.Arguments = '/t 180 /nobreak'
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $p = [System.Diagnostics.Process]::Start($psi)
    Start-Sleep -Milliseconds 150
    if ($p.HasExited) { throw 'dummy timeout process exited early' }
    return $p.Id
}

function Stop-OwnDummy {
    param([int[]]$Pids)
    foreach ($dpid in $Pids) {
        try {
            $p = [System.Diagnostics.Process]::GetProcessById($dpid)
            if (-not $p.HasExited) { $p.Kill(); $p.WaitForExit(3000) | Out-Null }
        } catch { }
    }
}

function Invoke-TestScript {
    param([string]$Path, [string[]]$ScriptArgs = @(), [hashtable]$Named = @{})
    $script:LastThrown = $null
    try { & $Path @ScriptArgs @Named | Out-Host }
    catch { $script:LastThrown = $_ }
    return ($null -eq $script:LastThrown)
}

# 仅向脚本暴露本测试自己启动的 dummy 进程；宿主的真实 orditex 永远不会出现在 Get-Process 结果里，
# 因此即使运行修复前的旧脚本，也绝不可能结束用户实例。
function Get-Process {
    [CmdletBinding()]
    param(
        [Parameter(Position = 0)][string]$Name,
        [int[]]$Id
    )
    if ($PSBoundParameters.ContainsKey('Id')) {
        return (Microsoft.PowerShell.Management\Get-Process -Id $Id -ErrorAction SilentlyContinue)
    }
    if ($Name -ieq 'orditex' -and $null -ne $global:OrditexIsolationTestState -and $null -ne $global:OrditexIsolationTestState.DummyPids) {
        $out = @()
        foreach ($dpid in $global:OrditexIsolationTestState.DummyPids) {
            try {
                $p = Microsoft.PowerShell.Management\Get-Process -Id $dpid -ErrorAction Stop
                if ($p.ProcessName -ieq 'orditex') { $out += $p }
            } catch { }
        }
        return $out
    }
    return @()
}

# cargo 函数桩：test 均成功；build 可按 State.BuildMode 模拟失败、目标占用或隔离产物写入。
function cargo {
    $arguments = @($args)
    $st = $global:OrditexIsolationTestState
    if ($null -eq $st) { $global:LASTEXITCODE = 1; return }
    if ($st.Log) { Add-Content -LiteralPath $st.Log -Value ('cargo ' + ($arguments -join ' ')) -Encoding UTF8 }
    if ($arguments -contains 'test') {
        $global:LASTEXITCODE = [int]$st.TestExit
        return
    }
    if ($st.BuildMode -eq 'fail') {
        Write-Host 'simulated build failure'
        $global:LASTEXITCODE = 1
        return
    }
    $targetDir = $null
    for ($i = 0; $i -lt $arguments.Count; $i++) {
        $a = [string]$arguments[$i]
        if ($a -eq '--target-dir' -and ($i + 1) -lt $arguments.Count) { $targetDir = [string]$arguments[$i + 1] }
        elseif ($a -like '--target-dir=*') { $targetDir = $a.Substring('--target-dir='.Length) }
    }
    if (-not $targetDir -and $env:CARGO_TARGET_DIR) { $targetDir = $env:CARGO_TARGET_DIR }
    if ($st.BuildMode -eq 'occupied') {
        $base = $targetDir
        if (-not $base) { $base = Join-Path $st.Root 'target' }
        $gui = Join-Path (Join-Path $base 'release') 'orditex.exe'
        try {
            $fs = [System.IO.File]::Open($gui, [System.IO.FileMode]::OpenOrCreate, [System.IO.FileAccess]::Write, [System.IO.FileShare]::None)
            $fs.Dispose()
            Write-Host ('simulated target occupied: ' + $gui)
        } catch {
            Write-Host ('simulated target occupied (locked): ' + $_.Exception.Message)
        }
        $global:LASTEXITCODE = 1
        return
    }
    if ($st.BuildMode -eq 'ok') {
        if ($targetDir) {
            $rel = Join-Path $targetDir 'release'
            New-Item -ItemType Directory -Path $rel -Force | Out-Null
            $utf8 = New-Object Text.UTF8Encoding($false)
            $marker = [string]$st.BuildMarker
            [IO.File]::WriteAllText((Join-Path $rel 'orditex.exe'), ($marker + '-GUI'), $utf8)
            [IO.File]::WriteAllText((Join-Path $rel 'orditex-cli.exe'), ($marker + '-CLI'), $utf8)
        }
        $global:LASTEXITCODE = 0
        return
    }
    $global:LASTEXITCODE = 1
}

# ---------------------------------------------------------------- 用例 1：ci.ps1 构建失败不杀同名进程
$root = $null; $pids = @()
try {
    $root = New-ScriptRoot 'ci-fail'
    $pids += Start-DummyOrditex $root
    $pids += Start-DummyOrditex $root
    $global:OrditexIsolationTestState = @{ Root = $root; DummyPids = $pids; Log = (Join-Path $root 'cargo.log'); TestExit = 0; BuildMode = 'fail'; BuildMarker = 'ISOLATED-CI' }
    $ok = Invoke-TestScript (Join-Path $root 'scripts\ci.ps1') @()
    Add-Check (-not $ok) 'ci.ps1 构建失败时明确抛出失败'
    foreach ($dpid in $pids) { Add-Check (Test-ProcessAlive $dpid) ("ci.ps1 构建失败不杀无关同名进程 pid=$dpid") }
    $argsLog = Read-TextFile (Join-Path $root 'scripts\checkinv-args.txt')
    Add-Check ($null -ne $argsLog -and $argsLog.Contains('SkipGui=True')) ("ci.ps1 调 check-invariants 时传入 -SkipGui（实际: " + $argsLog + "）")
    $cargoLog = Read-TextFile (Join-Path $root 'cargo.log')
    Add-Check ($null -ne $cargoLog -and $cargoLog.Contains('--target-dir')) ("ci.ps1 release 构建传入隔离 --target-dir（实际: " + $cargoLog + "）")
} catch {
    Add-Check $false ('ci 构建失败用例异常: ' + $_.Exception.Message)
} finally {
    Stop-OwnDummy $pids
    $global:OrditexIsolationTestState = $null
    if ($root) { Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue }
}

# ---------------------------------------------------------------- 用例 2：package.ps1 构建失败不杀同名进程
$root = $null; $pids = @()
try {
    $root = New-ScriptRoot 'pkg-fail'
    Initialize-PackageRoot $root
    $pids += Start-DummyOrditex $root
    $pids += Start-DummyOrditex $root
    $global:OrditexIsolationTestState = @{ Root = $root; DummyPids = $pids; Log = (Join-Path $root 'cargo.log'); TestExit = 0; BuildMode = 'fail'; BuildMarker = 'ISOLATED-PKG' }
    $ok = Invoke-TestScript (Join-Path $root 'scripts\package.ps1') @()
    Add-Check (-not $ok) 'package.ps1 构建失败时明确抛出失败'
    foreach ($dpid in $pids) { Add-Check (Test-ProcessAlive $dpid) ("package.ps1 构建失败不杀无关同名进程 pid=$dpid") }
    Add-Check (-not (Test-Path -LiteralPath (Join-Path $root 'out\orditex-9.9.9-iso-win64.zip'))) '构建失败不生成发布 zip'
} catch {
    Add-Check $false ('package 构建失败用例异常: ' + $_.Exception.Message)
} finally {
    Stop-OwnDummy $pids
    $global:OrditexIsolationTestState = $null
    if ($root) { Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue }
}

# ---------------------------------------------------------------- 用例 3：目标被占用明确失败
$root = $null; $pids = @(); $locks = @()
try {
    $root = New-ScriptRoot 'pkg-occupied'
    Initialize-PackageRoot $root
    $utf8 = New-Object Text.UTF8Encoding($false)
    $sharedGui = Join-Path $root 'target\release\orditex.exe'
    $sharedCli = Join-Path $root 'target\release\orditex-cli.exe'
    $isoRel = Join-Path $root 'target\package-isolated\release'
    New-Item -ItemType Directory -Path $isoRel -Force | Out-Null
    $isoGui = Join-Path $isoRel 'orditex.exe'
    $isoCli = Join-Path $isoRel 'orditex-cli.exe'
    [IO.File]::WriteAllText($sharedGui, 'OCCUPIED-ORIGINAL-SHARED-GUI', $utf8)
    [IO.File]::WriteAllText($sharedCli, 'OCCUPIED-ORIGINAL-SHARED-CLI', $utf8)
    [IO.File]::WriteAllText($isoGui, 'OCCUPIED-ORIGINAL-ISO-GUI', $utf8)
    [IO.File]::WriteAllText($isoCli, 'OCCUPIED-ORIGINAL-ISO-CLI', $utf8)
    # 独占打开两侧 GUI/CLI，模拟产物被占用（只锁临时目录里的合成文件）。
    foreach ($f in @($sharedGui, $sharedCli, $isoGui, $isoCli)) {
        $locks += [System.IO.File]::Open($f, [System.IO.FileMode]::Open, [System.IO.FileAccess]::ReadWrite, [System.IO.FileShare]::None)
    }
    $pids += Start-DummyOrditex $root
    $pids += Start-DummyOrditex $root
    $global:OrditexIsolationTestState = @{ Root = $root; DummyPids = $pids; Log = (Join-Path $root 'cargo.log'); TestExit = 0; BuildMode = 'occupied'; BuildMarker = 'ISOLATED-OCC' }
    $ok = Invoke-TestScript (Join-Path $root 'scripts\package.ps1') @()
    Add-Check (-not $ok) 'package.ps1 目标被占用时明确抛出失败'
    foreach ($dpid in $pids) { Add-Check (Test-ProcessAlive $dpid) ("目标被占用时不杀无关同名进程 pid=$dpid") }
    Add-Check (-not (Test-Path -LiteralPath (Join-Path $root 'out\orditex-9.9.9-iso-win64.zip'))) '目标被占用失败时不生成发布 zip'
    $locks | ForEach-Object { $_.Dispose() }; $locks = @()
    Add-Check ((Read-TextFile $sharedGui) -eq 'OCCUPIED-ORIGINAL-SHARED-GUI') '占用失败后共享 target\release 哨兵内容不变'
    Add-Check ((Read-TextFile $isoGui) -eq 'OCCUPIED-ORIGINAL-ISO-GUI') '占用失败后隔离产物哨兵内容不变'
} catch {
    Add-Check $false ('package 目标占用用例异常: ' + $_.Exception.Message)
} finally {
    foreach ($s in $locks) { try { $s.Dispose() } catch { } }
    Stop-OwnDummy $pids
    $global:OrditexIsolationTestState = $null
    if ($root) { Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue }
}
# ---------------------------------------------------------------- 用例 4：打包读取本次隔离产物，而不是共享 target\release 哨兵
$root = $null; $pids = @()
try {
    $root = New-ScriptRoot 'pkg-isolated'
    Initialize-PackageRoot $root
    $pids += Start-DummyOrditex $root
    $pids += Start-DummyOrditex $root
    $global:OrditexIsolationTestState = @{ Root = $root; DummyPids = $pids; Log = (Join-Path $root 'cargo.log'); TestExit = 0; BuildMode = 'ok'; BuildMarker = 'ISOLATED-BUILD-ABC' }
    $ok = Invoke-TestScript (Join-Path $root 'scripts\package.ps1') @()
    Add-Check $ok 'package.ps1 默认隔离构建打包成功'
    foreach ($dpid in $pids) { Add-Check (Test-ProcessAlive $dpid) ("隔离打包不杀无关同名进程 pid=$dpid") }
    Add-Check ((Read-TextFile (Join-Path $root 'target\release\orditex.exe')) -eq 'SHARED-SENTINEL-orditex.exe') '共享 target\release 的 GUI 哨兵未被改写'
    Add-Check ((Read-TextFile (Join-Path $root 'target\release\orditex-cli.exe')) -eq 'SHARED-SENTINEL-orditex-cli.exe') '共享 target\release 的 CLI 哨兵未被改写'
    $isoGui = Read-TextFile (Join-Path $root 'target\package-isolated\release\orditex.exe')
    $isoCli = Read-TextFile (Join-Path $root 'target\package-isolated\release\orditex-cli.exe')
    Add-Check ($isoGui -eq 'ISOLATED-BUILD-ABC-GUI') ('隔离目录 GUI 来自本次构建桩（实际: ' + $isoGui + '）')
    Add-Check ($isoCli -eq 'ISOLATED-BUILD-ABC-CLI') ('隔离目录 CLI 来自本次构建桩（实际: ' + $isoCli + '）')
    $zip = Join-Path $root 'out\orditex-9.9.9-iso-win64.zip'
    Add-Check (Test-Path -LiteralPath $zip -PathType Leaf) '发布 zip 已生成'
    if (Test-Path -LiteralPath $zip -PathType Leaf) {
        $extract = Join-Path $root 'extract'
        Expand-Archive -LiteralPath $zip -DestinationPath $extract -Force
        $pkgGui = Read-TextFile (Join-Path $extract 'orditex.exe')
        $pkgCli = Read-TextFile (Join-Path $extract 'orditex-cli.exe')
        Add-Check ($pkgGui -eq 'ISOLATED-BUILD-ABC-GUI') ('zip 内 GUI 是隔离构建产物而非共享哨兵（实际: ' + $pkgGui + '）')
        Add-Check ($pkgCli -eq 'ISOLATED-BUILD-ABC-CLI') ('zip 内 CLI 是隔离构建产物而非共享哨兵（实际: ' + $pkgCli + '）')
        Add-Check (@(Get-ChildItem -LiteralPath $extract -Force).Count -eq 2) 'zip 内只包含两个 exe'
    }
} catch {
    Add-Check $false ('隔离产物打包用例异常: ' + $_.Exception.Message)
} finally {
    Stop-OwnDummy $pids
    $global:OrditexIsolationTestState = $null
    if ($root) { Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue }
}

# ---------------------------------------------------------------- 用例 5：-SkipBuild 必须显式提供可信隔离产物目录
$root = $null; $pids = @()
try {
    $root = New-ScriptRoot 'pkg-skip'
    Initialize-PackageRoot $root
    $pids += Start-DummyOrditex $root
    $global:OrditexIsolationTestState = @{ Root = $root; DummyPids = $pids; Log = (Join-Path $root 'cargo.log'); TestExit = 0; BuildMode = 'ok'; BuildMarker = 'SHOULD-NOT-BUILD' }
    $ok = Invoke-TestScript (Join-Path $root 'scripts\package.ps1') -Named @{ SkipBuild = $true }
    Add-Check (-not $ok) '-SkipBuild 不提供 ArtifactDir 时明确抛出失败'
    Add-Check (Test-ProcessAlive $pids[0]) '-SkipBuild 缺少 ArtifactDir 时不杀无关同名进程'
    Add-Check ((Read-TextFile (Join-Path $root 'target\release\orditex.exe')) -eq 'SHARED-SENTINEL-orditex.exe') '-SkipBuild 缺少 ArtifactDir 不打包共享哨兵'
    $ok2 = Invoke-TestScript (Join-Path $root 'scripts\package.ps1') -Named @{ SkipBuild = $true; ArtifactDir = (Join-Path $root 'target\release') }
    Add-Check (-not $ok2) '-SkipBuild 指向共享 target\release 时必须拒绝'
    Add-Check (Test-ProcessAlive $pids[0]) '-SkipBuild 拒绝共享目录时不杀无关同名进程'
} catch {
    Add-Check $false ('-SkipBuild 校验用例异常: ' + $_.Exception.Message)
} finally {
    Stop-OwnDummy $pids
    $global:OrditexIsolationTestState = $null
    if ($root) { Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue }
}

# ---------------------------------------------------------------- 用例 5b：-SkipBuild 显式提供隔离目录可正常打包
$root = $null; $pids = @()
try {
    $root = New-ScriptRoot 'pkg-skip-ok'
    Initialize-PackageRoot $root
    $utf8 = New-Object Text.UTF8Encoding($false)
    $isoRel = Join-Path $root 'target\package-isolated\release'
    New-Item -ItemType Directory -Path $isoRel -Force | Out-Null
    [IO.File]::WriteAllText((Join-Path $isoRel 'orditex.exe'), 'EXPLICIT-ISO-GUI', $utf8)
    [IO.File]::WriteAllText((Join-Path $isoRel 'orditex-cli.exe'), 'EXPLICIT-ISO-CLI', $utf8)
    $pids += Start-DummyOrditex $root
    $global:OrditexIsolationTestState = @{ Root = $root; DummyPids = $pids; Log = (Join-Path $root 'cargo.log'); TestExit = 0; BuildMode = 'fail'; BuildMarker = 'NONE' }
    $ok = Invoke-TestScript (Join-Path $root 'scripts\package.ps1') -Named @{ SkipBuild = $true; ArtifactDir = $isoRel }
    Add-Check $ok '-SkipBuild 显式提供隔离目录时可正常打包'
    Add-Check (Test-ProcessAlive $pids[0]) '-SkipBuild 显式打包不杀无关同名进程'
    $zip = Join-Path $root 'out\orditex-9.9.9-iso-win64.zip'
    if (Test-Path -LiteralPath $zip -PathType Leaf) {
        $extract = Join-Path $root 'extract'
        Expand-Archive -LiteralPath $zip -DestinationPath $extract -Force
        Add-Check ((Read-TextFile (Join-Path $extract 'orditex.exe')) -eq 'EXPLICIT-ISO-GUI') '-SkipBuild 显式目录的 GUI 进入发布包'
        Add-Check ((Read-TextFile (Join-Path $extract 'orditex-cli.exe')) -eq 'EXPLICIT-ISO-CLI') '-SkipBuild 显式目录的 CLI 进入发布包'
    } else { Add-Check $false '-SkipBuild 显式隔离目录应生成发布 zip' }
} catch {
    Add-Check $false ('-SkipBuild 显式目录用例异常: ' + $_.Exception.Message)
} finally {
    Stop-OwnDummy $pids
    $global:OrditexIsolationTestState = $null
    if ($root) { Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue }
}

# ---------------------------------------------------------------- 静态约束：package.ps1 仍需通过 product_clear_data.rs 的静态断言
$pkgText = Read-TextFile (Join-Path $script:RepoRoot 'scripts\package.ps1')
$ciText = Read-TextFile (Join-Path $script:RepoRoot 'scripts\ci.ps1')
Add-Check ($null -ne $pkgText -and $pkgText.Contains('$staged.Count -ne 2') -and $pkgText.Contains('orditex-cli.exe') -and -not $pkgText.Contains('Copy-Item "assets\orditex.ico"') -and -not $pkgText.Contains('Copy-Item $installPath')) 'package.ps1 保留两个自包含 exe 的静态断言'
Add-Check ($null -ne $pkgText -and $null -ne $ciText -and (-not ($pkgText -match 'Get-Process\s+orditex')) -and (-not ($ciText -match 'Get-Process\s+orditex'))) 'ci.ps1/package.ps1 不再按进程名 Get-Process orditex'

Write-Host ''
if ($script:Failures.Count -gt 0) {
    Write-Host ("FAILED: {0} 项失败" -f $script:Failures.Count) -ForegroundColor Red
    exit 1
} else {
    Write-Host 'ALL PASS: build/package isolation checks passed' -ForegroundColor Green
    exit 0
}