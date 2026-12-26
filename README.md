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

## Qué no hace

- No reparte imágenes de Windows. Cada uno usa su ISO oficial de Microsoft y su propia licencia de Windows.
- No quita Edge, WebView2, Microsoft Defender ni Windows Update.

## Avisos

WinOSRust no es un proyecto de Microsoft ni está afiliado a Microsoft. Windows es una marca de Microsoft. Los programas del catálogo son de terceros, cada uno con su licencia; WinOSRust solo los instala desde sus fuentes oficiales.

## Licencia

El código fuente de WinOSRust es MIT (ver [LICENSE](LICENSE)). El `winosrust.exe` compilado incluye ilustraciones GPL-3.0, AGPL-3.0, GPL-2.0-or-later y EUPL-1.2 y se distribuye bajo la GPL-3.0; código fuente: https://github.com/AndresDvst/WinOSRust. Cada ilustración conserva su propia licencia y no se concede ningún derecho de marca. Los avisos completos están en [NOTICES](NOTICES) e `installer/app/assets/THIRD-PARTY.txt`.
