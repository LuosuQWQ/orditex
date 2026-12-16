param([string]$Root, [string]$Exe, [string]$Render = "all", [string[]]$Files = @())
$env:ORDITEX_RESIZE_LOG = "1"
$env:ORDITEX_SIDEBAR_LOG = "1"
$env:ORDITEX_PAL_LOG = "1"
$env:ORDITEX_MEM_LOG = "1"
Set-Location $Root
$a = @("--project=$Root", "--render=$Render") + $Files
& $Exe @a
