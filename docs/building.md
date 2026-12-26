# Compilar desde el código / Build from source

Idiomas: [Español](#compilar-desde-el-código) · [English](#build-from-source)

Volver: [README](../README.md) · [README in English](README.en.md)

## Compilar desde el código

Requisitos:

- Windows 11.
- Rust en la versión fijada en [`rust-toolchain.toml`](../rust-toolchain.toml) (ahora `1.99.1`). Con [rustup](https://rustup.rs) instalado, `cargo` descarga esa versión la primera vez.
- Visual Studio Build Tools con la carga de trabajo de C++ para escritorio (MSVC y el SDK de Windows).

Desde PowerShell, en la carpeta del repositorio:

```powershell
cargo build --release --locked -p winosrust-app
cargo test --workspace --locked
```

El exe queda en `target\release\winosrust.exe`.

Pruebas en Linux: el CI ([`.github/workflows/ci.yml`](../.github/workflows/ci.yml)) las ejecuta en Ubuntu después de instalar estas bibliotecas:

```bash
sudo apt-get update && sudo apt-get install -y --no-install-recommends libfontconfig1-dev libx11-dev libx11-xcb-dev
cargo test --workspace --locked
```

El job de Windows del CI ejecuta el mismo `cargo test --workspace --locked` en `windows-latest`.

## Build from source

Requirements:

- Windows 11.
- Rust at the version pinned in [`rust-toolchain.toml`](../rust-toolchain.toml) (currently `1.99.1`). With [rustup](https://rustup.rs) installed, `cargo` downloads it the first time.
- Visual Studio Build Tools with the C++ desktop workload (MSVC and the Windows SDK).

From PowerShell, in the repository folder:

```powershell
cargo build --release --locked -p winosrust-app
cargo test --workspace --locked
```

The exe ends up in `target\release\winosrust.exe`.

Tests on Linux: CI ([`.github/workflows/ci.yml`](../.github/workflows/ci.yml)) runs them on Ubuntu after installing these libraries:

```bash
sudo apt-get update && sudo apt-get install -y --no-install-recommends libfontconfig1-dev libx11-dev libx11-xcb-dev
cargo test --workspace --locked
```

The CI Windows job runs the same `cargo test --workspace --locked` on `windows-latest`.
