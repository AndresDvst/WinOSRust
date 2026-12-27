param(
    [Parameter(Mandatory = $true)][string]$Job,
    [Parameter(Mandatory = $true)][string]$Result
)

$env:PSModulePath = "$PSHOME\Modules"

$ErrorActionPreference = 'Stop'

function Write-Result([string]$Line) {
    Add-Content -LiteralPath $Result -Value $Line -Encoding UTF8
}

$work = Get-Content -LiteralPath $Job -Raw -Encoding UTF8 | ConvertFrom-Json
$all = [bool]$work.all
$ids = @($work.ids | ForEach-Object { ([guid][string]$_).ToString() })

$session = New-Object -ComObject 'Microsoft.Update.Session'
$session.ClientApplicationID = 'WinOSRust'
$found = $session.CreateUpdateSearcher().Search("IsInstalled=0 and Type='Driver' and IsHidden=0")

$chosen = New-Object -ComObject 'Microsoft.Update.UpdateColl'
foreach ($u in $found.Updates) {
    $id = [string]$u.Identity.UpdateID
    if ($all -and ([string]$u.DriverClass -eq 'Firmware' -or [string]$u.Title -match '\b(Firmware|BIOS|UEFI)\b' -or @($u.Categories | Where-Object { [string]$_.Name -match 'Firmware' }).Count -gt 0)) {
        Write-Result "firmware $id"
        continue
    }
    Write-Result "found $id"
    Write-Result ("title $id " + ([string]$u.Title -replace '[\r\n]', ' '))
    if (-not ($all -or $ids -contains $id)) {
        continue
    }
    $word = if ($all) { 'manual' } else { 'failed' }
    if (-not $u.EulaAccepted) {
        Write-Result "$word $id eula"
    } elseif ($u.InstallationBehavior.CanRequestUserInput) {
        Write-Result "$word $id input"
    } else {
        [void]$chosen.Add($u)
    }
}
if ($chosen.Count -eq 0) {
    exit 0
}

$downloader = $session.CreateUpdateDownloader()
$downloader.Updates = $chosen
[void]$downloader.Download()

$ready = New-Object -ComObject 'Microsoft.Update.UpdateColl'
foreach ($u in $chosen) {
    if ($u.IsDownloaded) {
        [void]$ready.Add($u)
    } else {
        Write-Result ('failed {0} download' -f [string]$u.Identity.UpdateID)
    }
}
if ($ready.Count -eq 0) {
    exit 0
}

$installer = $session.CreateUpdateInstaller()
$installer.ForceQuiet = $true
$installer.Updates = $ready
$installed = $installer.Install()
for ($i = 0; $i -lt $ready.Count; $i++) {
    $id = [string]$ready.Item($i).Identity.UpdateID
    $one = $installed.GetUpdateResult($i)
    if ($one.ResultCode -eq 2 -or $one.ResultCode -eq 3) {
        Write-Result "ok $id"
    } else {
        Write-Result ('failed {0} 0x{1:x8}' -f $id, $one.HResult)
    }
}
if ($installed.RebootRequired) {
    Write-Result 'reboot'
}
