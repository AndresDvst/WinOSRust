<div align="center">

<img src="../installer/app/assets/winosrust.png" width="120" alt="WinOSRust icon">

# WinOSRust

**Windows 11, trimmed down. Your call on every change, and an undo button for most of them.**

[![License: MIT](https://img.shields.io/github/license/AndresDvst/WinOSRust)](../LICENSE)
[![CI](https://github.com/AndresDvst/WinOSRust/actions/workflows/ci.yml/badge.svg)](https://github.com/AndresDvst/WinOSRust/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/AndresDvst/WinOSRust?include_prereleases&label=release)](https://github.com/AndresDvst/WinOSRust/releases)
![Made with Rust](https://img.shields.io/badge/made%20with-Rust-dea584?logo=rust&logoColor=white)

**[🇪🇸 Leer en español](../README.md)**

</div>

WinOSRust is a graphical installer, written in Rust, that gets a fresh Windows 11 ready to use with lighter programs. It swaps heavy Windows programs for lighter alternatives (most of them Rust apps), applies privacy tweaks and updates your drivers. It shows you everything first and changes nothing until you say so.

> **Status:** the [first beta (0.1.0 beta 1)](https://github.com/AndresDvst/WinOSRust/releases/tag/0.1.0-beta.1) is out. It is unsigned, and real-Windows testing is still going on. Read [Get it](#get-it) before you run anything.

<p align="center">
  <img src="images/welcome.png" width="720" alt="WinOSRust welcome screen">
</p>

## What makes it different

- **Optional, all the way down.** Nothing is installed or changed until you confirm it in the preview.
- **Mostly Rust.** Most of the replacement programs are Rust apps.
- **Undoable.** WinOSRust records what it changes, and the Undo screen reverts most of it. The restore point and apps from winget or the Microsoft Store stay put.
- **Three levels of system tweaks:** basic, medium and extreme, based on [WinUtil](https://github.com/ChrisTitusTech/winutil) (MIT).
- **Drivers from Windows Update,** plus the app from your graphics or processor maker, if you want it.
- **No telemetry.** It sends nothing to the project. See [privacy](privacy.md).

## Screens

<p align="center">
  <img src="images/tweak-levels.png" width="300" alt="System tweaks in three levels">
  <img src="images/personalization.png" width="300" alt="Personalization with program logos">
  <img src="images/optional-apps.png" width="300" alt="Optional apps list">
</p>

## A taste of the catalog

- **Interface and files:** WinRust, Smooth, Norbanner, Glint, RustyFiles
- **Task manager, clipboard, screen recording:** Argus, HyperTask, Beetroot, Cap
- **Music, PDF, notes:** Aeri, Kopuz, Paperbat, Rnote
- **Terminal:** Alacritty, WezTerm, Rio, Windows Terminal, Starship, Nushell, plus ripgrep, bat, eza, zoxide and friends
- **Browsers:** Brave, Firefox, Chrome, Vivaldi, Opera (Edge always stays)

The full list is in [docs/catalog.md](catalog.md). Some programs are still being tracked and will arrive later.

## Get it

- **Beta (unsigned):** download it from [Releases](https://github.com/AndresDvst/WinOSRust/releases). Because it is not signed yet, Windows SmartScreen will warn you when you open it. Only continue if you trust where you got it.
- **Check the download:** compare the file's SHA-256 with the value in `SHA256SUMS`:

  ```powershell
  Get-FileHash .\winosrust.exe -Algorithm SHA256
  ```

- **One-line command:** coming soon. Details in [docs/usage.md](usage.md).
- **Personal ISO (advanced):** coming soon, and not tested on real hardware yet. Details in [docs/usage.md](usage.md).

## Build from source

You need Windows 11, the Rust version pinned in [`rust-toolchain.toml`](../rust-toolchain.toml) (rustup fetches it for you) and the Visual Studio Build Tools with the C++ desktop workload.

```powershell
cargo build --release --locked -p winosrust-app
```

The exe ends up in `target\release\winosrust.exe`. Tests, Linux dependencies and the CI setup are in [docs/building.md](building.md).

## Undo

Most changes WinOSRust makes can be reverted from its **Undo** screen. It lists what it will revert and what it cannot, and it changes nothing until you confirm. Details in [docs/usage.md](usage.md#undo).

## Code signing policy

Free code signing provided by SignPath.io, certificate by SignPath Foundation ([about.signpath.io](https://about.signpath.io) · [signpath.org](https://signpath.org)).

Signed releases will start once the project is accepted into the SignPath Foundation programme. Until then, releases are unsigned betas (the first one is a beta) and Windows SmartScreen may warn when they are opened.

Roles:

- **Committers and reviewers** (write and review the code): the repository owner, [AndresDvst](https://github.com/AndresDvst).
- **Approvers** (approve the signing): the repository owner, [AndresDvst](https://github.com/AndresDvst).

Each signing request is approved manually. Only builds from this repository's GitHub Actions on GitHub-hosted runners are signed. Outside contributions are reviewed before they are merged.

## Privacy

WinOSRust has no telemetry and sends nothing to the project. It only connects to the official sources of the programs you pick, to driver and Windows Update services when you use them, and to the logos of the apps when you open those screens. Full details in [docs/privacy.md](privacy.md).

## 💜 Support the project

WinOSRust is open source and made with time and care. If it helps you, you can help keep it going:

<p align="center">
  <a href="https://github.com/sponsors/AndresDvst"><img src="https://img.shields.io/badge/GitHub%20Sponsors-EA4AAA?style=for-the-badge&logo=githubsponsors&logoColor=white" alt="Support on GitHub Sponsors"></a>
  <a href="https://buymeacoffee.com/andrescampos"><img src="https://img.shields.io/badge/Buy%20Me%20a%20Coffee-FFDD00?style=for-the-badge&logo=buymeacoffee&logoColor=black" alt="Buy me a coffee"></a>
  <a href="https://www.patreon.com/c/AndresCampos"><img src="https://img.shields.io/badge/Patreon-FF424D?style=for-the-badge&logo=patreon&logoColor=white" alt="Support on Patreon"></a>
</p>

Giving it a **⭐**, telling others about it or opening an issue helps too.

**Follow me:** [![LinkedIn](https://img.shields.io/badge/LinkedIn-0A66C2?style=for-the-badge&logo=data%3Aimage%2Fsvg%2Bxml%3Bbase64%2CPHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCI%2BPHRpdGxlPkxpbmtlZEluPC90aXRsZT48cmVjdCB3aWR0aD0iMjQiIGhlaWdodD0iMjQiIHJ4PSIzIiBmaWxsPSIjZmZmIi8%2BPHBhdGggZmlsbD0iIzBBNjZDMiIgZD0iTTQgOWgzLjR2MTFINHpNNS43IDMuNmEyIDIgMCAxMTAgNCAyIDIgMCAwMTAtNHpNOS42IDloMy4ydjEuNWMuNi0xIDEuOS0xLjggMy42LTEuOCAyLjkgMCAzLjYgMS45IDMuNiA0LjVWMjBoLTMuNHYtNmMwLTEuNC0uMy0yLjQtMS43LTIuNC0xLjYwMCAwLTEuOSAxLjIwMC0xLjkgMi41MDBWMjBIOS42MDB6Ii8%2BPC9zdmc%2B)](https://www.linkedin.com/in/andrescamposg/) [![Instagram](https://img.shields.io/badge/Instagram-E4405F?style=for-the-badge&logo=instagram&logoColor=white)](https://www.instagram.com/andres.devback/) [![GitHub](https://img.shields.io/badge/GitHub-181717?style=for-the-badge&logo=github&logoColor=white)](https://github.com/AndresDvst)

📧 **Contact** (companies and collaborations): [![Email andresjcampos20@gmail.com](https://img.shields.io/badge/andresjcampos20%40gmail.com-EA4335?style=for-the-badge&logo=gmail&logoColor=white)](mailto:andresjcampos20@gmail.com)

## License

The source code is MIT ([LICENSE](../LICENSE)). The compiled `winosrust.exe` includes artwork under GPL-3.0, AGPL-3.0, GPL-2.0-or-later and EUPL-1.2, and it uses the Slint UI toolkit under GPL-3.0, so the exe is distributed under GPL-3.0. Source code: <https://github.com/AndresDvst/WinOSRust>. Full notices in [NOTICES](../NOTICES).

## Security

Please report vulnerabilities privately, as described in [SECURITY.md](../SECURITY.md).
