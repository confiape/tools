# Pruebas de la interfaz

Manejan la app de verdad, con ratón, dedos y teclado, y leen la pantalla **como texto** por accesibilidad. Las capturas
son solo para lo que no se puede comprobar así. En cada sistema, `driver` tiene las funciones para escribir una prueba y
`smoke` abre todas las herramientas de `core/src/registry.rs`.

La lógica se prueba aparte, sin ventana, con `cargo test --workspace`.

## Linux

Necesita `xvfb` y `python3-gi` con Atspi y GTK 3 (`gir1.2-atspi-2.0`, `gir1.2-gtk-3.0`), y Pillow para las capturas.

```sh
cargo build --release -p tools-slint
scripts/ui-tests/linux/session.sh scripts/ui-tests/linux/smoke.py
scripts/ui-tests/linux/session.sh 390x780 mi_prueba.py        # ventana de teléfono
PROGRAM=/usr/bin/tools-slint scripts/ui-tests/linux/session.sh scripts/ui-tests/linux/smoke.py
```

`session.sh` da a la prueba su propia pantalla, D-Bus, `HOME` y `XDG_RUNTIME_DIR`. Sin este último, el portal de archivos
de la prueba desmonta el de la sesión del usuario.

```python
from driver import *

start("base64")                      # o start() para la pantalla de inicio
fill("Texto", "año")
wait_text("YcOxbw==")
stop()
```

`desktop.py` prueba lo que la app hace fuera de su ventana: segunda apertura, bandeja, atajo, portapapeles e inicio con el sistema.
La bandeja es la de mentira de `fakes.py`. Con los nombres `window`, `tray`, `jobs`, `shortcut` y `offers` hace solo esa parte.

`media.py` prueba las herramientas de video, audio y texto de imágenes, y que al cancelar, cambiar de herramienta o cerrar a la mitad no
quede nada. `LONG` es un video de una hora o más. Con `net` también descarga de una lista, y necesita internet.

`open.py` prueba abrir lo que se guarda, con un `xdg-open` que solo apunta lo que se le pide.

`pdf.py` prueba «Ver PDF»: pasar páginas, zoom, mover la página y archivos dañados. Con `BIG=archivo.pdf` solo mide lo que tardan sus
páginas y la memoria.

`sheet.py` prueba «Ver Excel»: hojas, partes, búsqueda, CSV y archivos dañados. Con `BIG=archivo.xlsx` solo mide lo que tarda y la memoria.

`office.py CARPETA` prueba «Word y Excel a PDF» y «Ver Word» con los `.docx` y `.xlsx` de una carpeta. Descarga el conversor de internet
(34 MB); con `NET=0` usa el que ya descargó. No está en el CI.

`listener.py VOZ.wav` prueba «Traducir lo que suena» con el motor y los modelos reales, que tienen que estar en su carpeta, o se descargan con
`NET=1` (unos 830 MB). `sound.sh` le da un servidor de sonido propio, con PipeWire y WirePlumber. No está en el CI.

`mini.py` prueba la miniventana en X11, y `mini_gnome.py` en GNOME con Wayland (con `gnome.sh`): sitio, arrastrar, quedarse encima,
copiar y escala. Necesitan el programa con `--features inspect`, porque esa ventana no tiene accesibilidad en Linux.
`STRACE=1` comprueba además que sin la IP pública no sale nada a la red:

```sh
cargo build --release -p tools-slint --features inspect
STRACE=1 scripts/ui-tests/linux/session.sh 1300x800 scripts/ui-tests/linux/mini.py
```

### En un GNOME de verdad

`gnome.sh` inicia GNOME con Wayland, su bandeja y sus portales dentro de una máquina virtual sin red, que solo lee los programas
de este equipo. Necesita `gnome-shell`, `qemu-system-x86_64`, `busybox` y el kernel en un archivo que se pueda leer:

```sh
apt-get download linux-image-$(uname -r) && dpkg -x linux-image-*.deb kernel
KERNEL=kernel/boot/vmlinuz-$(uname -r) scripts/ui-tests/linux/gnome.sh scripts/ui-tests/linux/gnome.py
```

