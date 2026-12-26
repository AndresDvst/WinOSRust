$env:PSModulePath = "$PSHOME\Modules"

$ErrorActionPreference = 'Stop'

$key = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\SystemRestore'
$name = 'SystemRestorePointCreationFrequency'
$before = (Get-ItemProperty -LiteralPath $key -Name $name -ErrorAction SilentlyContinue).$name

Enable-ComputerRestore -Drive "$env:SystemDrive\"
Set-ItemProperty -LiteralPath $key -Name $name -Value 0 -Type DWord
try {
    Checkpoint-Computer -Description 'WinOSRust' -RestorePointType MODIFY_SETTINGS
} finally {
    if ($null -eq $before) {
        Remove-ItemProperty -LiteralPath $key -Name $name -ErrorAction SilentlyContinue
    } else {
        Set-ItemProperty -LiteralPath $key -Name $name -Value $before -Type DWord
    }
}
