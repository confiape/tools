# Pruebas de la interfaz en Linux

- **Pruebas en Linux**: una pantalla virtual necesita su propio `XDG_RUNTIME_DIR` además de su propio D-Bus. Si no,
  el portal de archivos de la prueba desmonta el de la sesión del usuario.
