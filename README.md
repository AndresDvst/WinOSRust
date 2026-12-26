<div align="center">

<img src="installer/app/assets/winosrust.png" width="120" alt="Icono de WinOSRust">

# WinOSRust

**Windows 11, a dieta. Tú decides cada cambio, y casi todos se pueden deshacer.**

[![Licencia: MIT](https://img.shields.io/github/license/AndresDvst/WinOSRust)](LICENSE)
[![CI](https://github.com/AndresDvst/WinOSRust/actions/workflows/ci.yml/badge.svg)](https://github.com/AndresDvst/WinOSRust/actions/workflows/ci.yml)
[![Última versión](https://img.shields.io/github/v/release/AndresDvst/WinOSRust?include_prereleases&label=versi%C3%B3n)](https://github.com/AndresDvst/WinOSRust/releases)
![Hecho con Rust](https://img.shields.io/badge/hecho%20con-Rust-dea584?logo=rust&logoColor=white)

**[🇬🇧 Read in English](docs/README.en.md)**

</div>

WinOSRust es un instalador gráfico, escrito en Rust, que deja Windows 11 listo para usar con programas más ligeros. Cambia programas pesados de Windows por alternativas que consumen menos (la mayoría son apps en Rust), aplica ajustes de privacidad y actualiza los drivers. Te enseña todo antes y no cambia nada hasta que lo confirmas.

> **Estado:** ya está la [primera beta (0.1.0 beta 1)](https://github.com/AndresDvst/WinOSRust/releases/tag/0.1.0-beta.1). No va firmada y todavía se están haciendo pruebas en Windows real. Lee [Descargar](#descargar) antes de ejecutar nada.

<p align="center">
  <img src="docs/images/welcome.png" width="720" alt="Pantalla de bienvenida de WinOSRust">
</p>

## Qué lo hace distinto

- **Todo es opcional.** No se instala ni se cambia nada hasta que lo confirmas en la vista previa.
- **Sobre todo en Rust.** La mayoría de los programas que sustituye son apps en Rust.
- **Se puede deshacer.** WinOSRust registra lo que cambia, y la pantalla Deshacer revierte casi todo. El punto de restauración y las apps de winget o de la Microsoft Store se quedan.
- **Ajustes del sistema en tres niveles:** básico, medio y extremo, basados en [WinUtil](https://github.com/ChrisTitusTech/winutil) (MIT).
- **Drivers desde Windows Update,** y la app del fabricante de tu gráfica o procesador, si la quieres.
- **Sin telemetría.** No envía nada al proyecto. Mira [privacidad](docs/privacy.md).

## Capturas

<p align="center">
  <img src="docs/images/tweak-levels.png" width="300" alt="Ajustes del sistema en tres niveles">
  <img src="docs/images/personalization.png" width="300" alt="Personalización con logotipos de los programas">
  <img src="docs/images/optional-apps.png" width="300" alt="Lista de apps opcionales">
</p>

## Un vistazo al catálogo

- **Interfaz y archivos:** WinRust, Smooth, Norbanner, Glint, RustyFiles
- **Administrador de tareas, portapapeles, grabación de pantalla:** Argus, HyperTask, Beetroot, Cap
- **Música, PDF, notas:** Aeri, Kopuz, Paperbat, Rnote
- **Terminal:** Alacritty, WezTerm, Rio, Windows Terminal, Starship, Nushell, más ripgrep, bat, eza, zoxide y compañía
- **Navegadores:** Brave, Firefox, Chrome, Vivaldi, Opera (Edge se queda siempre)

La lista completa está en [docs/catalog.md](docs/catalog.md). Algunos programas siguen en seguimiento y entrarán más adelante.

## Descargar

- **Beta (sin firmar):** descárgala desde [Releases](https://github.com/AndresDvst/WinOSRust/releases). Como todavía no va firmada, Windows SmartScreen avisará al abrirla. Continúa solo si confías en el origen.
- **Comprobar la descarga:** compara el SHA-256 del archivo con el valor de `SHA256SUMS`:

  ```powershell
  Get-FileHash .\winosrust.exe -Algorithm SHA256
  ```

- **Comando de una línea:** próximamente. Detalles en [docs/usage.md](docs/usage.md).
- **ISO personal (avanzado):** próximamente, y todavía no probada en hardware real. Detalles en [docs/usage.md](docs/usage.md).

## Compilar desde el código

Necesitas Windows 11, la versión de Rust fijada en [`rust-toolchain.toml`](rust-toolchain.toml) (rustup la descarga por ti) y Visual Studio Build Tools con la carga de trabajo de C++ para escritorio.

```powershell
cargo build --release --locked -p winosrust-app
```

El exe queda en `target\release\winosrust.exe`. Las pruebas, las dependencias de Linux y la configuración del CI están en [docs/building.md](docs/building.md).

## Deshacer

La mayoría de los cambios se pueden revertir desde la pantalla **Deshacer**. Lista lo que va a revertir y lo que no puede, y no cambia nada hasta que confirmas. Detalles en [docs/usage.md](docs/usage.md#deshacer).

## Code signing policy

*Política de firma de código*

Free code signing provided by SignPath.io, certificate by SignPath Foundation ([about.signpath.io](https://about.signpath.io) · [signpath.org](https://signpath.org)).

Las versiones firmadas empezarán cuando el proyecto sea aceptado en el programa de SignPath Foundation. Hasta entonces, las versiones son betas sin firmar (la primera es una beta) y Windows SmartScreen puede avisar al abrirlas.

Roles:

- **Committers and reviewers** (escriben y revisan el código): el dueño del repositorio, [AndresDvst](https://github.com/AndresDvst).
- **Approvers** (aprueban la firma): el dueño del repositorio, [AndresDvst](https://github.com/AndresDvst).

Cada solicitud de firma se aprueba a mano. Solo se firman los builds de las GitHub Actions de este repositorio, en runners alojados por GitHub. Las contribuciones externas se revisan antes de fusionarlas.

<a id="privacy"></a>

## Privacidad

WinOSRust no tiene telemetría y no envía nada al proyecto. Solo se conecta a las fuentes oficiales de los programas que eliges, a los servicios de drivers y Windows Update cuando los usas, y a los logotipos de las apps cuando abres esas pantallas. Detalles completos en [docs/privacy.md](docs/privacy.md).

## 💜 Apoya el proyecto

WinOSRust es de código abierto y se hace con tiempo y cariño. Si te sirve, puedes ayudar a que siga:

<p align="center">
  <a href="https://github.com/sponsors/AndresDvst"><img src="https://img.shields.io/badge/GitHub%20Sponsors-EA4AAA?style=for-the-badge&logo=githubsponsors&logoColor=white" alt="Apoyar en GitHub Sponsors"></a>
  <a href="https://buymeacoffee.com/andrescampos"><img src="https://img.shields.io/badge/Buy%20Me%20a%20Coffee-FFDD00?style=for-the-badge&logo=buymeacoffee&logoColor=black" alt="Invitar un café en Buy Me a Coffee"></a>
  <a href="https://www.patreon.com/c/AndresCampos"><img src="https://img.shields.io/badge/Patreon-FF424D?style=for-the-badge&logo=patreon&logoColor=white" alt="Apoyar en Patreon"></a>
</p>

También ayuda **dar una ⭐**, contar el proyecto o abrir un issue.

**Sígueme:** [![LinkedIn](https://img.shields.io/badge/LinkedIn-0A66C2?style=for-the-badge&logo=data%3Aimage%2Fsvg%2Bxml%3Bbase64%2CPHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCI%2BPHRpdGxlPkxpbmtlZEluPC90aXRsZT48cmVjdCB3aWR0aD0iMjQiIGhlaWdodD0iMjQiIHJ4PSIzIiBmaWxsPSIjZmZmIi8%2BPHBhdGggZmlsbD0iIzBBNjZDMiIgZD0iTTQgOWgzLjR2MTFINHpNNS43IDMuNmEyIDIgMCAxMTAgNCAyIDIgMCAwMTAtNHpNOS42IDloMy4ydjEuNWMuNi0xIDEuOS0xLjggMy42LTEuOCAyLjkgMCAzLjYgMS45IDMuNiA0LjVWMjBoLTMuNHYtNmMwLTEuNC0uMy0yLjQtMS43LTIuNC0xLjYwMCAwLTEuOSAxLjIwMC0xLjkgMi41MDBWMjBIOS42MDB6Ii8%2BPC9zdmc%2B)](https://www.linkedin.com/in/andrescamposg/) [![Instagram](https://img.shields.io/badge/Instagram-E4405F?style=for-the-badge&logo=instagram&logoColor=white)](https://www.instagram.com/andres.devback/) [![GitHub](https://img.shields.io/badge/GitHub-181717?style=for-the-badge&logo=github&logoColor=white)](https://github.com/AndresDvst)

📧 **Contacto** (empresas y colaboraciones): [![Escribir a andresjcampos20@gmail.com](https://img.shields.io/badge/andresjcampos20%40gmail.com-EA4335?style=for-the-badge&logo=gmail&logoColor=white)](mailto:andresjcampos20@gmail.com)

## Licencia

El código fuente es MIT ([LICENSE](LICENSE)). El `winosrust.exe` compilado incluye ilustraciones bajo GPL-3.0, AGPL-3.0, GPL-2.0-or-later y EUPL-1.2, y usa el toolkit de interfaz Slint bajo GPL-3.0, así que el exe se distribuye bajo GPL-3.0. Código fuente: <https://github.com/AndresDvst/WinOSRust>. Avisos completos en [NOTICES](NOTICES).

## Seguridad

Reporta las vulnerabilidades en privado, como explica [SECURITY.md](SECURITY.md).
