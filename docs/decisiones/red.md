# Herramientas de red

- **Cliente HTTP.** Usa el mismo HTTP y TLS que la descarga de video. Guarda en memoria hasta 10 MB de la respuesta. No verificar el
  certificado es una opción que dice lo que hace y se olvida al cerrar la herramienta.
- **Mi IP** pregunta a ipify.org solo al pulsar el botón, y la pantalla lo dice antes.
- **Ping** usa el socket ICMP sin privilegios de Linux y Android, y la API ICMP de Windows. Si el sistema no lo permite, el
  comando `ping`. **Traceroute no está en Android**: no hay forma fiable de leer las respuestas de cada salto.
- **Dispositivos de la red**: mDNS y un ping por dirección. Quien no responde al ping recibe un intento de conexión en los
  puertos 80 y 445. Son pocas a la vez, solo en redes privadas y como mucho 254 direcciones. Android no deja leer la dirección MAC de los demás.
