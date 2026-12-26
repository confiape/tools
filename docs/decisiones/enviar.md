# Seguridad de «Enviar entre dispositivos»

- El canal es TLS 1.3 con una clave nueva en cada conexión, sin certificados. Eso solo no dice quién está al otro lado: lo hace
  **SPAKE2**, con el código de seis cifras unido a un valor propio de esa sesión de TLS (*exporter*). Es la misma
  construcción que usa la depuración inalámbrica de Android. Quien se ponga en medio tiene dos sesiones distintas, y no pasa.
- Quien escucha no puede probar códigos después. Quien se conecta puede probar uno por conexión, y a los tres errores se
  deja de recibir: 3 posibilidades entre un millón.
- El que envía demuestra el código primero. Antes de eso solo se leen mensajes de 64 bytes durante 12 s, y nada llega al usuario.
- Los nombres recibidos no se creen: se limpian, no pueden tener rutas ni reemplazar un archivo. Cada archivo lleva su SHA-256 y
  se guarda en Descargas al terminar y comprobarse. Solo se conecta con direcciones de la red local.
- **Riesgo aceptado:** `spake2`, de RustCrypto, avisa de que no ha tenido una auditoría independiente.
