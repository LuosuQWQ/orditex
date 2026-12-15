param([string]$Root, [string]$Exe, [string]$Render = "all", [string[]]$Files = @())
$env:LUMEN_RESIZE_LOG = "1"
$env:LUMEN_SIDEBAR_LOG = "1"
$env:LUMEN_PAL_LOG = "1"
$env:LUMEN_MEM_LOG = "1"
Set-Location $Root
$a = @("--project=$Root", "--render=$Render") + $Files
& $Exe @a
