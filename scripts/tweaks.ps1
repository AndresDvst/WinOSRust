param(
    [Parameter(Mandatory = $true)][string]$Job,
    [Parameter(Mandatory = $true)][string]$Result,
    [Parameter(Mandatory = $true)][string]$Logs,
    [switch]$Undo
)

foreach ($file in Get-ChildItem -LiteralPath (Join-Path $PSScriptRoot 'winutil') -Filter '*.ps1' -ErrorAction Stop) {
    . $file.FullName
}

$work = Get-Content -LiteralPath $Job -Raw -Encoding UTF8 -ErrorAction Stop | ConvertFrom-Json -ErrorAction Stop
$sync = [hashtable]::Synchronized(@{
    configs = @{ tweaks = $work.tweaks }
    winutildir = $Logs
})
$global:WinUtilJobErrorCount = 0
$ids = @($work.ids)
if ($Undo) {
    [array]::Reverse($ids)
}

$failed = 0
foreach ($id in $ids) {
    $before = [int]$global:WinUtilJobErrorCount
    $ok = $true
    try {
        Invoke-WinUtilTweaks -CheckBox $id -undo $Undo.IsPresent
    } catch {
        $ok = $false
        Write-Warning "$id`: $($_.Exception.Message)"
    }
    if ([int]$global:WinUtilJobErrorCount -gt $before) {
        $ok = $false
    }
    if ($ok) {
        $line = "ok $id"
    } else {
        $line = "failed $id"
        $failed++
    }
    Add-Content -LiteralPath $Result -Value $line -Encoding Ascii -ErrorAction Stop
}

Close-WinUtilLog
if ($failed -gt 0) {
    exit 1
}
exit 0
