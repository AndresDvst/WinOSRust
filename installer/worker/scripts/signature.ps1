param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Out
)
$ErrorActionPreference = 'Stop'
Import-Module -Name "$PSHOME\Modules\Microsoft.PowerShell.Security\Microsoft.PowerShell.Security.psd1"
$signature = Microsoft.PowerShell.Security\Get-AuthenticodeSignature -LiteralPath $Path
$cert = $signature.SignerCertificate
$chainOk = $false
$rootOk = $false
$subject = ''
if ($null -ne $cert) {
    $subject = $cert.Subject
    $chain = [System.Security.Cryptography.X509Certificates.X509Chain]::new($true)
    $chain.ChainPolicy.RevocationMode = [System.Security.Cryptography.X509Certificates.X509RevocationMode]::Online
    $chain.ChainPolicy.RevocationFlag = [System.Security.Cryptography.X509Certificates.X509RevocationFlag]::ExcludeRoot
    if ($null -ne $signature.TimeStamperCertificate) {
        $chain.ChainPolicy.VerificationFlags = [System.Security.Cryptography.X509Certificates.X509VerificationFlags]::IgnoreNotTimeValid
    }
    $chainOk = $chain.Build($cert)
    $count = $chain.ChainElements.Count
    if ($count -gt 0) {
        $root = $chain.ChainElements[$count - 1].Certificate
        $store = [System.Security.Cryptography.X509Certificates.X509Store]::new(
            [System.Security.Cryptography.X509Certificates.StoreName]::Root,
            [System.Security.Cryptography.X509Certificates.StoreLocation]::LocalMachine)
        $store.Open([System.Security.Cryptography.X509Certificates.OpenFlags]::ReadOnly -bor [System.Security.Cryptography.X509Certificates.OpenFlags]::OpenExistingOnly)
        $found = $store.Certificates.Find([System.Security.Cryptography.X509Certificates.X509FindType]::FindByThumbprint, $root.Thumbprint, $false)
        $rootOk = $found.Count -gt 0
        $store.Close()
    }
}
$info = [System.Diagnostics.FileVersionInfo]::GetVersionInfo($Path)
$version = "$($info.ProductVersion)".Trim()
[System.IO.File]::WriteAllLines($Out, [string[]]@(
        "status=$($signature.Status)",
        "chain=$chainOk",
        "root=$rootOk",
        "subject=$subject",
        "version=$version"
    ))
