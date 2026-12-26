param(
    [Parameter(Mandatory = $true)][string]$Result
)

$env:PSModulePath = "$PSHOME\Modules"

$ErrorActionPreference = 'Stop'

try {
    $session = New-Object -ComObject 'Microsoft.Update.Session'
    $session.ClientApplicationID = 'WinOSRust'
    $found = $session.CreateUpdateSearcher().Search("IsInstalled=0 and Type='Driver' and IsHidden=0")
} catch {
    $e = $_.Exception
    while ($e.InnerException) {
        $e = $e.InnerException
    }
    if ($e.HResult -eq -2147024891) {
        exit 5
    }
    Write-Output ('0x{0:x8} {1}' -f $e.HResult, $e.Message)
    exit 1
}

$list = @(foreach ($u in $found.Updates) {
    [pscustomobject]@{
        id = [string]$u.Identity.UpdateID
        title = [string]$u.Title
        class = [string]$u.DriverClass
        manufacturer = [string]$u.DriverManufacturer
        hwid = [string]$u.DriverHardwareID
        model = [string]$u.DriverModel
        date = if ($u.DriverVerDate -and $u.DriverVerDate.Year -gt 1980) { $u.DriverVerDate.ToString('yyyy-MM-dd', [Globalization.CultureInfo]::InvariantCulture) } else { '' }
        problem = [int]$u.DeviceProblemNumber
        manual = if (-not $u.EulaAccepted) { 'eula' } elseif ($u.InstallationBehavior.CanRequestUserInput) { 'input' } else { '' }
    }
})
$json = ConvertTo-Json -InputObject $list -Compress -Depth 2
Set-Content -LiteralPath $Result -Value $json -Encoding UTF8
