# Tools Slint

Caja de herramientas para programador, nativa, para Linux, Windows y Android 7 o posterior.
Tiene casi todas las herramientas de la versión en Tauri y otras para archivos, PDF, imágenes, red, video y audio, con mucha menos memoria.
Funciona sin conexión salvo para descargar videos, los componentes de Word y Excel y del traductor, y las herramientas de red, que se conectan solo cuando lo pides. No guarda
lo que escribes: solo recuerda los ajustes, las zonas del reloj mundial y los equipos que enciendes, hasta que los olvides.

- **Datos:** JSON Pretty; conversión entre JSON, YAML, TOML, XML y CSV; JSONPath; validador de YAML; formato de XML y HTML.
- **Texto:** comparador, mayúsculas y estilos, ordenar líneas, slug, y vista previa y tablas de Markdown.
- **Codificación:** Base64, URL, escape para JSON, SQL y shell, texto/hex/binario, entidades HTML, escapes Unicode, y Base32 y Base58.
- **Documentos:** ver un PDF; unir, dividir, extraer, eliminar y girar páginas de PDF; imágenes a PDF y PDF a imágenes; comprimir PDF; ver las hojas de un Excel (`.xlsx` y `.xlsm`), buscar en ellas y guardarlas en CSV; ver un Word (`.docx`) y convertir Word y Excel a PDF, solo en Linux y Windows y con un componente aparte que se descarga al pedirlo.
- **Archivos:** abrir y crear ZIP, TAR.GZ y 7z (también abre TAR.BZ2, TAR.XZ y GZ); cambiar el nombre de muchos archivos, y ver qué ocupa el espacio de una carpeta y enviarlo a la papelera (estas dos, solo en Linux y Windows).
- **Imágenes y video:** comprimir, cambiar de tamaño y convertir (JPEG, PNG, WebP; lee también GIF, BMP, TIFF, ICO y SVG, y HEIC en Android), ver o quitar los metadatos sin tocar los píxeles, leer el texto de una imagen, y descargar un video público o una lista de YouTube y otros sitios, o solo su audio. De tus videos: hacer un GIF, recortarlos y sacar su audio en MP3 o M4A. En Linux y Windows, traducir al español lo que suena en el equipo en inglés, sin conexión y con un componente aparte que se descarga al pedirlo.
- **Web:** códigos HTTP, cURL a código y User-Agent.
- **Red:** enviar archivos y texto entre el PC y el teléfono, IP local y pública, dispositivos de la red, cliente HTTP, consulta DNS, ping y traceroute (este solo en Linux y Windows), probar puertos, encender un equipo (Wake-on-LAN) y calculadora IP/CIDR.
- **DevOps:** Secrets de Kubernetes, `.env` y ConfigMap, `docker run` a Compose y chmod.
- **Conversores y tiempo:** calculadora, bases numéricas, tamaños en bytes, reloj mundial, calendario con los feriados del Perú, cronómetro y temporizador.

