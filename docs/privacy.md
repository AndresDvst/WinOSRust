# Privacidad / Privacy

Idiomas: [Español](#privacidad) · [English](#privacy)

Volver: [README](../README.md) · [README en español](README.es.md)

## Privacidad

WinOSRust no tiene telemetría y no envía nada al proyecto. Solo se conecta cuando hace falta para lo que eliges o abres:

- para descargar los programas que seleccionas, desde sus fuentes oficiales, GitHub Releases (también el comando de una línea, cuando exista), winget y scoop. El instalador de scoop y los de algunos programas se bajan de GitHub (`raw.githubusercontent.com`);
- los drivers del fabricante de tu gráfica o procesador (NVIDIA, AMD), si los eliges;
- Windows Update, al buscar o instalar drivers;
- los logotipos de las apps, desde sus sitios oficiales o GitHub: solo imágenes, cuando abres las pantallas de apps. No se descargan si ejecutas WinOSRust como administrador.

Esas peticiones llegan a cada tercero con los datos normales de red: la dirección IP y el user agent de curl. Los IDs de hardware que se usan para emparejar drivers se quedan en el PC; WinOSRust no los envía a nadie. Windows Update sí consulta a Microsoft al buscar drivers, como siempre hace Windows. Los programas que instalas tienen sus propias conexiones, que WinOSRust no controla.

## Privacy

WinOSRust has no telemetry and sends nothing to the project. It only connects when needed for what you choose or open:

- to download the programs you select, from their official sources, GitHub Releases (also the one-line command, once it exists), winget and scoop. The scoop installer and some programs' installers are fetched from GitHub (`raw.githubusercontent.com`);
- the drivers from your graphics or processor maker (NVIDIA, AMD), if you choose them;
- Windows Update, when searching for or installing drivers;
- the apps' logos, from their official sites or GitHub: images only, when you open the app screens. They are not downloaded when you run WinOSRust as administrator.

These requests reach each third party with the usual network data: the IP address and the curl user agent. The hardware IDs used to match drivers stay on the PC; WinOSRust does not send them to anyone. Windows Update does contact Microsoft when searching for drivers, as Windows always does. The programs you install have their own connections, which WinOSRust does not control.
