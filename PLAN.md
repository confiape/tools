# Plan: Tools Slint

Versión nativa de [Tools](../tools-tauri) en Rust y [Slint](https://slint.dev), con casi todas
sus herramientas y otras para archivos, PDF, imágenes, red, video y audio, para Linux, Windows y Android. El motivo es gastar menos memoria.

## 1. Arquitectura

```
core/      lógica de cada herramienta y descripción de su pantalla. Sin Slint. Aquí están las pruebas.
cli/       `tools`, las herramientas de texto, datos y codificación en la terminal. Sin Slint.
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

## 2. Dónde está lo demás

- [docs/decisiones/](docs/decisiones): un archivo por tema, con lo que se eligió, lo que se descartó y por qué.
- [docs/mediciones/](docs/mediciones): memoria, tamaño y velocidad, un archivo por versión.
- [docs/pruebas/](docs/pruebas): lo que se probó a mano en cada sistema hasta la 0.1.0. Lo nuevo va en cada pull request.
- Lo pendiente está en los [issues](https://github.com/confiape/tools/issues).

## 3. Límites conocidos

- **Video en Linux** necesita GStreamer con sus paquetes `good` y `libav` para GIF y MP3. Si faltan, la pantalla dice cómo instalarlos. Recortar
  y copiar el audio no los necesitan.
- **Video en Windows:** HEVC y AV1 dependen de las extensiones instaladas de la tienda. Las ediciones N no traen Media Foundation.
- **Recortar** no admite OGG, Opus ni FLAC sueltos, y en un MP3 el corte cae a unos 30 ms de lo pedido.
- **Listas en Android:** con muchas peticiones seguidas YouTube puede pedir una comprobación. La lista se detiene y lo dice.
- Si el sistema mata la app en medio de un trabajo, lo que quedó a medias se borra al volver a abrirla.
- SoundCloud no da el nombre de algunas canciones de una lista: salen como «Sin título», y se guardan con su nombre.
- **En Sway** no hay atajos globales ni inicio con el sistema: hay que ponerlos en su configuración, y «Ajustes» lo dice. La miniventana
  sale en el centro, solo en su espacio de trabajo, y otra ventana flotante puede taparla. Su barra no muestra el menú del icono: para
  terminar la app, desactiva la bandeja y cierra la ventana.
- **En KDE** con varios escritorios virtuales, la miniventana se queda en el que estaba al abrirla. El lanzador y la barra muestran otro icono:
  el suyo de herramientas, por parecido de nombre.
- **En labwc** pasa lo mismo con el atajo y el inicio, otras ventanas tapan la miniventana, y lo que se copia en ella no llega a los
  programas de Wayland.
- **En KDE, Sway y labwc**, abrir Tools otra vez desde una terminal no trae al frente la ventana que ya estaba a la vista: lo decide el escritorio.
- **Otros escritorios de Wayland**, como COSMIC o Hyprland, están sin probar. Si no dejan mirar el portapapeles, falta la sugerencia.
- **En Android**, un texto compartido lo limita el sistema a alrededor de 1 MB. Los archivos de una app que no da permiso no se abren.
- La cuarta herramienta que se abre desde fuera cierra la más antigua de las que esperaban, con su trabajo.
- **Enviar entre dispositivos** no reanuda lo que se corta, y hace falta que los dos estén en la misma red. Las redes de invitados
  suelen impedir que sus aparatos se vean. Con el firewall de Linux activo hay que permitir el puerto TCP 48650 y mDNS.
- En un teléfono de verdad y entre dos aparatos en una Wi-Fi, la red y el hallazgo por mDNS están sin probar: se probó con el
  emulador, por dirección, y el hallazgo en una red aislada de Linux.

- **El panel fijo** en Wayland pasa por XWayland, y al ponerlo o quitarlo la app se reinicia y pierde lo escrito. Está sin probar en KDE, Sway y otros: donde
  no reserven su espacio, «Ajustes» lo dice. Con varias pantallas no se elige en cuál va.
- **La miniventana en Linux** no tiene accesibilidad: lo que muestra está también en «IP local y pública» y en el sistema. Y usa el proceso
  XWayland del escritorio, que GNOME inicia si no lo estaba y ocupa su propia memoria.
- Abrir un archivo de un tipo que nadie reconoce depende del sistema: Android puede ofrecer apps que no lo entienden.
- En una pantalla pequeña, con un resultado largo, los botones para abrir lo guardado quedan debajo de él.
- En Android, Slint no publica la pantalla para TalkBack. En Linux y Windows sí hay accesibilidad.
- El dibujado por software muestra los emojis en un color.
- **Android 7 a 9:** guardar en Descargas necesita Android 10, así que las herramientas de archivos, recibir de otro dispositivo y
  descargar video no pueden guardar sus resultados. Android 7 se probó solo en un emulador x86_64.
- La alarma del temporizador en Android necesita la app abierta, igual que en la versión de Tauri.
