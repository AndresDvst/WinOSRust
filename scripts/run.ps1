& {
    param([string]$Flag)
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    $RequireSignature = $false
    $Signer = 'CN=SignPath Foundation,*'
    $Release = 'https://github.com/AndresDvst/WinOSRust/releases/latest/download'
    $Base = [Environment]::GetFolderPath('LocalApplicationData')
    if (-not $Base) { throw 'Windows no da la carpeta LocalApplicationData de esta cuenta.' }
    $Dir = Join-Path (Join-Path $Base 'Temp') ('WinOSRust-' + [Guid]::NewGuid().ToString('N'))
    $Exe = Join-Path $Dir 'winosrust.exe'
    $Sums = Join-Path $Dir 'SHA256SUMS'
    $Lock = Join-Path $Dir '.lock'
    $Guard = $null
    $Stream = $null
    $Checked = $false
    try {
        $null = New-Item -ItemType Directory -Path $Dir
        $Guard = [IO.File]::Open($Lock, 'CreateNew', 'ReadWrite', 'None')
        if ((Get-Item -LiteralPath $Dir -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "$Dir es un enlace: no se usa." }
        $Checked = $true
        $Argv = [Environment]::GetCommandLineArgs()
        $At = @(0..($Argv.Count - 1) | Where-Object { $Argv[$_] -eq '-From' -or $Argv[$_] -like '-From:*' })
        if ($At.Count -gt 1) { throw '-From va una sola vez.' }
        if ($At.Count -eq 1) {
            $From = if ($Argv[$At[0]] -eq '-From') { $Argv[$At[0] + 1] } else { $Argv[$At[0]].Substring(6) }
            if ($From -notmatch '^[A-Za-z]:\\' -or [IO.DriveInfo]::new($From.Substring(0, 1)).DriveType -ne 'Fixed' -or -not (Test-Path -LiteralPath $From -PathType Container)) {
                throw "-From solo acepta una carpeta de un disco local: $From"
            }
            Copy-Item -LiteralPath (Join-Path $From 'winosrust.exe'), (Join-Path $From 'SHA256SUMS') -Destination $Dir
        } else {
            if ([int][Net.ServicePointManager]::SecurityProtocol -ne 0) {
                [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
            }
            Write-Host 'Descargando WinOSRust...'
            Invoke-WebRequest -UseBasicParsing -Uri "$Release/winosrust.exe" -OutFile $Exe
            Invoke-WebRequest -UseBasicParsing -Uri "$Release/SHA256SUMS" -OutFile $Sums
        }
        $Expected = @(Get-Content -LiteralPath $Sums | ForEach-Object { if ($_ -match '^([0-9A-Fa-f]{64}) [ *]winosrust\.exe$') { $Matches[1] } })
        if ($Expected.Count -ne 1) { throw 'SHA256SUMS no trae un solo hash para winosrust.exe.' }
        $Stream = [IO.File]::Open($Exe, 'Open', 'Read', 'Read')
        $Actual = [BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($Stream)) -replace '-'
        if ($Actual -ne $Expected[0]) { throw "El SHA-256 de winosrust.exe ($Actual) no coincide con SHA256SUMS ($($Expected[0]))." }
        $Signature = Get-AuthenticodeSignature -LiteralPath $Exe
        if ($Signature.Status -eq 'NotSigned' -and -not $RequireSignature) {
            Write-Warning 'winosrust.exe no va firmado: solo se ha comprobado su SHA-256.'
        } elseif ($Signature.Status -ne 'Valid' -or $Signature.SignerCertificate.Subject -notlike $Signer -or (Get-Item -LiteralPath $Exe).VersionInfo.ProductName -ne 'WinOSRust') {
            throw "La firma de winosrust.exe no vale: $($Signature.Status) $($Signature.SignerCertificate.Subject)"
        }
        $Process = Start-Process -FilePath $Exe -ArgumentList $Flag -WorkingDirectory ([Environment]::SystemDirectory) -PassThru
        $null = $Process.Handle
        $Process.WaitForExit()
        if ($Process.ExitCode -ne 0) { Write-Warning "WinOSRust ha salido con el error $($Process.ExitCode)." }
    } finally {
        if ($Stream) { $Stream.Dispose() }
        if ($Checked) { foreach ($File in $Exe, $Sums) { Remove-Item -LiteralPath $File -Force -ErrorAction SilentlyContinue } }
        if ($Guard) { $Guard.Dispose() }
        if ($Checked) {
            Remove-Item -LiteralPath $Lock -Force -ErrorAction SilentlyContinue
            try { [IO.Directory]::Delete($Dir) } catch { Write-Warning "No se pudo borrar $Dir" }
        }
    }
} '--once'
