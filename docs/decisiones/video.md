# Video, audio y texto de imágenes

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
