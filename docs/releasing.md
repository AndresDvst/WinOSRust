# Publicar una versión / Releasing

Idiomas: [Español](#publicar-una-versión) · [English](#releasing)

Volver: [README](../README.md) · [README in English](README.en.md)

## Publicar una versión

Al subir una etiqueta igual a la versión de `Cargo.toml` (por ejemplo `git tag v0.1.0` y `git push origin v0.1.0`), [`.github/workflows/release.yml`](../.github/workflows/release.yml) publica la versión:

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

## Releasing

Releasing: pushing a tag equal to the version in `Cargo.toml` (for example `git tag v0.1.0` and `git push origin v0.1.0`) makes [`.github/workflows/release.yml`](../.github/workflows/release.yml) publish the release:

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
