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

- Baja `winosrust.exe` y `SHA256SUMS` de la última versión a una carpeta nueva dentro de tu `%TEMP%`, comprueba el SHA-256 y, si el exe va firmado, su firma.
- Abre el asistente con `--once`. Él mismo pide permiso de administrador cuando lo necesita.
- Sigue después de los reinicios. Al terminar se borra y solo deja el registro de deshacer y los logs en `%ProgramData%\WinOSRust`.
- Desde un PowerShell de administrador, los pasos de scoop se omiten: scoop no se instala como administrador.

Para deshacer los ajustes, las piezas de WinRust y las asociaciones (las apps se quedan):

```powershell
irm https://github.com/AndresDvst/WinOSRust/releases/latest/download/revert.ps1 | iex
```

El SHA-256 protege de una descarga rota, no de una versión publicada con malas intenciones: el exe y `SHA256SUMS` vienen del mismo sitio. La protección de verdad es la firma del exe. Hasta que vaya firmado, Windows SmartScreen puede avisar, y el comando lo dice con un aviso antes de abrirlo.

## Usage

### One-line command

Open PowerShell (a normal one, not an administrator one) and run:

```powershell
irm https://github.com/AndresDvst/WinOSRust/releases/latest/download/run.ps1 | iex
```

- It downloads `winosrust.exe` and `SHA256SUMS` from the latest release into a new folder inside your `%TEMP%`, checks the SHA-256 and, once the exe is signed, its signature.
- It opens the wizard with `--once`. The wizard asks for administrator rights itself when it needs them.
- It carries on after reboots. When it finishes it deletes itself and leaves only the undo record and the logs in `%ProgramData%\WinOSRust`.
- From an administrator PowerShell, the scoop steps are skipped: scoop does not install as administrator.

To undo the tweaks, the WinRust components and the file associations (apps stay installed):

```powershell
irm https://github.com/AndresDvst/WinOSRust/releases/latest/download/revert.ps1 | iex
```

The SHA-256 protects against a broken download, not against a malicious release: the exe and `SHA256SUMS` come from the same place. The real protection is the exe's signature. Until it is signed, Windows SmartScreen may warn you, and the command says so before it opens the wizard.

## Qué no hace

- No reparte imágenes de Windows. Cada uno usa su ISO oficial de Microsoft y su propia licencia de Windows.
- No quita Edge, WebView2, Microsoft Defender ni Windows Update.

## Avisos

WinOSRust no es un proyecto de Microsoft ni está afiliado a Microsoft. Windows es una marca de Microsoft. Los programas del catálogo son de terceros, cada uno con su licencia; WinOSRust solo los instala desde sus fuentes oficiales.

## Licencia

El código fuente de WinOSRust es MIT (ver [LICENSE](LICENSE)). El `winosrust.exe` compilado incluye ilustraciones GPL-3.0, AGPL-3.0, GPL-2.0-or-later y EUPL-1.2 y se distribuye bajo la GPL-3.0; código fuente: https://github.com/AndresDvst/WinOSRust. Cada ilustración conserva su propia licencia y no se concede ningún derecho de marca. Los avisos completos están en [NOTICES](NOTICES) e `installer/app/assets/THIRD-PARTY.txt`.