Está hecha con Rust y [Slint](https://slint.dev). La arquitectura y los límites están en [PLAN.md](PLAN.md), y las decisiones y mediciones en [docs](docs).

## Desde la terminal

En Linux y Windows, las herramientas de texto, datos y codificación y la calculadora también se usan con `tools`, sin ventana ni escritorio:

```sh
tools list                                      # las que hay
tools json-pretty --help                        # sus opciones y sus valores
cat datos.json | tools json-pretty --sort
tools csv-json ventas.csv > ventas.json
tools text-diff antes.txt despues.txt > cambios.patch
tools url --source "año nuevo"                  # el texto, en una opción
tools calculator --source "(12.5 + 3) * 2^8"
tools base64 --mode archivo foto.png | tools base64 --mode decodificar > copia.png
```

- Lee el archivo que se le dé o la entrada estándar, tal como viene: `echo` agrega un salto de línea, y `--source` no.
- El resultado sale por la salida estándar, y los errores y avisos por la de errores. Termina con 0 si todo va bien, 1 si la herramienta falla y 2 si la orden
  está mal escrita.
- Lo que en la pantalla viene activado se quita con `--no-`: `tools lines --no-dedupe`.
- El `.deb` lo instala en `/usr/bin`. En Windows está en la carpeta de la app, `%LOCALAPPDATA%\Programs\Tools Slint`, y no se agrega solo al `PATH`: hazlo en
  «Editar las variables de entorno de esta cuenta», o escribe la ruta entera.

`tools-slint base64` sigue abriendo la ventana en esa herramienta.

## Desarrollo

Hace falta [rustup](https://rustup.rs), que instala solo la versión de Rust de `rust-toolchain.toml`. En Debian o Ubuntu, además:

```sh
sudo apt install build-essential pkg-config libfontconfig-dev
```

`scripts/setup.sh check` dice qué falta en este equipo para todo lo demás: las pruebas de la interfaz, los paquetes de Windows y Android, el emulador
y las máquinas virtuales. `scripts/setup.sh install` lo instala en Ubuntu, y con `install base` solo lo necesario para compilar y tomar tareas.

En **Windows** es otro script, que instala con `winget`:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\setup.ps1 check
powershell -ExecutionPolicy Bypass -File scripts\setup.ps1 install
```

Los `.sh` se ejecutan ahí en Git Bash. En Windows se compila, se prueba y se hacen sus paquetes; el `.deb`, el APK y las pruebas de la interfaz
de Linux y Android necesitan Linux.

```sh
cargo run -p tools-slint                    # abre la app
cargo run -p tools-slint -- base64          # abre una herramienta directamente
cargo run -p tools-slint -- --hidden        # empieza oculta en la bandeja
cargo run -p tools-cli -- list              # el programa para la terminal
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

La interfaz se prueba con los scripts de [scripts/ui-tests](scripts/ui-tests/README.md).

## Compilar

| Sistema | Orden | Resultado |
|---|---|---|
| Linux | `scripts/linux.sh` | `target/linux/tools-slint_VERSION_amd64.deb` |
| Windows, desde Linux o Windows | `scripts/windows.sh` | `target/windows/tools-slint_VERSION_x64-setup.exe` y `…_x64-portable.zip` |
| Android | `scripts/android.sh arm64` | `target/android/tools-slint_VERSION_arm64.apk` |

- **Linux**: con `pip install cargo-zigbuild ziglang` en el `PATH`, el `.deb` funciona desde glibc 2.35 (Ubuntu 22.04, Debian 12). Sin él, solo en sistemas tan nuevos como este. `Depends` se calcula del programa.
- **Windows** necesita `makensis` y el target `x86_64-pc-windows-msvc`. Desde Linux, también `cargo-xwin` y clang con lld, que toma del NDK de Android si no están en el sistema.
- **Android** necesita Android Studio o un JDK 17 a 21, el SDK con `platforms;android-37.0`, `build-tools` y `ndk;30.0.16248370`, y el target `aarch64-linux-android`. `scripts/android-env.sh` define las variables. El APK sale firmado con la clave de depuración: sirve para instalarlo a mano, no para una tienda. Para el emulador, usa `x86_64` en lugar de `arm64`.
- Los de Linux y Windows, también el portátil, llevan los dos programas: `tools-slint` y `tools`.
- Los tres guardan `target/LICENCIAS.txt` dentro del paquete y se detienen si una biblioteca tiene una licencia que no se puede usar aquí.

En GitHub Actions, un cambio solo compila lo que le afecta (los documentos, nada):

| Workflow | Qué hace | Cuándo |
|---|---|---|
| `ci` | Pruebas, clippy y la prueba `smoke` de la interfaz en Linux | En los pull requests y en `main`. `scripts/ci-changes.py` decide qué trabajos hacen falta |
| `windows` | Suelta archivos en la app de Windows y prueba `tools` | En los pull requests y en `main`, si cambia el código o esa prueba |
| `transfer` | Envía archivos entre Linux y Android | Cada lunes, y a mano en la rama que cambia el envío o Android |
| `packages` | El `.deb`, el `.zip` y el instalador de Windows, y el `.apk`, que se descargan de la página de la ejecución | Al subir un tag `slint-v*`, o a mano con `gh workflow run packages.yml` |

## Tareas

Las tareas son los [issues](https://github.com/confiape/tools/issues). [AGENTS.md](AGENTS.md) explica cómo tomar una y entregarla, para personas y agentes.

## Agregar una herramienta

1. Crea `core/src/tools/<id>.rs` con `pub fn show(ui: &mut Ui)` y sus pruebas. La función se ejecuta otra vez después de cada cambio: lee sus controles, calcula y describe la pantalla. No conoce Slint. Para probarla, `Driver` maneja los controles sin ventana.
2. Agrega su entrada en `core/src/registry.rs`.
3. Si es de texto, datos o codificación, agrégala también en `core/src/terminal/catalog.rs` y sus opciones en `options.txt`, o di en `catalog.rs` por qué no sirve en la terminal.
4. Si recibe algo reconocible, como un JSON o un enlace, agrégala en `core/src/detect.rs` con su prueba.
5. Agrégala a la lista del principio de este archivo.

Los controles que existen están en `core/src/ui.rs`; se dibujan en `app/ui/items.slint`.

## Integración con el sistema

**En Linux y Windows**, con sus opciones en «Ajustes»:

- **Una sola ventana** por usuario. Abrirla otra vez trae al frente la que ya está, con la herramienta que se pida: `tools-slint base64`.
- **Sugerencia del portapapeles.** En la página de inicio propone una herramienta para lo que copiaste. Solo mira el principio del texto cuando esa página está delante, y no lo muestra, ni lo guarda, ni mira lo que un gestor de contraseñas marca como secreto.
- **Atajo global**, Ctrl+Mayús+Espacio: trae la ventana, lista para buscar. Viene apagado, y solo funciona mientras Tools está abierta o en la bandeja. En Wayland el sistema pregunta y decide las teclas, y necesita que esté instalado `tools-slint.desktop` (lo hace el `.deb`).
- **Seguir en la bandeja al cerrar** e **Iniciar con el sistema** vienen apagados también. Si el escritorio no tiene bandeja, o desaparece, la ventana se muestra: nunca queda abierta sin que se vea.

- **Miniventana de estado**: una ventana pequeña y sin bordes con las IP, el procesador, la memoria, el disco y la velocidad de internet. Se activa en «Ajustes» o en el menú de la bandeja, y viene apagada. Se arrastra a donde quieras y recuerda su sitio. Con «Iniciar con el sistema» aparece sola, sin la ventana principal.
  - La IP pública se pregunta a ipify.org al abrirla, al cambiar de red y cada media hora. Si se quita en «Ajustes», la miniventana no se conecta a nada por su cuenta. El botón del ojo tapa las IP para compartir la pantalla.
  - La velocidad de internet se mide solo al pulsar su botón: descarga durante unos 5 segundos, hasta 90 MB, de speed.cloudflare.com, y no guarda nada. Otra pulsación la detiene.
  - En Wayland funciona a través de XWayland, porque Wayland no deja elegir el sitio ni quedarse encima. Sin XWayland es una ventana normal, y «Ajustes» lo avisa.
- **Panel fijo**: la ventana se queda pegada al lado derecho o izquierdo de la pantalla, de arriba abajo, y las demás se acomodan junto a ella. Se activa en «Ajustes» o en el menú de la bandeja, y viene apagado. El ancho se elige en «Ajustes», y arriba tiene los botones para volver a la ventana normal y para cerrar. Con «Iniciar con el sistema» aparece solo.
<<<<<<< /tmp/claude-1000/s/580058810830/scratchpad/o
=======
  - Abajo muestra el estado del equipo, lo mismo que la miniventana, y pregunta igual la IP pública a ipify.org. Se quita, entero o por partes, en «Ajustes».
>>>>>>> /tmp/claude-1000/s/580058810830/scratchpad/t
  - En Linux usa X11, y en Wayland funciona a través de XWayland: al ponerlo o quitarlo, Tools se abre de nuevo. Si el escritorio no le reserva el espacio, «Ajustes» lo avisa.
  - Con varias pantallas va en la principal. En Linux, si ese lado sigue en otra pantalla, va en la que esté en el borde.
- **Soltar archivos** en la ventana funciona en Windows y en Linux con X11, no en Wayland.

En Linux se probó con GNOME, KDE Plasma, Sway y labwc. En los dos últimos, el atajo global y el inicio con el sistema se ponen en la configuración del
escritorio, y «Ajustes» dice cómo. Lo que cada uno no permite está en los [límites conocidos](PLAN.md#3-límites-conocidos).

**En Android**, «Compartir → Tools» desde otra app recibe textos, enlaces y archivos, uno o varios. Un enlace de video abre
«Descargar video» sin empezar la descarga; con lo demás se elige la herramienta en una lista corta. La herramienta que estaba abierta
sigue como estaba al volver atrás. En la página de inicio, «Pegar y detectar» hace lo mismo con el portapapeles.

Qué herramientas sirven para un contenido lo decide `core/src/detect.rs`.

## Herramientas con archivos

La lógica está en `core/src/files/`, y la parte común de sus pantallas en `core/src/tools/file_panel.rs`.

- El trabajo lo hace otro proceso del mismo programa (`tools-slint --worker`), que termina con cada tarea. Un archivo dañado puede tumbar ese proceso, no la ventana, y su memoria se libera al acabar.
- Nunca se reemplaza ni se borra un archivo. Los resultados se escriben en una carpeta oculta `.tools-slint-…` del destino y se mueven al terminar con un nombre libre. Solo dos herramientas tocan los originales, siempre después de confirmar: «Renombrar archivos», que se puede deshacer, y «Espacio en disco», que los envía a la papelera del sistema y nunca los borra.
- Al terminar se puede abrir el resultado o su carpeta y, si son varios, cada archivo pulsando su fila. En Android, también compartirlo o verlo en Descargas. Siempre hay que pulsar: nada se abre solo. Los programas y scripts no se abren desde aquí, solo se muestra su carpeta. Es la misma pieza para todas las herramientas, `core/src/tools/saved.rs`.
- En Android los archivos se leen sin copiarlos ni pedir permisos, y los resultados van a Descargas (Android 10 o posterior; antes, las herramientas de archivos no pueden guardarlos: lo dicen al abrirse y no empiezan el trabajo). Si la app pasa a segundo plano, el sistema puede pausar el trabajo.

## Video, audio y texto de imágenes

La lógica está en `core/src/files/media/` y `core/src/files/ocr/`, y corre en el mismo proceso aparte.

- **Recortar** y **copiar el audio** mueven los datos de un archivo a otro sin volver a codificarlos: tarda segundos y no pierde calidad. Un video solo puede empezar en un fotograma clave, así que el corte se mueve al anterior.
- **Video a GIF** y **MP3** necesitan ver u oír el video, y eso lo hace el sistema: Media Foundation en Windows, MediaCodec en Android y GStreamer en Linux. Los formatos que se pueden abrir son los que ese sistema admita. En Linux, los paquetes `gstreamer1.0-plugins-good` y `gstreamer1.0-libav` suelen venir con el escritorio; si falta alguno, la herramienta lo dice.
- El GIF tiene como mucho 900 imágenes, 1280 píxeles de ancho y 100 MB, y la pantalla calcula antes cuánto pesará.
- **Texto de una imagen** usa dos redes neuronales pequeñas de [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR) que van dentro del programa (1,1 MB). No descarga ni envía nada. Lee el alfabeto latino, y no está hecho para letra a mano. `scripts/ocr-models.py` las vuelve a generar.

## Enviar entre dispositivos

Los dos aparatos deben tener Tools abierto en esta herramienta y estar en la misma red Wi-Fi. El que recibe muestra un código
de seis cifras, que se escribe en el otro, y después acepta o rechaza viendo quién envía, los nombres y los tamaños.

- Nada escucha en la red hasta pulsar «Recibir», y deja de hacerlo al terminar o al salir de la herramienta. Usa TCP 48650, u otro puerto si está ocupado.
- Se encuentran por mDNS. Si la red no lo deja pasar, se escribe la dirección que muestra el que recibe.
- Va cifrado con TLS 1.3, y el código prueba que al otro lado está el aparato correcto (SPAKE2). El código sirve una vez y a los tres errores se deja de recibir. El detalle está en [docs/decisiones/enviar.md](docs/decisiones/enviar.md).
- Los archivos van a Descargas, con un nombre seguro y sin reemplazar ninguno. Hasta 1000 cada vez, de cualquier tamaño que quepa. Si algo falla o se cancela, no queda nada a medias, y no se puede reanudar. Antes de Android 10 solo se reciben textos.
- En Android, un servicio en primer plano mantiene el envío con la app en segundo plano, y una notificación avisa al terminar: al pulsarla se abre el archivo, o la app si son varios. Desde Android 17 el sistema pide permiso para usar la red local.

## Descargar video

La descarga la hace [`telluride-rs`](https://crates.io/crates/telluride-rs) (licencia MIT), que va dentro
de la app: no se instala `yt-dlp` ni `ffmpeg`. Solo la usa `core/src/media/engine/`, detrás del trait `Backend`.

- El video se guarda en MP4 si el sitio lo tiene, y el audio como viene (M4A, o si no Opus). MP3 es la única conversión, y la hace el mismo código que «Extraer audio».
- **Listas**: un enlace de una lista o de un canal muestra hasta 200 videos para elegir. Se descargan de uno en uno en una carpeta de Descargas con el nombre de la lista. Los que fallan se saltan, y se detiene si el sitio pide esperar.
- **Sitios probados** (2026-12-24, 2 a 4 videos públicos de cada uno): funcionan YouTube, Instagram, X, Facebook, TikTok y los clips de Twitch. En TikTok, los videos que el sitio no muestra en este país no se pueden descargar. **Vimeo no**: rechaza a otros programas casi todos sus videos, y los demás suelen tener DRM. La app lo dice, y no anuncia ese sitio.
- No inicia sesión, no usa cookies del usuario y no abre videos privados, con DRM ni con restricción de edad.
- En Android, un servicio en primer plano mantiene la descarga mientras la app está en segundo plano. Guardar en Descargas necesita Android 10 o posterior: antes, la herramienta lo dice y no busca ni descarga.

### Actualizar el motor de descargas

Cuando un sitio cambia, sus videos dejan de abrirse hasta sacar una versión nueva de la app:

1. Cambia la versión exacta de `telluride-rs` en `core/Cargo.toml`. Si la nueva usa otra versión de `rquickjs`, cámbiala también ahí.
2. Comprueba que todo sigue funcionando. Las pruebas marcadas como `ignored` descargan videos libres de YouTube:

   ```sh
   cargo test -p tools-core
   cargo test -p tools-core -- --ignored --nocapture
   MEDIA_LINKS="https://… https://…" cargo test -p tools-core tries_li -- --ignored --nocapture
   ```

   La segunda prueba los enlaces que le des, como videos y como listas: así se sabe qué sitios funcionan.

3. Revisa los clientes que bloquea `core/src/media/engine/network.rs` y compila las tres plataformas.

## Licencias

Slint se usa con su [licencia gratuita](https://slint.dev/terms-and-conditions#royalty-free), que pide
mostrar su atribución: está en «Acerca de». Los avisos de las demás bibliotecas van en `LICENCIAS.txt`.
