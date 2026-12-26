param([string]$From)

& {
    param([string]$From, [string]$Flag)
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    $RequireSignature = $false
    $Signer = 'CN=SignPath Foundation,*'
    $Release = 'https://github.com/AndresDvst/WinOSRust/releases/latest/download'
    $Dir = Join-Path ([IO.Path]::GetTempPath()) ('WinOSRust-' + [Guid]::NewGuid().ToString('N'))
    $Exe = Join-Path $Dir 'winosrust.exe'
    $Sums = Join-Path $Dir 'SHA256SUMS'
    $Stream = $null
    try {
        $null = New-Item -ItemType Directory -Path $Dir
        if ($From) {
            if ($From -notmatch '^[A-Za-z]:\\' -or -not (Test-Path -LiteralPath $From -PathType Container)) {
                throw "-From solo acepta una carpeta local: $From"
            }
            Copy-Item -LiteralPath (Join-Path $From 'winosrust.exe'), (Join-Path $From 'SHA256SUMS') -Destination $Dir
        } else {
            [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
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
        } elseif ($Signature.Status -ne 'Valid' -or $Signature.SignerCertificate.Subject -notlike $Signer) {
            throw "La firma de winosrust.exe no vale: $($Signature.Status) $($Signature.SignerCertificate.Subject)"
        }
        $Process = Start-Process -FilePath $Exe -ArgumentList $Flag -PassThru
        $null = $Process.Handle
        $Process.WaitForExit()
        if ($Process.ExitCode -ne 0) { Write-Warning "WinOSRust ha salido con el error $($Process.ExitCode)." }
    } finally {
        if ($Stream) { $Stream.Dispose() }
        Remove-Item -LiteralPath $Dir -Recurse -Force -ErrorAction SilentlyContinue
    }
} $From '--once'
