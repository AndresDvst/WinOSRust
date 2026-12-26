param(
    [Parameter(Mandatory = $true)][string]$Iso,
    [Parameter(Mandatory = $true)][string]$IsoSha256,
    [Parameter(Mandatory = $true)][string]$Exe,
    [Parameter(Mandatory = $true)][string]$Output,
    [int[]]$Index = @()
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Set-StrictMode -Version Latest
$env:PSModulePath = Join-Path ([Environment]::SystemDirectory) 'WindowsPowerShell\v1.0\Modules'
if ($PSVersionTable.PSEdition -ne 'Desktop') { throw 'Usa Windows PowerShell 5.1 (powershell.exe), no PowerShell 7.' }
Import-Module -Name Storage, Dism
$Reg = Join-Path ([Environment]::SystemDirectory) 'reg.exe'
$Oscdimg = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits\10\Assessment and Deployment Kit\Deployment Tools\amd64\Oscdimg\oscdimg.exe'
$Startup = '"%ProgramFiles%\WinOSRust\winosrust.exe" --startup'
$Answer = Join-Path (Split-Path -Parent $PSScriptRoot) 'iso\autounattend.xml'
if ($IsoSha256 -notmatch '^[0-9A-Fa-f]{64}$') { throw '-IsoSha256 tiene que ser el SHA-256 de la ISO oficial: 64 caracteres hexadecimales.' }
if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Abre Windows PowerShell como administrador: montar la imagen de Windows lo necesita.' }
if (-not (Test-Path -LiteralPath $Oscdimg -PathType Leaf)) { throw ('Falta oscdimg.exe del Windows ADK (Deployment Tools) en ' + $Oscdimg + '. Para instalarlo: winget install --id Microsoft.WindowsADK -e --override "/quiet /features OptionId.DeploymentTools"') }
if (-not (Test-Path -LiteralPath $Answer -PathType Leaf)) { throw "Falta $Answer." }
$IsoFull = (Resolve-Path -LiteralPath $Iso).ProviderPath
$ExeFull = (Resolve-Path -LiteralPath $Exe).ProviderPath
$OutputFull = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)
if (-not (Test-Path -LiteralPath $IsoFull -PathType Leaf)) { throw "$IsoFull no es un archivo." }
if (-not (Test-Path -LiteralPath $ExeFull -PathType Leaf) -or (Get-Item -LiteralPath $ExeFull).VersionInfo.ProductName -ne 'WinOSRust') { throw "$ExeFull no es winosrust.exe." }
if ($OutputFull -notlike '*.iso') { throw '-Output tiene que acabar en .iso.' }
if (Test-Path -LiteralPath $OutputFull) { throw "$OutputFull ya existe: no se sobrescribe." }
$Parent = Split-Path -Parent $OutputFull
if (-not (Test-Path -LiteralPath $Parent -PathType Container)) { throw "La carpeta $Parent no existe." }
$Work = Join-Path $Parent ('WinOSRust-iso-' + [Guid]::NewGuid().ToString('N'))
$Media = Join-Path $Work 'media'
$Mount = Join-Path $Work 'mount'
$Hive = 'WinOSRust-' + [Guid]::NewGuid().ToString('N')
$Created = $false
$Stream = $null
$Disk = $null
$Mounted = $false
$Loaded = $false
$Root = $null
$Key = $null
try {
    $null = New-Item -ItemType Directory -Path $Work
    if ((Get-Item -LiteralPath $Work -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "$Work es un enlace: no se usa." }
    $Created = $true
    $null = New-Item -ItemType Directory -Path $Media, $Mount
    $Stream = [IO.File]::Open($IsoFull, 'Open', 'Read', 'Read')
    Write-Host 'Comprobando el SHA-256 de la ISO...'
    $Actual = [BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($Stream)) -replace '-'
    if ($Actual -ne $IsoSha256) { throw "El SHA-256 de la ISO ($Actual) no es el que diste ($IsoSha256)." }
    $Disk = Mount-DiskImage -ImagePath $IsoFull -Access ReadOnly -StorageType ISO -PassThru
    $Volume = @($Disk | Get-Volume)
    if ($Volume.Count -ne 1 -or -not $Volume[0].DriveLetter) { throw 'Windows no dio una letra de unidad a la ISO montada.' }
    $Label = $Volume[0].FileSystemLabel
    Write-Host 'Copiando la ISO...'
    Copy-Item -Path "$($Volume[0].DriveLetter):\*" -Destination $Media -Recurse -Force
    Dismount-DiskImage -ImagePath $IsoFull | Out-Null
    $Disk = $null
    $Stream.Dispose()
    $Stream = $null
    Get-ChildItem -LiteralPath $Media -Recurse -Force -File | ForEach-Object { $_.IsReadOnly = $false }
    $Wim = Join-Path $Media 'sources\install.wim'
    if (-not (Test-Path -LiteralPath $Wim -PathType Leaf)) { throw 'Esta ISO no trae sources\install.wim (quizas trae install.esd): usa la ISO oficial de Microsoft.' }
    $Indexes = if ($Index.Count -gt 0) { $Index } else { @(Get-WindowsImage -ImagePath $Wim | ForEach-Object { $_.ImageIndex }) }
    foreach ($Number in $Indexes) {
        Write-Host "Preparando la edicion $Number de install.wim..."
        $Mounted = $true
        Mount-WindowsImage -ImagePath $Wim -Index $Number -Path $Mount | Out-Null
        $Program = Join-Path $Mount 'Program Files\WinOSRust'
        $null = New-Item -ItemType Directory -Path $Program -Force
        Copy-Item -LiteralPath $ExeFull -Destination (Join-Path $Program 'winosrust.exe')
        & $Reg load "HKLM\$Hive" (Join-Path $Mount 'Windows\System32\config\SOFTWARE') | Out-Null
        $Loaded = $LASTEXITCODE -eq 0
        if (-not $Loaded) { throw "reg load ha fallado con el codigo $LASTEXITCODE." }
        $Root = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey($Hive, $true)
        if (-not $Root) { throw "No se pudo abrir HKLM\$Hive." }
        $Key = $Root.CreateSubKey('WinOSRust')
        $Key.SetValue('Base', 'image', [Microsoft.Win32.RegistryValueKind]::String)
        $Key.Dispose()
        $Key = $Root.CreateSubKey('Microsoft\Windows\CurrentVersion\Run')
        $Key.SetValue('WinOSRustStartup', $Startup, [Microsoft.Win32.RegistryValueKind]::ExpandString)
        $Key.Dispose()
        $Key = $Root.CreateSubKey('Microsoft\Windows\CurrentVersion\OOBE')
        $Key.SetValue('BypassNRO', 1, [Microsoft.Win32.RegistryValueKind]::DWord)
        $Key.Dispose()
        $Key = $null
        $Root.Dispose()
        $Root = $null
        [GC]::Collect()
        [GC]::WaitForPendingFinalizers()
        & $Reg unload "HKLM\$Hive" | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "reg unload ha fallado con el codigo $LASTEXITCODE." }
        $Loaded = $false
        Dismount-WindowsImage -Path $Mount -Save | Out-Null
        $Mounted = $false
    }
    Copy-Item -LiteralPath $Answer -Destination (Join-Path $Media 'autounattend.xml')
    $Bios = Join-Path $Media 'boot\etfsboot.com'
    $Uefi = Join-Path $Media 'efi\microsoft\boot\efisys.bin'
    foreach ($File in $Bios, $Uefi) { if (-not (Test-Path -LiteralPath $File -PathType Leaf)) { throw "Falta $File en la ISO." } }
    if ($Label -notmatch '^[A-Za-z0-9_.-]{1,32}$') { $Label = 'WINOSRUST' }
    Write-Host 'Creando la ISO...'
    & $Oscdimg -m -o -u2 -udfver102 "-l$Label" "-bootdata:2#p0,e,b$Bios#pEF,e,b$Uefi" $Media $OutputFull
    if ($LASTEXITCODE -ne 0) { throw "oscdimg.exe ha fallado con el codigo $LASTEXITCODE." }
    Write-Host "Listo: $OutputFull"
} finally {
    if ($Loaded) {
        if ($Key) { $Key.Dispose() }
        if ($Root) { $Root.Dispose() }
        [GC]::Collect()
        [GC]::WaitForPendingFinalizers()
        & $Reg unload "HKLM\$Hive" | Out-Null
        if ($LASTEXITCODE -ne 0) { Write-Warning "HKLM\$Hive sigue cargada: descargala con reg unload HKLM\$Hive" }
    }
    if ($Mounted) {
        try {
            Dismount-WindowsImage -Path $Mount -Discard | Out-Null
            $Mounted = $false
        } catch {
            Write-Warning "La imagen sigue montada en $($Mount). Desmontala con Dism /Unmount-Image /MountDir:$($Mount) /Discard"
        }
    }
    if ($Disk) {
        try { Dismount-DiskImage -ImagePath $IsoFull | Out-Null } catch { Write-Warning "No se pudo desmontar $IsoFull" }
    }
    if ($Stream) { $Stream.Dispose() }
    if ($Created -and -not $Mounted) {
        try { [IO.Directory]::Delete($Work, $true) } catch { Write-Warning "No se pudo borrar $Work" }
    }
}
