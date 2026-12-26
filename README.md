# WinOSRust

Instalador gráfico, escrito en Rust, para dejar Windows 11 más ligero: cambia programas de Windows por alternativas que consumen menos (la mayoría en Rust), aplica ajustes de telemetría en tres niveles y actualiza los drivers.

Estado: diseño. Todavía no hay código.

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

### Comando de una línea

Abre PowerShell (el normal, no el de administrador) y ejecuta:

```powershell
irm https://github.com/AndresDvst/WinOSRust/releases/latest/download/run.ps1 | iex
```

- Baja `winosrust.exe` y `SHA256SUMS` de la última versión a una carpeta nueva dentro de `%LOCALAPPDATA%\Temp`, comprueba el SHA-256 y, si el exe va firmado, su firma.
- Abre el asistente con `--once`. Él mismo pide permiso de administrador cuando lo necesita.
- Seguir después de los reinicios y borrarse al terminar, dejando solo el registro de deshacer y los logs en `%ProgramData%\WinOSRust`, llega en M5.
- Desde un PowerShell de administrador, los pasos de scoop se omitirán, porque scoop no se instala como administrador.

Para deshacer los ajustes, las piezas de WinRust y las asociaciones (las apps se quedan). Deshacer llega en M8; hasta entonces este comando solo abre el exe con `--undo`:

```powershell
irm https://github.com/AndresDvst/WinOSRust/releases/latest/download/revert.ps1 | iex
```

En quién confías: en la cuenta de GitHub del proyecto y en la protección de sus versiones (2FA y etiquetas `v*` protegidas). El SHA-256 solo protege de una descarga rota, porque el exe y `SHA256SUMS` vienen del mismo sitio. La firma del exe es una segunda capa: mientras no vaya firmado, el comando avisa antes de abrirlo.

## Usage

### One-line command

Open PowerShell (a normal one, not an administrator one) and run:

```powershell
irm https://github.com/AndresDvst/WinOSRust/releases/latest/download/run.ps1 | iex
```

- It downloads `winosrust.exe` and `SHA256SUMS` from the latest release into a new folder inside `%LOCALAPPDATA%\Temp`, checks the SHA-256 and, once the exe is signed, its signature.
- It opens the wizard with `--once`. The wizard asks for administrator rights itself when it needs them.
- Carrying on after reboots and deleting itself when done, leaving only the undo record and the logs in `%ProgramData%\WinOSRust`, is coming in M5.
- From an administrator PowerShell, the scoop steps will be skipped, because scoop does not install as administrator.

To undo the tweaks, the WinRust components and the file associations (apps stay installed). Undo is coming in M8; until then this command only opens the exe with `--undo`:

```powershell
irm https://github.com/AndresDvst/WinOSRust/releases/latest/download/revert.ps1 | iex
```

Who you trust: the project's GitHub account and its release protection (2FA and protected `v*` tags). The SHA-256 only protects against a broken download, because the exe and `SHA256SUMS` come from the same place. The exe's signature is a second layer: until the exe is signed, the command warns you before it opens it.

## Qué no hace

- No reparte imágenes de Windows. Cada uno usa su ISO oficial de Microsoft y su propia licencia de Windows.
- No quita Edge, WebView2, Microsoft Defender ni Windows Update.

## Avisos

WinOSRust no es un proyecto de Microsoft ni está afiliado a Microsoft. Windows es una marca de Microsoft. Los programas del catálogo son de terceros, cada uno con su licencia; WinOSRust solo los instala desde sus fuentes oficiales.

## Publicar una versión

Antes de publicar, la release tiene que pasar `cargo test -p winosrust-core --test bootstrap -- --ignored`. Falla mientras `run.ps1` y `revert.ps1` no exijan la firma (`$RequireSignature = $true`). `release.yml` (M11) lo ejecutará.

Releasing: the release must pass `cargo test -p winosrust-core --test bootstrap -- --ignored`. It fails until `run.ps1` and `revert.ps1` require the signature (`$RequireSignature = $true`). `release.yml` (M11) will run it.

## Licencia

El código fuente de WinOSRust es MIT (ver [LICENSE](LICENSE)). El `winosrust.exe` compilado incluye ilustraciones GPL-3.0, AGPL-3.0, GPL-2.0-or-later y EUPL-1.2 y se distribuye bajo la GPL-3.0; código fuente: https://github.com/AndresDvst/WinOSRust. Cada ilustración conserva su propia licencia y no se concede ningún derecho de marca. Los avisos completos están en [NOTICES](NOTICES) e `installer/app/assets/THIRD-PARTY.txt`.
