# Android

- **Android**: `MainActivity.kt` solo tiene lo que no se puede hacer desde Rust. El servicio en primer plano existe
  únicamente durante una descarga. La pantalla de inicio del sistema queda hasta el primer dibujo de Slint.
- **Permisos de Android nuevos**: red local (lo pide Android 17 al usarla), estado de la red, multicast mientras se busca, y
  mantener el procesador despierto mientras se envía.
- **La versión mínima es Android 7 (API 24).** La documentación de Slint pide Android 8, pero la app funciona en un emulador con Android 7.0:
  abre todas las herramientas, y se puede copiar y pegar, elegir archivos, leer el texto de una imagen y guardar un texto con el selector del
  sistema. Subir a la 8 (API 26) se descartó porque apenas quita código: lo que cambia de verdad es Android 10, donde se puede guardar en Descargas.
- **En Android 7, `ClipboardManager` solo se puede crear en un hilo con `Looper`**, y Rust copia desde otro. Por eso `MainActivity` lo pide al
  empezar: el sistema lo conserva para esa actividad.
- **Antes de Android 10, las herramientas avisan al abrirse y no empiezan lo que no podrán guardar** (`Env::can_save`). El aviso sale de
  `Output::update` y el freno está en `Output::start`, así que una herramienta de archivos nueva los tiene sin hacer nada. No se ocultan
  esas herramientas: ver los metadatos o el contenido de un comprimido, enviar y recibir un texto sí funcionan. «Descargar video» tampoco
  busca, porque la búsqueda tarda y solo sirve para descargar. Al recibir archivos, se rechazan antes de preguntar y el otro dispositivo lo sabe.
  Ahí el aviso desaparece al enviar: en una pantalla de 1920 px de alto dejaba fuera de la vista el «Enviado» o el error.
  Se descartaron pedir el permiso de almacenamiento, que solo serviría para esas versiones, y elegir el lugar con el selector del sistema:
  es un archivo cada vez, y muchos resultados son varios. Cualquiera de las dos se puede agregar después.
