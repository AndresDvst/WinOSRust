param(
    [Parameter(Mandatory = $true)][string]$Job,
    [Parameter(Mandatory = $true)][string]$Result
)

$env:PSModulePath = "$PSHOME\Modules"

$ErrorActionPreference = 'Stop'

function Write-Result([string]$Line) {
    Add-Content -LiteralPath $Result -Value $Line -Encoding Ascii
}

$work = Get-Content -LiteralPath $Job -Raw -Encoding UTF8 | ConvertFrom-Json
$ids = @($work.ids | ForEach-Object { ([guid][string]$_).ToString() })

$session = New-Object -ComObject 'Microsoft.Update.Session'
$session.ClientApplicationID = 'WinOSRust'
$found = $session.CreateUpdateSearcher().Search("IsInstalled=0 and Type='Driver' and IsHidden=0")

$chosen = New-Object -ComObject 'Microsoft.Update.UpdateColl'
foreach ($u in $found.Updates) {
    $id = [string]$u.Identity.UpdateID
    Write-Result "found $id"
    if ($ids -contains $id) {
        if ($u.EulaAccepted) {
            [void]$chosen.Add($u)
        } else {
            Write-Result "failed $id eula"
        }
    }
}
if ($chosen.Count -eq 0) {
    exit 0
}

$downloader = $session.CreateUpdateDownloader()
$downloader.Updates = $chosen
[void]$downloader.Download()

$installer = $session.CreateUpdateInstaller()
$installer.Updates = $chosen
$installed = $installer.Install()
for ($i = 0; $i -lt $chosen.Count; $i++) {
    $id = [string]$chosen.Item($i).Identity.UpdateID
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
