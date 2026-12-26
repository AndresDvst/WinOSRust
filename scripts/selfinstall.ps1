param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [Parameter(Mandatory = $true)][string]$Shortcut,
    [Parameter(Mandatory = $true)][string]$Version,
    [switch]$Remove
)

$env:PSModulePath = "$PSHOME\Modules"
$ErrorActionPreference = 'Stop'
$key = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\WinOSRust'

if ($Remove) {
    if (Test-Path -LiteralPath $Shortcut) {
        Remove-Item -LiteralPath $Shortcut -Force
    }
    if (Test-Path -LiteralPath $key) {
        Remove-Item -LiteralPath $key -Recurse -Force
    }
    exit 0
}

$folder = Split-Path -Parent $Exe
$parent = Split-Path -Parent $Shortcut
if (-not (Test-Path -LiteralPath $parent)) {
    New-Item -ItemType Directory -Path $parent -Force | Out-Null
}
$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut($Shortcut)
$link.TargetPath = $Exe
$link.WorkingDirectory = $folder
$link.IconLocation = "$Exe,0"
$link.Description = 'WinOSRust'
$link.Save()

New-Item -Path $key -Force | Out-Null
$text = [ordered]@{
    DisplayName = 'WinOSRust'
    DisplayVersion = $Version
    Publisher = 'WinOSRust'
    InstallLocation = $folder
    DisplayIcon = "$Exe,0"
    UninstallString = "`"$Exe`" --uninstall-self"
    QuietUninstallString = "`"$Exe`" --uninstall-self"
}
foreach ($name in $text.Keys) {
    New-ItemProperty -LiteralPath $key -Name $name -Value $text[$name] -PropertyType String -Force | Out-Null
}
foreach ($name in 'NoModify', 'NoRepair') {
    New-ItemProperty -LiteralPath $key -Name $name -Value 1 -PropertyType DWord -Force | Out-Null
}
exit 0
