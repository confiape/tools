# Compartir y detectar contenido

- **Detección** (`core/src/detect.rs`): mira 64 KB como mucho, y ante la duda no dice nada. No propone nada para las fechas en
  números, porque ninguna herramienta las convierte.
- **Contenido compartido:** solo direcciones `content:`, hasta 1000 archivos, un millón de letras, y 2 MB de un archivo de texto. Un
  archivo sin permiso se explica con un mensaje. No hay permisos nuevos.
- **Herramienta con trabajo:** lo que llega de fuera se abre al lado, y se conservan hasta tres anteriores con «atrás».