No inicies otro GNOME en el mismo equipo, ni siquiera aislado con `bwrap`: servicios como RustDesk buscan sesiones gráficas entre
todos los procesos y se pasan a esa, dejando la del usuario.
Con `session.sh` también puede pasar, por un momento: si alguien usa el equipo por RustDesk, no lances estas pruebas.

`panel_gnome.py` prueba el panel fijo: que las demás ventanas le dejen su sitio, escribir en él, cambiarlo de lado y volver a la ventana normal.

### En KDE, Sway y otros de Wayland

`wayland.py` prueba el portapapeles, la ventana única, el atajo, la bandeja y la miniventana dentro de una sesión de ese escritorio, en una
máquina virtual: `uinput.py` crea un ratón y un teclado, y no funciona fuera de una. Se probó con la imagen de nube de Ubuntu 26.04, que tiene
los paquetes `plasma-desktop`, `sddm`, `sway` y `labwc`, en QEMU con `-display none -vga none -device virtio-vga`. La orden `screendump` de QMP da las capturas.

En la máquina, con la app instalada como la deja su paquete, compilada con `--features inspect`, y estos archivos en una carpeta:

```sh
sudo chmod 666 /dev/uinput
mkdir -p ~/ui
systemd-run --user --wait --pipe --working-directory="$PWD" -E INPUT=uinput -E UI_ROOT="$HOME/ui" -E UI_WIDTH=1280 -E UI_HEIGHT=800 \
  -E PROGRAM=/usr/bin/tools-slint -E TRAY=952,777 python3 wayland.py        # o solo «main» o «small»
```

`TRAY` es el sitio del icono en la bandeja, que se ve en una captura. Lo que el escritorio no permite cuenta como bueno si la app lo explica.
El inicio con el sistema se comprueba a mano, cerrando la sesión.

## Android

Slint no publica su pantalla a Android, así que hace falta un APK con `INSPECT=1`, que la cuenta por un socket local
(`app/src/inspect.rs`). Ese APK es solo para pruebas.

```sh
INSPECT=1 scripts/android.sh x86_64
scripts/ui-tests/android/emulator.sh start
adb -s emulator-5580 install -r target/android/tools-slint_*_x86_64-inspect.apk
python3 scripts/ui-tests/android/smoke.py
python3 scripts/ui-tests/android/share.py      # «Compartir» desde otras apps
python3 scripts/ui-tests/android/media.py hevc.mp4 av1.mp4   # video, audio y texto de imágenes; NET=1 descarga una lista
python3 scripts/ui-tests/android/pdf.py        # ver un PDF que comparte otra app
python3 scripts/ui-tests/android/open.py       # abrir y compartir lo guardado; NET=1 prueba la notificación de una descarga
scripts/ui-tests/android/emulator.sh stop
```

`SERIAL` elige otro dispositivo. Los diálogos del sistema se manejan con `system_tap`, que usa `uiautomator`.

## Enviar entre Linux y Android

`transfer.sh` envía archivos y un texto entre la app de Linux y la del emulador. `CUT=5000000` corta la conexión a la mitad, y
`CLOSE=sender` o `CLOSE=receiver` cierra la app de Linux mientras envía o recibe. La app de Linux corre sin red propia (hace falta `bwrap`), así que no se anuncia en la red de verdad:
`relay.py` la une con el emulador.

`.github/workflows/transfer.yml` pasa las cuatro en GitHub Actions cada lunes en `main`, y a mano con
`gh workflow run transfer.yml --ref RAMA`. No corre en los pull requests: si cambias el envío o la parte de Android, lánzala antes de
entregar. Si falla, el artefacto `transfer-logs` tiene la captura de Linux y los registros de las dos apps.

## Lo que necesita otra red

Buscar dispositivos, anunciarse, despertar equipos y seguir los saltos no se deben probar en una red real.
`scripts/isolated-network.sh` ejecuta `core/tests/isolated_network.rs` en una máquina virtual sin tarjeta de red que crea la suya.

## Windows

En la sesión del usuario, con la app instalada:

