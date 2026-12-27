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

foreach ($name in @($work.names | ForEach-Object { [string]$_ })) {
    try {
        $installed = @(Get-AppxPackage -AllUsers -Name $name -ErrorAction Stop)
        $provisioned = @(Get-AppxProvisionedPackage -Online -ErrorAction Stop | Where-Object DisplayName -eq $name)
        if ($installed.Count -eq 0 -and $provisioned.Count -eq 0) {
            Write-Result "missing $name"
            continue
        }
        $installed | Remove-AppxPackage -AllUsers -ErrorAction Stop
        $provisioned | Remove-AppxProvisionedPackage -Online -ErrorAction Stop | Out-Null
        Write-Result "ok $name"
    } catch {
        Write-Result ('failed {0} {1}' -f $name, ($_.Exception.Message -replace '[\r\n]+', ' '))
    }
}
