# Android

- **Android**: `MainActivity.kt` solo tiene lo que no se puede hacer desde Rust. El servicio en primer plano existe
  únicamente durante una descarga. La pantalla de inicio del sistema queda hasta el primer dibujo de Slint.
- **Permisos de Android nuevos**: red local (lo pide Android 17 al usarla), estado de la red, multicast mientras se busca, y
  mantener el procesador despierto mientras se envía.