```powershell
powershell -ExecutionPolicy Bypass -File smoke.ps1 -Tools tools.json
```

`desktop.ps1` prueba la segunda apertura, la bandeja, el atajo, el portapapeles y el inicio con la sesión. Cambia el portapapeles
y deja los ajustes de la app como recién instalada.

`media.ps1` prueba las herramientas de video, audio y texto de imágenes:

```powershell
powershell -ExecutionPolicy Bypass -File media.ps1 -Clip clip.mp4 -Image sample.png -More C:\videos -Long largo.mp4 -Net
```

Los dos primeros son `core/data/test/clip.mp4` y `core/data/ocr/sample.png`. Los demás se pueden omitir: una carpeta con videos de
otros formatos, uno de una hora o más para cerrar a la mitad, y descargar de una lista, que deja dos MP3 en Descargas.

`mini.ps1` prueba la miniventana (memoria, y procesador durante un minuto) y las filas que abren archivos. Mueve el ratón, cambia el
portapapeles, abre una imagen en su programa y deja los ajustes como recién instalada. La imagen es `core/data/ocr/sample.png`:

```powershell
powershell -ExecutionPolicy Bypass -File mini.ps1 -Image sample.png
```

`panel.ps1` prueba el panel fijo en Windows. Usa el ratón y el teclado, y deja los ajustes como recién instalada:

```powershell
powershell -ExecutionPolicy Bypass -File panel.ps1 -Program target\debug\tools-slint.exe -Shots carpeta
```

`drag.ps1` arrastra archivos con el ratón desde una ventana suya hasta la app y lee en la pantalla qué pasó. No necesita la app
instalada, y con `-Shots carpeta` guarda capturas:

```powershell
powershell -ExecutionPolicy Bypass -File drag.ps1 -Clip clip.mp4 -Image sample.png -Program target\debug\tools-slint.exe
```

Si se lanza como administrador, se vuelve a iniciar sin esos permisos, y la app con ella: con ellos, Windows no deja soltar archivos
desde el Explorador. Lo comprueba en la app antes de empezar. El trabajo `drag` de `.github/workflows/windows.yml` la ejecuta en los
pull requests que cambian el código o esa prueba: la sesión de `windows-latest` tiene escritorio, de 1024 × 768, y deja mover el ratón y arrastrar.

`listener.ps1` prueba «Traducir lo que suena» con el motor real y una grabación en inglés: necesita una salida de sonido, y que no suene nada
más. Lo que falte lo descarga.

`mini-screens.ps1` prueba la miniventana en tres pantallas, a 100, 125 y 150 %: tamaño, arrastrarla de una a otra, abrirla otra vez y
quitar la pantalla donde está. `screens.ps1` agrega dos pantallas virtuales con un driver firmado y lo deja instalado, así que **solo se
lanza como administrador en un equipo que se tira después**, nunca en el de alguien:

```powershell
powershell -ExecutionPolicy Bypass -File mini-screens.ps1 -Program target\debug\tools-slint.exe -Disposable -Shots carpeta
```

No hay un trabajo fijo que la ejecute. Sirve el equipo `windows-latest` de GitHub Actions, con un workflow temporal en la rama que compile
con `cargo build --locked -p tools-slint`, la lance y suba la carpeta de capturas; se borra antes del pull request. La prueba tarda unos
seis minutos, y termina con 1 si algo falla.

`tools.json` sale de `python3 scripts/ui-tests/tools.py`. En una máquina virtual de QEMU con el agente, desde Linux:

```sh
export VM_AGENT=/ruta/agent.sock VM_USER=usuario
cd scripts/ui-tests && python3 tools.py > /tmp/tools.json
python3 windows/guest.py push /tmp/tools.json 'C:\Users\Public\tools.json'
python3 windows/guest.py push windows/driver.ps1 'C:\Users\Public\driver.ps1'
python3 windows/guest.py push windows/smoke.ps1 'C:\Users\Public\smoke.ps1'
python3 windows/guest.py run 'C:\Users\Public\smoke.ps1' '-Tools C:\Users\Public\tools.json'
```
