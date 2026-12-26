# Abrir lo que se guarda

- `core/src/tools/saved.rs` es la única pieza: botones para un archivo, filas para varios, y el error. En Android se guarda la dirección
  de MediaStore, y otra app recibe permiso para leer solo ese archivo.
- Los programas se reconocen por su extensión (`files::names::is_program`), y no se abren en ningún sistema.
- El permiso de notificaciones de Android se pide una vez, al empezar la primera descarga o envío. Sin él todo funciona igual.
