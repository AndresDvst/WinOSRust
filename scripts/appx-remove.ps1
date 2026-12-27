param(
    [Parameter(Mandatory = $true)][string]$Job,
    [Parameter(Mandatory = $true)][string]$Result
)

$env:PSModulePath = "$PSHOME\Modules"

$ErrorActionPreference = 'Stop'

function Write-Result([string]$Line) {
    Add-Content -LiteralPath $Result -Value $Line -Encoding UTF8
}

function Get-Why($Err) {
    $Err.Exception.Message -replace '[\r\n]+', ' '
}

$work = Get-Content -LiteralPath $Job -Raw -Encoding UTF8 | ConvertFrom-Json

$image = @()
$imageError = ''
try {
    $image = @(Get-AppxProvisionedPackage -Online -ErrorAction Stop)
} catch {
    $imageError = Get-Why $_
}

foreach ($name in @($work.names | ForEach-Object { [string]$_ })) {
    if ($name -notmatch '\A[A-Za-z0-9._-]+\z') {
        Write-Result ('failed {0} nombre no permitido' -f ($name -replace '[^A-Za-z0-9._-]', '_'))
        continue
    }
    try {
        $installed = @(Get-AppxPackage -AllUsers -PackageTypeFilter Main, Bundle -Name $name -ErrorAction Stop)
        $provisioned = @($image | Where-Object DisplayName -eq $name)
        if ($installed.Count -eq 0 -and $provisioned.Count -eq 0 -and $imageError -eq '') {
            Write-Result "missing $name"
            continue
        }
        if ($installed.Count -gt 0) {
            $installed | Where-Object IsBundle | Remove-AppxPackage -AllUsers -ErrorAction Stop
            Get-AppxPackage -AllUsers -PackageTypeFilter Main -Name $name -ErrorAction Stop |
                Remove-AppxPackage -AllUsers -ErrorAction Stop
        }
    } catch {
        Write-Result ('failed {0} {1}' -f $name, (Get-Why $_))
        continue
    }
    $why = $imageError
    if ($why -eq '' -and $provisioned.Count -gt 0) {
        try {
            Get-AppxProvisionedPackage -Online -ErrorAction Stop |
                Where-Object DisplayName -eq $name |
                Remove-AppxProvisionedPackage -Online -ErrorAction Stop |
                Out-Null
        } catch {
            $why = Get-Why $_
        }
    }
    if ($why -eq '') {
        Write-Result "ok $name"
    } elseif ($installed.Count -gt 0) {
        Write-Result ('partial {0} {1}' -f $name, $why)
    } else {
        Write-Result ('failed {0} {1}' -f $name, $why)
    }
}
