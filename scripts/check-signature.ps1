param(
    [Parameter(Mandatory = $true)][string]$Path,
    [Parameter(Mandatory = $true)][string]$Subject
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if ($Subject -notmatch '^CN=[^*?\[]+(,|$)') { throw "WINOSRUST_SIGNER has to be the exact subject of the certificate, starting with CN= and without wildcards: $Subject" }
$Signature = Get-AuthenticodeSignature -LiteralPath $Path
if ($Signature.Status -ne 'Valid') { throw "The signature of $Path is not valid: $($Signature.Status) $($Signature.StatusMessage)" }
if ($Signature.SignerCertificate.Subject -cne $Subject) { throw "$Path is signed by $($Signature.SignerCertificate.Subject), not by $Subject." }
if (-not $Signature.TimeStamperCertificate) { throw "The signature of $Path has no timestamp." }
if ((Get-Item -LiteralPath $Path).VersionInfo.ProductName -ne 'WinOSRust') { throw "$Path is not WinOSRust." }
Write-Host "$Path is signed by $($Signature.SignerCertificate.Subject)."
