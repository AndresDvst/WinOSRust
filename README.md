# WinOSRust

Instalador gráfico, escrito en Rust, para dejar Windows 11 más ligero: cambia programas de Windows por alternativas que consumen menos (la mayoría en Rust), aplica ajustes de telemetría en tres niveles y actualiza los drivers.

Estado: el código del asistente (ajustes, drivers, apps, terminal, apps opcionales, deshacer, reanudar tras reiniciar, forma instalada, comando de una línea e ISO) existe y tiene pruebas automáticas. Todavía no hay ninguna versión publicada: se está probando en Windows 11 real y algunas partes aún no están verificadas en hardware real. El exe firmado se publicará cuando el firmado de código con SignPath Foundation esté configurado.

Política de firma de código y privacidad: [Política de firma de código](#política-de-firma-de-código) · [Privacidad](#privacidad).

Status: the wizard code (tweaks, drivers, apps, terminal, optional apps, undo, resume after reboot, installed form, one-line command and ISO) exists and has automated tests. There is no published release yet: it is being tested on real Windows 11, and some parts are not yet verified on real hardware. The signed exe will be published once code signing with SignPath Foundation is set up.

Code signing policy and privacy: [Code signing policy](#code-signing-policy) · [Privacy](#privacy).

## Cómo funciona

- Todo es opcional: no se instala nada hasta confirmarlo en la vista previa.
- Por categorías: si eliges un programa, queda por defecto; si eliges varios para lo mismo, el instalador pregunta cuál va primero y los demás quedan instalados sin sus atajos.
- Ajustes del sistema en tres niveles (básico, medio y extremo), basados en [WinUtil](https://github.com/ChrisTitusTech/winutil) (MIT).
- Drivers desde Windows Update y, si quieres, la app del fabricante de tu gráfica o procesador.
- Antes de cambiar el sistema crea un punto de restauración, y el resumen final tiene un botón para deshacer.

## Catálogo

**Siempre:** Git.

**Personalización**

| Categoría | Programas |
|---|---|
| Interfaz | WinRust, Smooth, Norbanner |
| Explorador | Glint, RustyFiles, explorador de WinRust |
| Búsqueda | búsqueda de WinRust, índice de Glint |
| Administrador de tareas | Argus, HyperTask, administrador de WinRust |
| Portapapeles | Beetroot |
| Grabar pantalla | Tinycorder, Cap |
| Fondo animado | frame-rust, WinRust |
| Música | Aeri, Kopuz |
| Comprimidos | 7-Zip, WinRAR |
| PDF | Paperbat, miro, PdfCraft |
| Correo | Hyperbox |
| Notas | Rnote |
| Navegador | Brave, Firefox, Chrome, Vivaldi, Opera, Opera GX (Edge se queda siempre) |

**Terminal**

| Categoría | Programas |
|---|---|
| Terminal | Alacritty, WezTerm, Rio, Warp, Windows Terminal |
| Prompt | Oh My Posh, Starship |
| Extras | Fastfetch, Zellij, Nushell |
| Consola | uutils coreutils, ripgrep, fd, bat, eza, zoxide, dust, bottom, procs, hyperfine, yazi, broot, ouch, tokei, sd, xh, gitui |

**Opcionales**

| Categoría | Programas |
|---|---|
| Editores | Zed, Helix, Lapce |
| Chat | Dorion (Discord), Rusty Teams |
| Git gráfico | Gitilla, GitButler |
| Torrents | rqbit, qBittorrent |
| Multimedia | Soia, oculante, termusic |
| Utilidades | HyperDownload, Czkawka |
| IA local | Magnitude |
| Suite Craft | PhotoCraft, LightCraft, VectorCraft, DesignCraft, FigCraft, TextureCraft, MaterialCraft, FilmCraft, EffectCraft, AniCraft, WordCraft, DeckCraft, GridCraft, CADCraft, SoundCraft, FontCraft, Craft Anything |
| Agentes de IA | Claude Code, Claude, Codex CLI, Codex, Antigravity, Antigravity CLI, OpenCode, Grok Build, Hermes Agent, OpenClaw, Orca |

El catálogo cambia según maduran los programas: algunos están en seguimiento y entrarán más adelante.

## Uso

### Comando de una línea (todavía no disponible)

> **Todavía no disponible:** llegará con la primera versión firmada. Todavía no hay release ni `run.ps1` adjunto. Mientras tanto, usa «Compilar desde el código».

Abre PowerShell (el normal, no el de administrador) y ejecuta:

```powershell
irm https://github.com/AndresDvst/WinOSRust/releases/latest/download/run.ps1 | iex
```

- Baja `winosrust.exe` y `SHA256SUMS` de la última versión a una carpeta nueva dentro de `%LOCALAPPDATA%\Temp`, comprueba el SHA-256 y, si el exe va firmado, su firma.
- Abre el asistente con `--once`. Él mismo pide permiso de administrador cuando lo necesita.
- Con esta forma, seguir después de los reinicios y borrarse al terminar (dejando solo el registro de deshacer y los logs en `%ProgramData%\WinOSRust`) todavía no está hecho.
- Desde un PowerShell de administrador, los pasos de scoop se omitirán, porque scoop no se instala como administrador.

Para deshacer los ajustes, las piezas de WinRust, las asociaciones y las apps que WinOSRust instaló por su cuenta (las de winget, las de la Microsoft Store y el punto de restauración se quedan). El exe abre «Deshacer» con la lista de lo que se revierte y de lo que no se puede deshacer, y no toca nada hasta que confirmas. Primero revierte lo de tu cuenta sin permisos de administrador y después pide permiso para lo del equipo; lo de tu cuenta nunca se ejecuta como administrador. Lo que hizo otra cuenta de Windows solo se deshace desde esa cuenta. Lee solo el registro de deshacer de `%ProgramData%\WinOSRust\undo`, no el catálogo. Comando todavía no disponible, llegará con la primera versión firmada:

```powershell
irm https://github.com/AndresDvst/WinOSRust/releases/latest/download/revert.ps1 | iex
```

En quién confías: en la cuenta de GitHub del proyecto y en cómo se publican sus versiones (lo que se exige antes de publicar está en «Publicar una versión»). El SHA-256 solo protege de una descarga rota, porque el exe y `SHA256SUMS` vienen del mismo sitio. La firma del exe es una segunda capa: mientras no vaya firmado, el comando avisa antes de abrirlo.

### ISO personal (avanzado)

Opcional: todavía no se ha probado en hardware real. `scripts/build-iso.ps1` crea, a partir de la ISO oficial de Windows 11, una ISO propia con WinOSRust ya preparado:

- comprueba el SHA-256 de la ISO con el que le das (el que publica Microsoft) y el de `winosrust.exe` con el de `SHA256SUMS`, y no suelta ninguno de los dos archivos hasta acabar;
- trabaja en una carpeta nueva, junto a la ISO nueva, que solo pueden tocar los administradores y SYSTEM; por eso la ISO nueva tiene que ir en un disco fijo NTFS;
- copia `winosrust.exe` a `Program Files\WinOSRust` dentro de cada edición de `install.wim` (o solo de las que indiques con `-Index`);
- añade la entrada `WinOSRustStartup` en `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run`, que abre `winosrust.exe --startup` cada vez que alguien inicia sesión, y la marca `HKLM\SOFTWARE\WinOSRust` (`Base = image`);
- activa `BypassNRO`, para poder seguir la instalación sin conexión;
- añade `iso/autounattend.xml`: instalación en español de México y sin las pantallas de cuenta de Microsoft. La cuenta local la creas tú durante la instalación; no lleva claves de producto ni contraseñas.

Necesita Windows PowerShell 5.1 abierto como administrador, unos 15 GB libres en la carpeta de la ISO nueva y `oscdimg.exe` del Windows ADK. No descarga nada:

```powershell
winget install --id Microsoft.WindowsADK -e --override "/quiet /features OptionId.DeploymentTools"
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-iso.ps1 -Iso <ISO oficial> -IsoSha256 <SHA-256 de la ISO> -Exe <winosrust.exe> -ExeSha256 <SHA-256 de SHA256SUMS> -Output <ISO nueva>
```

«No volver a mostrar» todavía no quita la entrada de inicio. Para quitarla a mano, desde un administrador: `reg delete HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run /v WinOSRustStartup /f`.

## Compilar desde el código

Requisitos:

- Windows 11.
- Rust en la versión fijada en `rust-toolchain.toml` (ahora `1.99.1`). Con [rustup](https://rustup.rs) instalado, `cargo` descarga esa versión la primera vez.
- Visual Studio Build Tools con la carga de trabajo de C++ para escritorio (MSVC y el SDK de Windows).

Desde PowerShell, en la carpeta del repositorio:

```powershell
cargo build --release --locked -p winosrust-app
cargo test --workspace --locked
```

El exe queda en `target\release\winosrust.exe`.

Pruebas en Linux: el CI (`.github/workflows/ci.yml`) las ejecuta en Ubuntu después de instalar estas bibliotecas:

```bash
sudo apt-get update && sudo apt-get install -y --no-install-recommends libfontconfig1-dev libx11-dev libx11-xcb-dev
cargo test --workspace --locked
```

El job de Windows del CI ejecuta el mismo `cargo test --workspace --locked` en `windows-latest`.

## Usage

### One-line command (not available yet)

> **Not available yet:** it will come with the first signed release. There is no release and no `run.ps1` attached yet. Meanwhile, use «Build from source».

Open PowerShell (a normal one, not an administrator one) and run:

```powershell
irm https://github.com/AndresDvst/WinOSRust/releases/latest/download/run.ps1 | iex
```

- It downloads `winosrust.exe` and `SHA256SUMS` from the latest release into a new folder inside `%LOCALAPPDATA%\Temp`, checks the SHA-256 and, once the exe is signed, its signature.
- It opens the wizard with `--once`. The wizard asks for administrator rights itself when it needs them.
- In this form, carrying on after reboots and deleting itself when done (leaving only the undo record and the logs in `%ProgramData%\WinOSRust`) is not done yet.
- From an administrator PowerShell, the scoop steps will be skipped, because scoop does not install as administrator.

To undo the tweaks, the WinRust components, the file associations and the apps WinOSRust installed on its own (the restore point and the apps from winget or the Microsoft Store stay). The exe opens «Deshacer» with the list of what is reverted and what cannot be undone, and changes nothing until you confirm. It first reverts your account's changes without administrator rights and then asks for permission for the machine-wide ones; your account's part never runs as administrator. What another Windows account did is undone only from that account. It reads only the undo record in `%ProgramData%\WinOSRust\undo`, not the catalog. Not available yet, it comes with the first signed release:

```powershell
irm https://github.com/AndresDvst/WinOSRust/releases/latest/download/revert.ps1 | iex
```

Who you trust: the project's GitHub account and how its releases are published (the pre-publish checklist is under «Publicar una versión» / Releasing). The SHA-256 only protects against a broken download, because the exe and `SHA256SUMS` come from the same place. The exe's signature is a second layer: until the exe is signed, the command warns you before it opens it.

### Personal ISO (advanced)

Optional: it has not been tested on real hardware yet. `scripts/build-iso.ps1` turns the official Windows 11 ISO into your own ISO with WinOSRust ready:

- it checks the ISO's SHA-256 against the one you give it (the one Microsoft publishes) and the SHA-256 of `winosrust.exe` against the one in `SHA256SUMS`, and keeps both files open until it ends;
- it works in a new folder next to the new ISO that only administrators and SYSTEM can touch, so the new ISO has to go on a fixed NTFS drive;
- it copies `winosrust.exe` to `Program Files\WinOSRust` inside every edition of `install.wim` (or only the ones you pass with `-Index`);
- it adds the `WinOSRustStartup` entry under `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run`, which opens `winosrust.exe --startup` every time someone signs in, and the `HKLM\SOFTWARE\WinOSRust` marker (`Base = image`);
- it turns on `BypassNRO`, so setup can carry on offline;
- it adds `iso/autounattend.xml`: Mexican Spanish setup without the Microsoft account screens. You create the local account yourself during setup; there are no product keys and no passwords.

It needs Windows PowerShell 5.1 run as administrator, about 15 GB free in the new ISO's folder and `oscdimg.exe` from the Windows ADK. It downloads nothing:

```powershell
winget install --id Microsoft.WindowsADK -e --override "/quiet /features OptionId.DeploymentTools"
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-iso.ps1 -Iso <official ISO> -IsoSha256 <SHA-256 of the ISO> -Exe <winosrust.exe> -ExeSha256 <SHA-256 from SHA256SUMS> -Output <new ISO>
```

«No volver a mostrar» (don't show again) does not remove the startup entry yet. To remove it by hand, from an administrator: `reg delete HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run /v WinOSRustStartup /f`.

## Build from source

Requirements:

- Windows 11.
- Rust at the version pinned in `rust-toolchain.toml` (currently `1.99.1`). With [rustup](https://rustup.rs) installed, `cargo` downloads it the first time.
- Visual Studio Build Tools with the C++ desktop workload (MSVC and the Windows SDK).

From PowerShell, in the repository folder:

```powershell
cargo build --release --locked -p winosrust-app
cargo test --workspace --locked
```

The exe ends up in `target\release\winosrust.exe`.

Tests on Linux: CI (`.github/workflows/ci.yml`) runs them on Ubuntu after installing these libraries:

```bash
sudo apt-get update && sudo apt-get install -y --no-install-recommends libfontconfig1-dev libx11-dev libx11-xcb-dev
cargo test --workspace --locked
```

The CI Windows job runs the same `cargo test --workspace --locked` on `windows-latest`.

## Qué no hace

- No reparte imágenes de Windows. Cada uno usa su ISO oficial de Microsoft y su propia licencia de Windows.
- No quita Edge, WebView2, Microsoft Defender ni Windows Update.

## Avisos

WinOSRust no es un proyecto de Microsoft ni está afiliado a Microsoft. Windows es una marca de Microsoft. Los programas del catálogo son de terceros, cada uno con su licencia; WinOSRust solo los instala desde sus fuentes oficiales.

## Política de firma de código

Free code signing provided by SignPath.io, certificate by SignPath Foundation ([about.signpath.io](https://about.signpath.io) · [signpath.org](https://signpath.org)).

Las versiones firmadas empezarán cuando el proyecto sea aceptado en el programa de SignPath Foundation. Hasta entonces, las versiones son betas sin firmar (la primera es una beta) y Windows SmartScreen puede avisar al abrirlas.

Roles:

- **Committers and reviewers** (escriben y revisan el código): el dueño del repositorio, [AndresDvst](https://github.com/AndresDvst).
- **Approvers** (aprueban la firma): el dueño del repositorio, [AndresDvst](https://github.com/AndresDvst).

Cada solicitud de firma se aprueba a mano. Solo se firman los builds de las GitHub Actions de este repositorio, en runners alojados por GitHub. Las contribuciones externas se revisan antes de fusionarlas.

## Privacidad

WinOSRust no tiene telemetría y no envía nada al proyecto. Solo se conecta cuando hace falta para lo que eliges o abres:

- para descargar los programas que seleccionas, desde sus fuentes oficiales, GitHub Releases (también el comando de una línea, cuando exista), winget y scoop. El instalador de scoop y los de algunos programas se bajan de GitHub (`raw.githubusercontent.com`);
- los drivers del fabricante de tu gráfica o procesador (NVIDIA, AMD), si los eliges;
- Windows Update, al buscar o instalar drivers;
- los logotipos de las apps, desde sus sitios oficiales o GitHub: solo imágenes, cuando abres las pantallas de apps. No se descargan si ejecutas WinOSRust como administrador.

Esas peticiones llegan a cada tercero con los datos normales de red: la dirección IP y el user agent de curl. Los IDs de hardware que se usan para emparejar drivers se quedan en el PC; WinOSRust no los envía a nadie. Windows Update sí consulta a Microsoft al buscar drivers, como siempre hace Windows. Los programas que instalas tienen sus propias conexiones, que WinOSRust no controla.

## Code signing policy

Free code signing provided by SignPath.io, certificate by SignPath Foundation ([about.signpath.io](https://about.signpath.io) · [signpath.org](https://signpath.org)).

Signed releases will start once the project is accepted into the SignPath Foundation programme. Until then, releases are unsigned betas (the first one is a beta) and Windows SmartScreen may warn when they are opened.

Roles:

- **Committers and reviewers** (write and review the code): the repository owner, [AndresDvst](https://github.com/AndresDvst).
- **Approvers** (approve the signing): the repository owner, [AndresDvst](https://github.com/AndresDvst).

Each signing request is approved manually. Only builds from this repository's GitHub Actions on GitHub-hosted runners are signed. Outside contributions are reviewed before they are merged.

## Privacy

WinOSRust has no telemetry and sends nothing to the project. It only connects when needed for what you choose or open:

- to download the programs you select, from their official sources, GitHub Releases (also the one-line command, once it exists), winget and scoop. The scoop installer and some programs' installers are fetched from GitHub (`raw.githubusercontent.com`);
- the drivers from your graphics or processor maker (NVIDIA, AMD), if you choose them;
- Windows Update, when searching for or installing drivers;
- the apps' logos, from their official sites or GitHub: images only, when you open the app screens. They are not downloaded when you run WinOSRust as administrator.

These requests reach each third party with the usual network data: the IP address and the curl user agent. The hardware IDs used to match drivers stay on the PC; WinOSRust does not send them to anyone. Windows Update does contact Microsoft when searching for drivers, as Windows always does. The programs you install have their own connections, which WinOSRust does not control.

## Publicar una versión

Al subir una etiqueta igual a la versión de `Cargo.toml` (por ejemplo `git tag v0.1.0` y `git push origin v0.1.0`), `.github/workflows/release.yml` publica la versión:

- en `windows-latest` pasa `cargo fmt`, clippy y las pruebas, y la puerta `cargo test -p winosrust-core --test bootstrap -- --ignored`, que falla mientras `run.ps1` y `revert.ps1` no exijan la firma (`$RequireSignature = $true`);
- compila `winosrust.exe`, lo firma con SignPath y comprueba con `scripts/check-signature.ps1` que la firma es válida, lleva sello de tiempo y es del firmante de `WINOSRUST_SIGNER`;
- si SignPath no está configurado, falla antes de publicar: nunca sale un exe sin firmar;
- adjunta `winosrust.exe`, `SHA256SUMS` y `winosrust-X.Y.Z-src.tar.gz`, el código de la etiqueta con todas sus dependencias (`cargo vendor`), como pide la GPL-3.0 del exe. Las notas enlazan al código de la etiqueta;
- `run.ps1` y `revert.ps1` todavía no se adjuntan.

Lanzarlo a mano (Actions › Release › Run workflow) es un ensayo: compila, prueba y prepara el código fuente, pero no entra en el entorno `release`, no firma y no publica.

Configurar SignPath, una vez, cuando el repositorio sea público:

1. Pedir el programa gratuito de código abierto de SignPath Foundation y crear el proyecto `WinOSRust` con la política `release-signing` (si se llaman de otra forma, van en las variables `SIGNPATH_PROJECT_SLUG` y `SIGNPATH_SIGNING_POLICY_SLUG`).
2. En Settings › Environments, crear el entorno `release`: solo para etiquetas `v*` y con un revisor obligatorio. La firma solo corre en ese entorno.
3. En ese entorno, no en el repositorio entero, guardar el secreto `SIGNPATH_API_TOKEN` (el token de un usuario de CI de SignPath que pueda enviar solicitudes al proyecto) y las variables `SIGNPATH_ORGANIZATION_ID` y `WINOSRUST_SIGNER`.
4. `WINOSRUST_SIGNER` es el sujeto exacto del certificado, sin comodines (por ejemplo `CN=SignPath Foundation, O=SignPath Foundation, L=Lewes, S=Delaware, C=US`). Tiene que encajar con el `$Signer` de `run.ps1` y `revert.ps1` (`CN=SignPath Foundation,*`). El sujeto real se copia del primer exe firmado con `(Get-AuthenticodeSignature winosrust.exe).SignerCertificate.Subject`. Si la primera release falla en esta comprobación exacta, el sujeto real aparece en el error de `check-signature.ps1` y en SignPath: cópialo tal cual en `WINOSRUST_SIGNER` y vuelve a lanzarla.

Antes de publicar los comandos de una línea:

- 2FA en la cuenta de GitHub;
- etiquetas `v*` protegidas;
- versiones inmutables activadas en el repositorio;
- `$RequireSignature = $true` en `run.ps1` y `revert.ps1`; mientras no, la puerta de arriba para la release.

Para probar los comandos sin red, `-From` se lee de la línea de comandos del proceso de PowerShell, no de variables de la sesión. La forma admitida es `powershell -File run.ps1 -From <carpeta>` (o `-From:<carpeta>`), con una carpeta de un disco local que tenga `winosrust.exe` y `SHA256SUMS`.

Releasing: pushing a tag equal to the version in `Cargo.toml` (for example `git tag v0.1.0` and `git push origin v0.1.0`) makes `.github/workflows/release.yml` publish the release:

- on `windows-latest` it runs `cargo fmt`, clippy and the tests, plus the gate `cargo test -p winosrust-core --test bootstrap -- --ignored`, which fails until `run.ps1` and `revert.ps1` require the signature (`$RequireSignature = $true`);
- it builds `winosrust.exe`, signs it with SignPath and checks with `scripts/check-signature.ps1` that the signature is valid, timestamped and from the `WINOSRUST_SIGNER` signer;
- if SignPath is not set up, it fails before publishing: an unsigned exe is never released;
- it attaches `winosrust.exe`, `SHA256SUMS` and `winosrust-X.Y.Z-src.tar.gz`, the tag's source with every dependency (`cargo vendor`), as the exe's GPL-3.0 requires. The notes link to the tag's source;
- `run.ps1` and `revert.ps1` are not attached yet.

Running it by hand (Actions › Release › Run workflow) is a dry run: it builds, tests and prepares the source archive, but it does not enter the `release` environment, sign or publish.

Setting up SignPath, once, when the repository is public:

1. Apply to the SignPath Foundation free open source programme and create the `WinOSRust` project with the `release-signing` policy (other names go in the `SIGNPATH_PROJECT_SLUG` and `SIGNPATH_SIGNING_POLICY_SLUG` variables).
2. Under Settings › Environments, create the `release` environment: only for `v*` tags and with a required reviewer. Signing only runs in that environment.
3. In that environment, not repository-wide, store the `SIGNPATH_API_TOKEN` secret (the token of a SignPath CI user allowed to submit requests to the project) and the `SIGNPATH_ORGANIZATION_ID` and `WINOSRUST_SIGNER` variables.
4. `WINOSRUST_SIGNER` is the exact certificate subject, without wildcards (for example `CN=SignPath Foundation, O=SignPath Foundation, L=Lewes, S=Delaware, C=US`). It has to fit the `$Signer` in `run.ps1` and `revert.ps1` (`CN=SignPath Foundation,*`). Copy the real subject from the first signed exe with `(Get-AuthenticodeSignature winosrust.exe).SignerCertificate.Subject`. If the first release fails this exact check, the real subject shows in the `check-signature.ps1` error and in SignPath: copy it as is into `WINOSRUST_SIGNER` and run it again.

Before publishing the one-line commands:

- 2FA on the GitHub account;
- protected `v*` tags;
- immutable releases turned on for the repository;
- `$RequireSignature = $true` in `run.ps1` and `revert.ps1`; until then, the gate above stops the release.

To test the commands offline, `-From` is read from the PowerShell process command line, not from session variables. The supported way is `powershell -File run.ps1 -From <dir>` (or `-From:<dir>`), with a folder on a fixed local drive that holds `winosrust.exe` and `SHA256SUMS`.

## Licencia

El código fuente de WinOSRust es MIT (ver [LICENSE](LICENSE)). El `winosrust.exe` compilado incluye ilustraciones GPL-3.0, AGPL-3.0, GPL-2.0-or-later y EUPL-1.2 y se distribuye bajo la GPL-3.0; código fuente: https://github.com/AndresDvst/WinOSRust. Cada ilustración conserva su propia licencia y no se concede ningún derecho de marca. Los avisos completos están en [NOTICES](NOTICES) e `installer/app/assets/THIRD-PARTY.txt`.

Otros logotipos no van dentro del `.exe`: WinOSRust muestra el icono del programa si ya está instalado o descarga una sola vez el logotipo desde su dueño (campo `icon_download` del catálogo, comprobado con SHA-256) a `%LOCALAPPDATA%\WinOSRust\icons`. Si no puede, muestra las iniciales.
