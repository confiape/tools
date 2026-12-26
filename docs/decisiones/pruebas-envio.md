# Prueba de «Enviar entre dispositivos» en GitHub Actions

- **Imagen `android-37.2;google_atd`**, la de Google para pruebas automáticas. Tiene que ser Android 17, el primero que pide permiso para
  usar la red local. Con las demás imágenes de Android 17 (`google_apis` y `google_apis_playstore_ps16k`), el emulador 37.3.10 sin tarjeta
  gráfica se rompe: `surfaceflinger` aborta cada pocos segundos (`hasReadColorBufferDma`) y cierra la app. El emulador 37.4.5 hace lo mismo,
  y el 36.6.11 no llega a arrancar en GitHub Actions. Android 16 funciona, pero no pide ese permiso.
- Lo que se pierde: páginas de memoria de 16 KB, y las capturas de Android, porque `screencap` aborta igual. La pantalla se lee como texto.
- **No es obligatoria para unir**: solo corre cuando cambia algo del envío, y un trabajo obligatorio que no corre bloquea el pull request.
