# Security Policy

## Supported versions

Security fixes go to the latest release and to the `main` branch. Before the first release, only `main` is supported.

## Reporting a vulnerability

Do not report vulnerabilities in a public issue or pull request. Use GitHub's private reporting instead: open the **Security** tab of this repository and click **Report a vulnerability** (private vulnerability reporting).

Include the affected version or commit, the Windows version, the steps to reproduce it and its impact.

## Scope

In scope:

- the installer (`winosrust.exe`) and its interface;
- the elevated worker (`winosrust-worker`) and how the app starts it and talks to it;
- the PowerShell scripts in `scripts/`, and `run.ps1` and `revert.ps1` once they are published;
- the download of catalog entries and the SHA-256 checks against the values pinned in the catalog;
- the release checks (`SHA256SUMS` and the code signature) and the ISO builder in `scripts/build-iso.ps1`.

Out of scope: the third-party programs in the catalog (report them to their vendors), Windows and other Microsoft products.

## Español

Para reportar una vulnerabilidad, no abras un issue ni un pull request público: usa **Security › Report a vulnerability** en este repositorio. Las vulnerabilidades del instalador, del worker elevado, de los scripts y de la descarga del catálogo están dentro del alcance; los programas de terceros, no.
