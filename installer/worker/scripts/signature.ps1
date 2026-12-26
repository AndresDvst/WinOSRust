param([Parameter(Mandatory = $true)][string]$Path)
$ErrorActionPreference = 'Stop'
Import-Module -Name "$PSHOME\Modules\Microsoft.PowerShell.Security\Microsoft.PowerShell.Security.psd1"
$signature = Microsoft.PowerShell.Security\Get-AuthenticodeSignature -LiteralPath $Path
"status=$($signature.Status)"
if ($null -ne $signature.SignerCertificate) {
    "signer=$($signature.SignerCertificate.GetNameInfo([System.Security.Cryptography.X509Certificates.X509NameType]::SimpleName, $false))"
}
