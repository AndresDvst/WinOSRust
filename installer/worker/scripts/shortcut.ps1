param(
    [Parameter(Mandatory = $true)][string]$Link,
    [Parameter(Mandatory = $true)][string]$Target
)
$ErrorActionPreference = 'Stop'
$shell = [System.Activator]::CreateInstance([type]::GetTypeFromProgID('WScript.Shell'))
$shortcut = $shell.CreateShortcut($Link)
$shortcut.TargetPath = $Target
$shortcut.WorkingDirectory = [System.IO.Path]::GetDirectoryName($Target)
$shortcut.Save()
