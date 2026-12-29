# Traducir lo que suena

- **El motor es un programa aparte**, en `listener/`, fuera del workspace. Necesita C++ y Vulkan para compilarse y ocupa mucho para algo que
  no todos usarán. Se descarga al pedirlo, con la dirección, el tamaño y el SHA-256 fijos en `core/src/listen/parts.rs`, como `office2pdf`.
  Además, un fallo suyo no cierra la ventana, y al detenerlo devuelve toda su memoria.
- **No sabe usar la red.** Los modelos los descarga Tools. Habla por su salida, con un objeto JSON en cada línea.
- **Termina cuando se cierra su entrada**, así que no sigue escuchando si Tools se cierra, también a la fuerza.
- **Si falla, no deja un volcado de su memoria**: podría tener lo que alguien dijo. Además, en Ubuntu tardaba 35 s, y mientras la app seguía
  diciendo que escuchaba.
- **whisper.cpp con Vulkan** para pasar la voz a texto: sirve con NVIDIA, AMD e Intel. CUDA solo sirve con NVIDIA y pide varios GB. Solo se
  usan las tarjetas dedicadas, porque las integradas tardan más que el procesador.
- **Dos modelos de voz**: el grande con tarjeta gráfica y el pequeño con el procesador. Solo se descarga el que hace falta, y por eso primero
  va el programa, que es el que sabe si hay tarjeta.
- **Opus-MT con CTranslate2, en el procesador**, para traducir: tarda poco y deja la tarjeta libre. Su licencia, CC-BY 4.0, pide nombrar a sus
  autores, y la pantalla lo hace.
- **Se corta en frases** con Silero VAD: una pausa de 0,9 s, 0,35 s si ya van 7 s, o a los 14 s. Traducir cada palabra suelta sale mal.
- **No se guarda nada**: puede oír llamadas. El historial está en la memoria hasta salir de la herramienta, y se guarda con su botón. El
  programa original guardaba siempre.
- **Lo más nuevo va arriba**, para leer sin mover la página. Se ven 200 frases; al copiar y guardar van todas.
- **Los modelos se descargan por partes de 16 MB**, y lo descargado se conserva al cancelar: con una red lenta tardan mucho.
- **En Windows se oye con WASAPI**, en modo «loopback»: toma la mezcla de la salida, sin un controlador ni permisos. Cada segundo mira si el
  usuario eligió otra salida, y pasa a esa. Si no suena nada no llega sonido, y las frases se cierran por el tiempo.
- **Vulkan se carga a mano** si el sistema lo tiene, para que el motor también arranque sin él. En Windows lleva dentro la biblioteca de C.
- **Fuera**: Android, donde cada app decide si se la puede oír, y WSL, que no oye lo que suena en Windows.

## Publicar otra versión del motor

1. Cambia la versión en `listener/Cargo.toml` y pasa `scripts/listener.sh test` y `scripts/listener.sh`, en Linux y en Windows. El script dice qué necesita en cada uno.
2. Publica los `.tar.gz` de `target/listener/` en GitHub con la etiqueta `listener-vVERSIÓN`. No reemplaces los de una versión publicada: las
   apps que ya existen comprueban su suma.
3. Cambia a la vez `VERSION`, la dirección, los dos tamaños y la suma en `core/src/listen/parts.rs`, y pasa
   `scripts/ui-tests/linux/listener.py` y `scripts/ui-tests/windows/listener.ps1`.
