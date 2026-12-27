# Uso / Usage

Idiomas: [Español](#uso) · [English](#usage)

Volver: [README](../README.md) · [README in English](README.en.md)

## Uso

### Comando de una línea (todavía no disponible)

> **Todavía no disponible:** llegará con la primera versión firmada. Todavía no hay release ni `run.ps1` adjunto. Mientras tanto, usa «Compilar desde el código» ([docs/building.md](building.md)).

Abre PowerShell (el normal, no el de administrador) y ejecuta:

```powershell
irm https://github.com/AndresDvst/WinOSRust/releases/latest/download/run.ps1 | iex
```

- Baja `winosrust.exe` y `SHA256SUMS` de la última versión a una carpeta nueva dentro de `%LOCALAPPDATA%\Temp`, comprueba el SHA-256 y, si el exe va firmado, su firma.
- Abre el asistente con `--once`. Él mismo pide permiso de administrador cuando lo necesita.
- Con esta forma, seguir después de los reinicios y borrarse al terminar (dejando solo el registro de deshacer y los logs en `%ProgramData%\WinOSRust`) todavía no está hecho.
- Desde un PowerShell de administrador, los pasos de scoop se omitirán, porque scoop no se instala como administrador.

### Deshacer

Para deshacer los ajustes, las piezas de WinRust, las asociaciones y las apps que WinOSRust instaló por su cuenta (las de winget, las de la Microsoft Store y el punto de restauración se quedan). El exe abre «Deshacer» con la lista de lo que se revierte y de lo que no se puede deshacer, y no toca nada hasta que confirmas. Las apps de Windows que WinOSRust quitó no vuelven con Deshacer: reinstálalas desde la Microsoft Store. Primero revierte lo de tu cuenta sin permisos de administrador y después pide permiso para lo del equipo; lo de tu cuenta nunca se ejecuta como administrador. Lo que hizo otra cuenta de Windows solo se deshace desde esa cuenta. Lee solo el registro de deshacer de `%ProgramData%\WinOSRust\undo`, no el catálogo. Comando todavía no disponible, llegará con la primera versión firmada:

```powershell
irm https://github.com/AndresDvst/WinOSRust/releases/latest/download/revert.ps1 | iex
```

En quién confías: en la cuenta de GitHub del proyecto y en cómo se publican sus versiones (lo que se exige antes de publicar está en [Publicar una versión](releasing.md)). El SHA-256 solo protege de una descarga rota, porque el exe y `SHA256SUMS` vienen del mismo sitio. La firma del exe es una segunda capa: mientras no vaya firmado, el comando avisa antes de abrirlo.

### ISO personal (avanzado)

Opcional: todavía no se ha probado en hardware real. `scripts/build-iso.ps1` crea, a partir de la ISO oficial de Windows 11, una ISO propia con WinOSRust ya preparado:

- comprueba el SHA-256 de la ISO con el que le das (el que publica Microsoft) y el de `winosrust.exe` con el de `SHA256SUMS`, y no suelta ninguno de los dos archivos hasta acabar;
- trabaja en una carpeta nueva, junto a la ISO nueva, que solo pueden tocar los administradores y SYSTEM; por eso la ISO nueva tiene que ir en un disco fijo NTFS;
- copia `winosrust.exe` a `Program Files\WinOSRust` dentro de cada edición de `install.wim` (o solo de las que indiques con `-Index`);
- añade la entrada `WinOSRustStartup` en `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run`, que abre `winosrust.exe --startup` cada vez que alguien inicia sesión, y la marca `HKLM\SOFTWARE\WinOSRust` (`Base = image`);
- activa `BypassNRO`, para poder seguir la instalación sin conexión;
- añade [`iso/autounattend.xml`](../iso/autounattend.xml): instalación en español de México y sin las pantallas de cuenta de Microsoft. La cuenta local la creas tú durante la instalación; no lleva claves de producto ni contraseñas.

Necesita Windows PowerShell 5.1 abierto como administrador, unos 15 GB libres en la carpeta de la ISO nueva y `oscdimg.exe` del Windows ADK. No descarga nada:

```powershell
winget install --id Microsoft.WindowsADK -e --override "/quiet /features OptionId.DeploymentTools"
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-iso.ps1 -Iso <ISO oficial> -IsoSha256 <SHA-256 de la ISO> -Exe <winosrust.exe> -ExeSha256 <SHA-256 de SHA256SUMS> -Output <ISO nueva>
```

«No volver a mostrar» todavía no quita la entrada de inicio. Para quitarla a mano, desde un administrador: `reg delete HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run /v WinOSRustStartup /f`.

### Qué no hace

- No reparte imágenes de Windows. Cada uno usa su ISO oficial de Microsoft y su propia licencia de Windows.
- No quita Edge, WebView2, Microsoft Defender ni Windows Update.

### Avisos

WinOSRust no es un proyecto de Microsoft ni está afiliado a Microsoft. Windows es una marca de Microsoft. Los programas del catálogo son de terceros, cada uno con su licencia; WinOSRust solo los instala desde sus fuentes oficiales.

## Usage

### One-line command (not available yet)

> **Not available yet:** it will come with the first signed release. There is no release and no `run.ps1` attached yet. Meanwhile, use «Build from source» ([docs/building.md](building.md)).

Open PowerShell (a normal one, not an administrator one) and run:

```powershell
irm https://github.com/AndresDvst/WinOSRust/releases/latest/download/run.ps1 | iex
```

- It downloads `winosrust.exe` and `SHA256SUMS` from the latest release into a new folder inside `%LOCALAPPDATA%\Temp`, checks the SHA-256 and, once the exe is signed, its signature.
- It opens the wizard with `--once`. The wizard asks for administrator rights itself when it needs them.
- In this form, carrying on after reboots and deleting itself when done (leaving only the undo record and the logs in `%ProgramData%\WinOSRust`) is not done yet.
- From an administrator PowerShell, the scoop steps will be skipped, because scoop does not install as administrator.

### Undo

WinOSRust can revert the tweaks, the WinRust components, the file associations and the apps it installed on its own (the apps from winget or the Microsoft Store and the restore point stay). The exe opens «Deshacer» (Undo) with the list of what will be reverted and what cannot be undone, and it changes nothing until you confirm. The built-in Windows apps WinOSRust removed do not come back with Undo: reinstall them from the Microsoft Store. It first reverts your account's changes without administrator rights, then asks for permission for the machine-wide ones; your account's part never runs as administrator. What another Windows account did can only be undone from that account. It reads only the undo record in `%ProgramData%\WinOSRust\undo`, not the catalog. Not available yet, it comes with the first signed release:

```powershell
irm https://github.com/AndresDvst/WinOSRust/releases/latest/download/revert.ps1 | iex
```

Who you trust: the project's GitHub account and how its releases are published (the pre-publish checklist is under [Releasing](releasing.md)). The SHA-256 only protects against a broken download, because the exe and `SHA256SUMS` come from the same place. The exe's signature is a second layer: until the exe is signed, the command warns you before it opens it.

### Personal ISO (advanced)

Optional: it has not been tested on real hardware yet. `scripts/build-iso.ps1` turns the official Windows 11 ISO into your own ISO with WinOSRust ready:

- it checks the ISO's SHA-256 against the one you give it (the one Microsoft publishes) and the SHA-256 of `winosrust.exe` against the one in `SHA256SUMS`, and keeps both files open until it ends;
- it works in a new folder next to the new ISO that only administrators and SYSTEM can touch, so the new ISO has to go on a fixed NTFS drive;
- it copies `winosrust.exe` to `Program Files\WinOSRust` inside every edition of `install.wim` (or only the ones you pass with `-Index`);
- it adds the `WinOSRustStartup` entry under `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run`, which opens `winosrust.exe --startup` every time someone signs in, and the `HKLM\SOFTWARE\WinOSRust` marker (`Base = image`);
- it turns on `BypassNRO`, so setup can carry on offline;
- it adds [`iso/autounattend.xml`](../iso/autounattend.xml): Mexican Spanish setup without the Microsoft account screens. You create the local account yourself during setup; there are no product keys and no passwords.

It needs Windows PowerShell 5.1 run as administrator, about 15 GB free in the new ISO's folder and `oscdimg.exe` from the Windows ADK. It downloads nothing:

```powershell
winget install --id Microsoft.WindowsADK -e --override "/quiet /features OptionId.DeploymentTools"
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-iso.ps1 -Iso <official ISO> -IsoSha256 <SHA-256 of the ISO> -Exe <winosrust.exe> -ExeSha256 <SHA-256 from SHA256SUMS> -Output <new ISO>
```

«No volver a mostrar» (don't show again) does not remove the startup entry yet. To remove it by hand, from an administrator: `reg delete HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run /v WinOSRustStartup /f`.
