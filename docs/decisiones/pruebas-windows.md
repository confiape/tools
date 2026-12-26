# Pruebas de la interfaz en Windows

- **Varias pantallas en GitHub Actions**: el equipo de `windows-latest` (Windows Server 2025) trae una sola, de Hyper-V. Se agregan dos con
  [Virtual Display Driver](https://github.com/VirtualDrivers/Virtual-Display-Driver), de código abierto (MIT) y firmado por SignPath
  Foundation. Se baja una versión fija y se comprueban su SHA-256 y su firma antes de instalarlo.
- **No se desactiva ninguna comprobación de firmas.** Solo se agrega el editor a los de confianza, lo mismo que hace «Confiar siempre en el
  software de…». La imagen de GitHub ya viene con `testsigning` activado; la prueba no lo cambia, y este driver no es de los firmados para pruebas.
- **Solo en un equipo que se tira después**: `mini-screens.ps1` exige `-Disposable`, porque deja el driver instalado.
- **La escala** se cambia con la misma llamada que usa «Configuración» (`DisplayConfigSetDeviceInfo`, tipo −4, sin documentar). El registro
  obligaría a cerrar la sesión. Windows solo ofrece 150 % si la pantalla es bastante grande: con los 1024 × 768 del inicio no llega.
- **Quitar una pantalla** se prueba de dos maneras: sacándola del escritorio, y desactivando el dispositivo, que para Windows es desenchufarla.
