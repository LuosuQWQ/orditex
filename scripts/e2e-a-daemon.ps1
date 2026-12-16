param([string]$Q = "D:\DeepSeekHarnessWork\projects\orditex\work\e2e-a\queue", [int]$Minutes = 180)
$ErrorActionPreference = "Continue"
. "D:\DeepSeekHarnessWork\projects\orditex\scripts\e2e-a-input.ps1"
$deadline = (Get-Date).AddMinutes($Minutes)
while ((Get-Date) -lt $deadline) {
    $files = @(Get-ChildItem -Path $Q -Filter *.ps1 -File -ErrorAction SilentlyContinue | Sort-Object Name)
    foreach ($f in $files) {
        $out = [System.IO.Path]::ChangeExtension($f.FullName, ".out")
        try { $res = (& $f.FullName *>&1 | Out-String) } catch { $res = "ERROR: $($_.Exception.Message)" }
        if ($null -eq $res) { $res = "" }
        Set-Content -Path $out -Value $res -Encoding UTF8
        Move-Item -Path $f.FullName -Destination (Join-Path $Q "done\$($f.Name)") -Force
    }
    if (Test-Path (Join-Path $Q "STOP")) { break }
    Start-Sleep -Milliseconds 200
}
