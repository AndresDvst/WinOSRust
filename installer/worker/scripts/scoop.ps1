param(
    [Parameter(Mandatory = $true)][string]$Scoop,
    [Parameter(ValueFromRemainingArguments = $true)][string[]]$Rest
)
$env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')
& $Scoop @Rest
exit $LASTEXITCODE
