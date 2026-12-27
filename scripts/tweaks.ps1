param(
    [Parameter(Mandatory = $true)][string]$Job,
    [Parameter(Mandatory = $true)][string]$Result,
    [Parameter(Mandatory = $true)][string]$Logs,
    [switch]$Undo
)

$env:PSModulePath = "$PSHOME\Modules"

foreach ($file in Get-ChildItem -LiteralPath (Join-Path $PSScriptRoot 'winutil') -Filter '*.ps1' -ErrorAction Stop) {
    . $file.FullName
}

$work = Get-Content -LiteralPath $Job -Raw -Encoding UTF8 -ErrorAction Stop | ConvertFrom-Json -ErrorAction Stop

if ($work.winget) {
    $script:WingetPath = [string]$work.winget
    function winget {
        & $script:WingetPath @args
    }
} else {
    function winget {
        throw 'winget is not available to WinOSRust.'
    }
}

function Restart-WinOSRustExplorer {
    $session = [System.Diagnostics.Process]::GetCurrentProcess().SessionId
    Get-Process -Name explorer -ErrorAction SilentlyContinue |
        Where-Object { $_.SessionId -eq $session } |
        Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 2
    $running = Get-Process -Name explorer -ErrorAction SilentlyContinue | Where-Object { $_.SessionId -eq $session }
    if (-not $running) {
        Start-Process -FilePath (Join-Path $env:SystemRoot 'explorer.exe')
    }
}

$global:WinOSRustResult = $Result
$global:WinOSRustTweak = ''
$ExecutionContext.InvokeCommand.CommandNotFoundAction = {
    param($Name, $Lookup)
    if ($Name -match '^(Get|Set|Add|Remove|Update|Start)-Mp[A-Z]' -and -not (Get-Service -Name 'WinDefend' -ErrorAction SilentlyContinue)) {
        Add-Content -LiteralPath $global:WinOSRustResult -Value "nodefender $global:WinOSRustTweak" -Encoding Ascii -ErrorAction SilentlyContinue
        $Lookup.CommandScriptBlock = {
            Write-WinUtilLog -Level 'WARN' -Component 'Script' -Message 'Microsoft Defender is not on this PC; its part of the tweak does not apply.'
        }
        $Lookup.StopSearch = $true
    }
}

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
    Add-Content -LiteralPath $Result -Value "start $id" -Encoding Ascii -ErrorAction Stop
    $global:WinOSRustTweak = $id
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
