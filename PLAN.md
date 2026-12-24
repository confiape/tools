# Plan: Tools Slint

Versión nativa de [Tools](../tools-tauri) en Rust y [Slint](https://slint.dev), con sus 34
herramientas, otras 9 para archivos, PDF e imágenes, 8 de red y 4 para video, audio y el texto de una imagen, para Linux, Windows y Android. El motivo es gastar menos memoria.

## 1. Arquitectura

```
core/      lógica de cada herramienta y descripción de su pantalla. Sin Slint. Aquí están las pruebas.
app/       ventana, navegación y controles (app/ui/*.slint), y lo propio de cada sistema (app/src/platform).
android/   proyecto Gradle mínimo: actividad, servicio de descargas y MediaStore, en Kotlin.
packaging/ instalador de Windows y paquete .deb.
scripts/   compilar para cada sistema.
```

- **Una herramienta es una función** `show(&mut Ui)` que se ejecuta otra vez después de cada evento: lee
  sus controles, calcula y describe la pantalla. No conoce Slint, así que las pruebas la manejan sin ventana.
- **Cada herramienta abierta tiene su propio hilo**, que termina al cerrarla. Un texto largo no congela la
  ventana, y la memoria no crece con el número de herramientas.
- `app/src/screen.rs` compara la pantalla nueva con la anterior y cambia solo lo distinto en los modelos de
  Slint. Así los campos conservan el foco y el cursor.
- **Los archivos se procesan en otro proceso** del mismo programa (`core/src/files/worker.rs`). El programa se compila con
  `panic = "abort"`, y un archivo dañado también puede agotar la memoria o no acabar nunca: nada de eso se puede atrapar
  dentro de la ventana. Cancelar es detener el proceso. Tiene un límite de memoria (3 GB, y 1 GB en Android), se detiene
  si pasa 3 minutos sin decir nada, y borra lo que tenía a medias si la ventana desaparece. En Android lo inicia
  `android/launcher.c`, porque el sistema solo deja ejecutar programas que vienen en el APK.
- **La red** está en `core/src/net/`. Cada operación es una tarea en otro hilo que se detiene al cancelar o al cerrar la herramienta.
- Lo único que se guarda es el tema, las zonas del reloj mundial y los equipos que se han encendido, en un archivo de texto.

## 2. Dibujado elegido

Medido en Linux con la misma ventana de 1100x740 (pantalla virtual, sin GPU), recién abierta:

| Opción de Slint | Memoria privada | Con JSON Pretty | Arranque |
|---|---|---|---|
| **software** (elegida) | 16,6 MB | 17,1 MB | 0,7 s |
| skia por software | 18,3 MB | 20,9 MB | 0,2 s |
| femtovg (OpenGL) | 82,9 MB | 85,6 MB | 0,4 s |
| skia OpenGL | 84,2 MB | 99,3 MB | 1,0 s |

El texto se ve igual en las cuatro. `software` no usa la GPU ni carga sus bibliotecas, y redibuja solo lo que
cambia. En Android, Slint solo ofrece Skia.

## 3. Decisiones

- **Textos largos.** El campo de texto de Slint vuelve a colocar todas las letras con cada cambio: con 1 MB tarda
  de 0,5 a 1,2 s por tecla y pasa de 200 MB. Por eso un resultado de más de 60 KB, o una entrada de más de 150 KB
  (50 KB en Android), se muestra como una lista de líneas que solo crea las visibles. Se copia y se procesa completo.
  Una entrada larga tiene un botón «Editar» para usar el campo normal de todas formas.
- **SQL y tipos a partir de JSON** ejecutan `sql-formatter` y `quicktype-core` en QuickJS, que ya venía con el motor
  de video. Se cargan al abrir la herramienta y se liberan al cerrarla. Todo lo demás es Rust.
- **Soltar archivos** en la ventana funciona en Windows y en Linux con X11. La biblioteca de ventanas (winit 0.30)
  no lo ofrece en Wayland, así que ahí el texto no lo promete.
- **Android**: `MainActivity.kt` solo tiene lo que no se puede hacer desde Rust. El servicio en primer plano existe
  únicamente durante una descarga. La pantalla de inicio del sistema queda hasta el primer dibujo de Slint.
- **PDF.** Se leen con `hayro-syntax` y se escriben con código propio, que copia los objetos sin volver a comprimirlos.
  Los PDF con cualquier protección se rechazan, también los que se abren sin contraseña pero limitan la copia.
- **PDF a imágenes** usa `hayro`, en Rust. Comparado con Poppler en PDF de cairo, LaTeX, Chrome, Ghostscript y matplotlib, y con
  escaneos, JPEG 2000 y fuentes sin incrustar: solo cambia el suavizado de los bordes.
- **Comprimir PDF** reduce las fotos y comprime lo que no lo estaba. No toca el texto ni los dibujos, rechaza los PDF
  firmados y no crea nada si ahorra menos del 3 %.
- **Archivos comprimidos.** Siempre se extrae en una carpeta nueva. No se extraen enlaces, archivos especiales ni rutas que
  salen de la carpeta. Se detiene si pasa de 1 GB con una razón mayor de 250, de 100 000 elementos o si quedarían menos
  de 300 MB libres. RAR y ZST no se admiten.
- **Metadatos.** Se copian los bloques del archivo menos los de metadatos, así que los píxeles son los mismos. Queda el
  perfil de color y, si la foto está girada, un EXIF nuevo que solo tiene la orientación.
- **Renombrar no está en Android**: el selector del sistema da acceso a cada archivo, no a su carpeta, así que no se
  pueden comprobar los conflictos ni deshacer con seguridad.
- **Menú.** Las categorías empiezan cerradas y se abre una cada vez, en el menú y en la página inicial. La búsqueda ignora
  lo que está cerrado. «Web y red» se separó, y las de imágenes y la de video están juntas: 9 categorías.
- **Cliente HTTP.** Usa el mismo HTTP y TLS que la descarga de video. Guarda en memoria hasta 10 MB de la respuesta. No verificar el
  certificado es una opción que dice lo que hace y se olvida al cerrar la herramienta.
- **Mi IP** pregunta a ipify.org solo al pulsar el botón, y la pantalla lo dice antes.
- **Ping** usa el socket ICMP sin privilegios de Linux y Android, y la API ICMP de Windows. Si el sistema no lo permite, el
  comando `ping`. **Traceroute no está en Android**: no hay forma fiable de leer las respuestas de cada salto.
- **Dispositivos de la red**: mDNS y un ping por dirección. Quien no responde al ping recibe un intento de conexión en los
  puertos 80 y 445. Son pocas a la vez, solo en redes privadas y como mucho 254 direcciones. Android no deja leer la dirección MAC de los demás.
- **Permisos de Android nuevos**: red local (lo pide Android 17 al usarla), estado de la red, multicast mientras se busca, y
  mantener el procesador despierto mientras se envía.
- **Pruebas en Linux**: una pantalla virtual necesita su propio `XDG_RUNTIME_DIR` además de su propio D-Bus. Si no,
  el portal de archivos de la prueba desmonta el de la sesión del usuario.

### Seguridad de «Enviar entre dispositivos»

- El canal es TLS 1.3 con una clave nueva en cada conexión, sin certificados. Eso solo no dice quién está al otro lado: lo hace
  **SPAKE2**, con el código de seis cifras unido a un valor propio de esa sesión de TLS (*exporter*). Es la misma
  construcción que usa la depuración inalámbrica de Android. Quien se ponga en medio tiene dos sesiones distintas, y no pasa.
- Quien escucha no puede probar códigos después. Quien se conecta puede probar uno por conexión, y a los tres errores se
  deja de recibir: 3 posibilidades entre un millón.
- El que envía demuestra el código primero. Antes de eso solo se leen mensajes de 64 bytes durante 12 s, y nada llega al usuario.
- Los nombres recibidos no se creen: se limpian, no pueden tener rutas ni reemplazar un archivo. Cada archivo lleva su SHA-256 y
  se guarda en Descargas al terminar y comprobarse. Solo se conecta con direcciones de la red local.
- **Riesgo aceptado:** `spake2`, de RustCrypto, avisa de que no ha tenido una auditoría independiente.

### Integración con el escritorio y «Compartir»

- **Sin bibliotecas nuevas.** La bandeja (StatusNotifierItem y su menú), el portal y la ventana única usan `zbus`, y lo de X11 y
  Wayland `x11rb` y `wayland-client`, que ya venían con Slint. El `SystemTray` de Slint no avisa si no hay bandeja.
- **Ventana única.** En Linux, un nombre en el bus de la sesión con la interfaz `org.freedesktop.Application`. En Windows, un
  `mutex` con el identificador del usuario y un mensaje a una ventana oculta. Sin puertos ni archivos que otro usuario pueda tocar.
  Si la que está abierta no responde en unos segundos, la nueva se abre igual.
- **Bandeja.** GNOME la quita con la pantalla bloqueada. Al perderla se esperan 10 s, y mientras dure el bloqueo, antes de mostrar
  la ventana. Al iniciar con el sistema se la espera 30 s.
- **Oculta**, la ventana se destruye de verdad, así que no dibuja ni guarda su imagen. Los trabajos siguen, y una alarma o
  una petición de envío la muestra.
- **El atajo global** viene apagado en todos los escritorios: quitarle una combinación de teclas a los demás programas lo decide el usuario.
- **Portapapeles.** GNOME da el portapapeles a un solo receptor por programa, y ya lo usa la biblioteca de la ventana para pegar:
  uno propio dejaba sin pegar a toda la app. Por eso en Wayland se mira por el puente de X11, en otra conexión, con límite de 64 KB
  y de 2 s. Sin ese puente no hay sugerencia. Queda en memoria solo un resumen numérico, para no repetir la que se descartó.
- **Detección** (`core/src/detect.rs`): mira 64 KB como mucho, y ante la duda no dice nada. No propone nada para las fechas en
  números, porque ninguna herramienta las convierte.
- **Contenido compartido:** solo direcciones `content:`, hasta 1000 archivos, un millón de letras, y 2 MB de un archivo de texto. Un
  archivo sin permiso se explica con un mensaje. No hay permisos nuevos.
- **Herramienta con trabajo:** lo que llega de fuera se abre al lado, y se conservan hasta tres anteriores con «atrás».

### Miniventana de estado

- **En el mismo proceso.** Un proceso aparte costaba 8,4 MB más. En Windows es una ventana normal de Slint sin marco.
- **En Linux es una ventana propia de X11** (`app/src/platform/desktop/linux/floating.rs`) que dibuja el `SoftwareRenderer` de Slint,
  aunque la principal sea de Wayland: un programa de Wayland no puede elegir su sitio ni quedarse encima. Sin servidor X se usa una ventana normal.
- **Lecturas directas** de `/proc`, `/sys` y Win32, sin bibliotecas nuevas (`core/src/status/`). Procesador, memoria y red cada 2 s; las IP
  privadas cada 10 s; disco, batería y tiempo encendido cada minuto. Con la ventana cerrada no se mide nada.
- **IP pública:** al abrir, al cambiar de red y cada 30 min, nunca dos veces en un minuto. Si falla, espera 1, 5, 15 y 30 min.
- **Sitio:** se guarda la distancia a la esquina más cercana de su pantalla, así que sirve aunque cambie la resolución. Si esa pantalla
  ya no está, va a la primera.
- Cerrarla la apaga en «Ajustes». Si era lo último a la vista y no hay bandeja, la app termina.

### Abrir lo que se guarda

- `core/src/tools/saved.rs` es la única pieza: botones para un archivo, filas para varios, y el error. En Android se guarda la dirección
  de MediaStore, y otra app recibe permiso para leer solo ese archivo.
- Los programas se reconocen por su extensión (`files::names::is_program`), y no se abren en ningún sistema.
- El permiso de notificaciones de Android se pide una vez, al empezar la primera descarga o envío. Sin él todo funciona igual.

### Video, audio y texto de imágenes

Lo que se comparó, con lo que suma a los paquetes:

| Para | Elegido | Descartado |
|---|---|---|
| Abrir videos y audios | lo del sistema: GStreamer, Media Foundation, MediaCodec (0 MB) | `ffmpeg` (173 MB el programa completo, LGPL o GPL, y patentes); decodificadores propios |
| Recortar, copiar el audio | el lector y escritor de MP4, MKV y WebM de `telluride-rs`, que ya venía | Media3 Transformer, solo en Android |
| MP3 | `rusty_mp3`, en Rust, Apache-2.0 | LAME (LGPL) y `shine-rs` (LGPL-2.0) |
| GIF | `gif` y `color_quant`, MIT o Apache-2.0 | `gifski` (AGPL) |
| Texto de una imagen | PP-OCRv6 tiny con `rten`: 1,1 MB de redes, igual en los tres sistemas | ML Kit con Play Services (0,3 MB, pero depende de ellos y envía datos de uso) o dentro del APK (4 MB); Tesseract (12 MB con dos idiomas); Windows.Media.Ocr (solo los idiomas instalados) |

- **Sin descargas opcionales:** todo cabe en el programa, así que no hay nada que bajar, comprobar ni borrar en Ajustes.
- **GStreamer se carga solo si está instalado**, al usar una de estas herramientas. No va en el paquete, que lo sugiere.
- **En Android** los decodificadores solo responden a la app, así que esa parte corre en su proceso y no en el otro. Es el sistema quien lee
  el archivo, en su propio servicio aislado.
- **Recorte exacto: no está.** Hay que volver a codificar el video, y no hay un codificador de H.264 en los tres sistemas sin sumar una biblioteca
  con patentes. El corte empieza en el fotograma clave anterior y la pantalla lo dice; el final sí es exacto.
- **MP3 a 192 kbps** en las descargas: es más de lo que dan los sitios. En «Extraer audio» se elige.
- **Los modelos de lectura** están modificados: de sus 6906 letras quedan las 359 latinas y signos, y los pesos van en 8 bits. De 6,2 MB quedan
  1,1. Con doce imágenes de texto conocido (tildes, ñ, código, fondo oscuro, giradas 3 grados) acierta el 99,4 % de las letras;
  Tesseract 5, el 97,0 %. Falla más en el código: confunde «l», «1» e «I», y algún espacio.
- **Identidad ante los sitios.** `telluride-rs` se presenta como el robot de Facebook en TikTok y Facebook. Se cambia por el nombre de esta app, y responden igual.
- **Listas:** hasta 200 videos, que en YouTube son dos peticiones. Uno a la vez, con un segundo entre ellos. Se detiene si el sitio pide una comprobación
  o esperar, si no hay espacio, o tras tres fallos seguidos. Las mezclas de YouTube no tienen fin y no cuentan como lista.

## 4. Mediciones

Versión 0.1.0, el mismo día, en la misma máquina y con el mismo método que la versión de Tauri. En reposo, en la
pantalla inicial; la memoria de Tauri incluye los procesos de su WebView.

| | Tools Slint | Tools (Tauri) |
|---|---|---|
| Linux: memoria privada / PSS | 16,6 / 18,5 MB | 98,6 / 163 MB |
| Linux: hasta ver la ventana dibujada | 0,39 s | 1,76 s |
| Linux: `.deb` / programa | 8,4 / 24,1 MB | 5,0 / 10,3 MB |
| Android (emulador): memoria privada / PSS | 35 / 43 MB | 114 / 167 MB |
| Android (emulador): hasta ver la pantalla inicial | 2,1 s | 2,7 s |
| Android: APK arm64 | 11,1 MB | 12,6 MB |
| Windows: instalador / programa | 7,4 / 18,8 MB | 3,6 MB / – |
| Procesador en reposo, 10 s | 0 | 0 a 0,02 s |

- Linux: pantalla virtual sin GPU, tres arranques; el primero de Slint, sin nada en caché, tardó 0,59 s.
- Android: el emulador dibuja sin GPU, y ahí se va casi todo el arranque (1,2 de 1,6 s esperando a OpenGL). Medido
  sobre una grabación de la pantalla, porque `am start -W` da por dibujada la ventana vacía de Tauri (0,6 s).
- Los instaladores de escritorio son más grandes porque llevan dentro lo que Tauri toma del WebView del sistema.
- Con 1 MB de JSON abierto en Linux: 0,6 a 1,0 s al pegar, y de 80 a 120 MB.

Con las 9 herramientas de archivos, PDF e imágenes (la tabla de arriba es de antes):

| | Antes | Ahora |
|---|---|---|
| Linux: `.deb` / programa | 8,4 / 24,1 MB | 10,7 / 32,7 MB |
| Windows: instalador / ZIP portátil / programa | 7,4 / – / 18,8 MB | 9,8 / 12,7 / 26,8 MB |
| Android: APK arm64 | 11,1 MB | 14,1 MB |
| Linux: memoria privada / PSS en reposo | 16,6 / 18,5 MB | 19,5 / 21,4 MB |

- Convertir fotos de 12 MP a PNG en Linux: la ventana usa 16 MB y el otro proceso hasta 185 MB, que se liberan al
  terminar. Con la herramienta ya cerrada quedan 21,2 MB. Una foto de 12 MP tarda 2,3 s.
- `hayro` (PDF a imágenes) suma 3,5 MB al programa y 1,3 MB comprimido, medido con y sin él. Límite propuesto: 1,5 MB.

Con las 8 herramientas de red y el menú nuevo:

| | Antes | Ahora |
|---|---|---|
| Linux: `.deb` / programa | 10,7 / 32,7 MB | 11,0 / 33,6 MB |
| Windows: instalador / ZIP portátil / programa | 9,8 / 12,7 / 26,8 MB | 10,1 / 13,1 / 27,7 MB |
| Android: APK arm64 | 14,1 MB | 14,5 MB |
| Linux: memoria privada / PSS en reposo | 19,5 / 21,4 MB | 18,6 / 20,5 MB |

- «Enviar entre dispositivos» abierta: 20,2 MB privados. Después de abrir las 51 herramientas, 28,3 MB.
- Un archivo de 540 MB entre Linux y el emulador va por disco: durante el envío la app usa 23 MB privados en Linux y 47 MB (PSS) en Android.

Con «Compartir», el portapapeles, la bandeja, el atajo y los ajustes:

| | Antes | Ahora |
|---|---|---|
| Linux: `.deb` / programa | 11,0 / 33,6 MB | 11,2 / 34,4 MB |
| Windows: instalador / ZIP portátil | 10,1 / 13,1 MB | 10,2 / 13,3 MB |
| Android: APK arm64 | 14,5 MB | 14,6 MB |
| Linux (X11): memoria privada / PSS en reposo | 18,6 / 20,5 MB | 19,3 / 21,2 MB |
| Linux (X11): la misma, con bandeja y oculta | – | 19,9 / 20,2 MB |

- En GNOME con Wayland, al ocultarla baja de 18,3 / 22,5 a 17,2 / 17,8 MB. Oculta gasta 0 de procesador.

Con las herramientas de video, audio y texto de imágenes (la memoria de las dos versiones, medida en la misma sesión):

| | Antes | Ahora |
|---|---|---|
| Linux: `.deb` / programa | 11,2 / 34,4 MB | 12,7 / 37,2 MB |
| Windows: instalador / ZIP portátil | 10,2 / 13,3 MB | 11,7 / 14,9 MB |
| Android: APK arm64 | 14,6 MB | 16,2 MB |
| Linux (X11): memoria privada / PSS en reposo | 19,6 / 21,6 MB | 20,1 / 22,1 MB |
| Linux (X11): oculta en la bandeja | 19,7 / 20,1 MB | 20,5 / 20,9 MB |

- Lo que suma es código del programa: los datos propios siguen en 5,2 MB. Oculta gasta 0 de procesador.
- Un GIF de 20 s a 1280 píxeles y 25 por segundo: 30 s y 159 MB en el otro proceso. Un video de 2 horas a MP3: 28 s.
- Leer una imagen: de 0,2 a 4 s, y de 71 a 410 MB en el otro proceso con una de 4K.

## 5. Límites conocidos

- **Video en Linux** necesita GStreamer con sus paquetes `good` y `libav` para GIF y MP3. Si faltan, la pantalla dice cómo instalarlos. Recortar
  y copiar el audio no los necesitan.
- **Video en Windows:** HEVC y AV1 dependen de las extensiones instaladas de la tienda. Las ediciones N no traen Media Foundation.
- **Recortar** no admite OGG, Opus ni FLAC sueltos, y en un MP3 el corte cae a unos 30 ms de lo pedido.
- **Listas en Android:** con muchas peticiones seguidas YouTube puede pedir una comprobación. La lista se detiene y lo dice.
- Si el sistema mata la app en medio de un trabajo, lo que quedó a medias se borra al volver a abrirla.
- SoundCloud no da el nombre de algunas canciones de una lista: salen como «Sin título», y se guardan con su nombre.
- **Fuera de GNOME** no se probó la integración con otros escritorios de Wayland. Ahí puede faltar la sugerencia del portapapeles,
  si el escritorio no lo comparte con los programas de X11 mientras una ventana de Wayland tiene el teclado.
- **En Android**, un texto compartido lo limita el sistema a alrededor de 1 MB. Los archivos de una app que no da permiso no se abren.
- La cuarta herramienta que se abre desde fuera cierra la más antigua de las que esperaban, con su trabajo.
- **Enviar entre dispositivos** no reanuda lo que se corta, y hace falta que los dos estén en la misma red. Las redes de invitados
  suelen impedir que sus aparatos se vean. Con el firewall de Linux activo hay que permitir el puerto TCP 48650 y mDNS.
- En un teléfono de verdad y entre dos aparatos en una Wi-Fi, la red y el hallazgo por mDNS están sin probar: se probó con el
  emulador, por dirección, y el hallazgo en una red aislada de Linux.

- **La miniventana en Linux** no tiene accesibilidad: lo que muestra está también en «IP local y pública» y en el sistema. Y usa el proceso
  XWayland del escritorio, que GNOME inicia si no lo estaba y ocupa su propia memoria.
- Abrir un archivo de un tipo que nadie reconoce depende del sistema: Android puede ofrecer apps que no lo entienden.
- En una pantalla pequeña, con un resultado largo, los botones para abrir lo guardado quedan debajo de él.
- En Android, Slint no publica la pantalla para TalkBack. En Linux y Windows sí hay accesibilidad.
- El dibujado por software muestra los emojis en un color.
- La documentación de Slint pide Android 8; el APK declara Android 7 (API 24), sin probar.
- La alarma del temporizador en Android necesita la app abierta, igual que en la versión de Tauri.

## Prueba en Windows 11 (VM, 2026-12-23)

- El programa se probó en la VM: abre las 34 herramientas; portapapeles, guardar y abrir archivos, tema, búsqueda, alarma
  audible, video, audio, cancelar y cerrar a media descarga funcionan. No se probó soltar archivos.
- RAM en reposo, medida igual en las dos versiones: 6,3 MB privados (8 MB reservados) frente a 55,9 MB (95,6 MB) de Tauri.
- **Pendiente: Windows Defender bloquea el instalador** al ejecutarlo (`Trojan:Win32/Bearfoos.A!ml`, detección por
  aprendizaje automático, muy probablemente un falso positivo). El programa suelto no se detecta. No se debe distribuir
  el instalador hasta firmarlo o hasta que Microsoft corrija la detección; mientras tanto, usar el ZIP portátil.
- Con el tema oscuro elegido a mano y Windows en claro, la barra de título seguía clara. Corregido después, sin probar
  todavía en la VM.

## Fase 3 en Windows 11 (VM, 2026-12-23)

- Probadas con los diálogos del sistema: las 9 herramientas de archivos e imágenes. Los originales no cambian, un ZIP con
  `../` no escribe fuera de su carpeta, y cancelar o cerrar a mitad no deja procesos ni carpetas temporales.
- Renombrar: deshacer, cambio solo de mayúsculas, conflictos y nombres reservados.
- La barra de título ya sigue el tema de la app.
- Defender no detectó el instalador ni el ZIP de esta versión, y el instalador funcionó. La detección anterior era
  intermitente y sigue sin firmarse, así que puede volver con otra compilación.
- Sin probar en Windows: soltar archivos.

## Fase 4 en Windows 11 (VM, 2026-12-23)

- Abren las 51 herramientas. Probadas: cliente HTTP (también cancelar y HTTPS), DNS, IP local, puertos, ping, traceroute, buscar
  dispositivos y encender un equipo, contra la red interna de la VM.
- Enviar, en los dos sentidos entre Windows y Linux, escribiendo la dirección: archivos de 60 y 120 MB, uno vacío y nombres con
  tildes. Los SHA-256 coinciden, no se reemplaza nada y al terminar ya no se escucha en la red.
- El aviso del firewall sale al empezar a escuchar, también al buscar dispositivos. Si no se acepta, Windows deja una regla que
  bloquea la recepción sin volver a preguntar: la app lo explica en las dos herramientas.
- En reposo: 7,7 MB reservados, y 0 s de procesador en 8 s. Defender no detectó el instalador.
- Sin probar en Windows: soltar archivos, aceptar el aviso del firewall a mano (la regla se cambió por comando) y encontrar el
  otro dispositivo sin escribir su dirección.

## Fase 6 en Windows 11 (VM, 2026-12-24)

- Pasan `desktop.ps1` y `smoke.ps1` (51 herramientas): una sola ventana, atajo desde otro programa, atajo ocupado, bandeja,
  sugerencia del portapapeles e inicio con el sistema.
- Con el ratón: clic en el icono de la bandeja, su menú, que vuelva al reiniciar el Explorador, y elegir en una lista desplegable.
- Tras reiniciar Windows arranca oculta (3,2 MB) y el atajo la muestra. Si se desactiva en el Administrador de tareas, Ajustes
  lo refleja. El desinstalador no deja la entrada de inicio ni los ajustes.
- Memoria reservada: 7,7 MB abierta y 7,2 MB en la bandeja, con 0 ms de procesador en 5 s. Defender no detectó nada.
- Corregido: las filas simples del menú no se podían pulsar por accesibilidad, porque estaban marcadas como seleccionables.

## Fase 5 (Linux y emulador de Android, 2026-12-24)

- Videos de prueba en H.264, HEVC de 8 y 10 bits, AV1 y VP9, girados, sin audio, con velocidad variable, fragmentados, dañados y
  cortados, comprobados con FFmpeg y Pillow: duración, giro, y audio a menos de 15 ms del video tras recortar.
- Cancelar, cambiar de herramienta y cerrar en medio de una conversión, un recorte, una descarga, una lista y un envío entre dispositivos: no queda nada a medias
  ni ningún proceso.
- En Android: H.264, HEVC, AV1 y VP9 a GIF y MP3, texto de una imagen, y un GIF y una lista con la app en segundo plano.

## Fase 5 en Windows 11 (VM, 2026-12-24)

- Pasan `media.ps1` con todas sus opciones, `desktop.ps1` y `smoke.ps1` (55 herramientas). Esta máquina virtual abrió H.264, HEVC,
  AV1, VP9 y videos girados; en otro Windows, HEVC y AV1 pueden necesitar sus extensiones.
- Una lista de YouTube a MP3, y cerrar en medio de otra: no queda nada a medias. Los archivos generados se abrieron en Linux.
- Memoria reservada en reposo: 7,3 a 8,5 MB, frente a 7,2 a 7,4 de la Fase 4 medida a la vez. Defender no detectó nada.
- Corregido: el atajo a veces no traía la ventana delante de otro programa (2 de 12), si las teclas se soltaban antes de que la
  ventana lo pidiera. Con el cambio, 36 de 36.
- Sin probar en Windows: soltar archivos, y un Windows sin las extensiones de HEVC y AV1.

## Miniventana y abrir lo guardado (Linux y emulador de Android, 2026-12-24)

- Linux en X11, memoria privada y proporcional (PSS), en MB. La versión anterior: 20,2 y 22,2 abierta, 18,9 y 19,2 en la bandeja.

  | | Privada | PSS |
  |---|---|---|
  | Abierta, sin miniventana | 20,2 | 22,2 |
  | Oculta en la bandeja | 19,2 | 19,6 |
  | Solo la miniventana, sin IP pública | 20,2 | 20,6 |
  | Solo la miniventana, con todo | 22,5 | 23,0 |
  | Las dos ventanas | 23,0 | 25,0 |

- Procesador con la miniventana durante 60 s: 0,05 % de un núcleo.
- GNOME 50 con Wayland, en una máquina virtual: aparece en su esquina, encima de una ventana maximizada y fuera de la lista de ventanas; se
  arrastra, vuelve a su sitio, sigue la escala de 150 % que el escritorio da a X11, y lo que copia se pega en un programa de Wayland.
- Con `strace`: sin la IP pública, ninguna conexión.
- En el emulador con Android 17: abrir, compartir, ver en Descargas, cada fila de varios archivos, un tipo que ninguna app abre, y la
  notificación de una descarga con la app en segundo plano.
- Sin probar: varias pantallas, KDE y otros escritorios.

## Miniventana y abrir lo guardado en Windows 11 (VM, 2026-12-24)

- Pasan `mini.ps1`, `desktop.ps1`, `media.ps1` (sin `-More`, `-Long` ni `-Net`) y `smoke.ps1` (55 herramientas).
- Memoria reservada: 3,3 MB en la bandeja, 4,1 MB solo con la miniventana y 8,3 MB con las dos. Procesador con la miniventana en
  60 s: 0,03 a 0,05 % de un núcleo.
- Los archivos guardados se abren desde su fila, y de un `.bat` solo se ofrece la carpeta.
- **Pendiente: Defender bloqueó el instalador** (`Trojan:Win32/Bearfoos.B!ml`, detección por aprendizaje automático). El programa,
  revisado aparte desde el ZIP, sale limpio, y con él se hicieron las pruebas. Va cambiando entre versiones, así que lo que lo
  resuelve es firmarlo o informar el falso positivo a Microsoft.
- Sin probar: el instalador de esta versión, escalas de 125 y 150 %, varias pantallas.
