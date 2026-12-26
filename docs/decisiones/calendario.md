# Calendario

- **Solo para consultar**: sin eventos, notas ni avisos. Guardarlos iría contra la regla de no guardar lo que se escribe, y avisar en Android con la app cerrada
  necesita código propio.
- **Los feriados están en el programa** (`core/src/tools/calendar.rs`), no se piden por internet. Son los del artículo 6 del Decreto Legislativo 713.
- **Cada feriado tiene su primer y su último año.** Los que agregó una ley salen desde la primera vez que se celebraron: 6 de agosto (Ley 31530) y 9 de diciembre
  (Ley 31381) en 2022, 23 de julio (Ley 31822) en 2023, y 7 de junio (Ley 31788, publicada el 15 de junio de 2023) en 2024.
- **Si una ley los traslada**, se le pone el último año al de antes y se agrega otro, para que los años pasados no cambien. En diciembre de 2026 el Gobierno propuso
  pasar siete al lunes siguiente; no estaba aprobado, y no se aplica.
- **Antes de 1992 no se muestran feriados**, y la pantalla lo dice: el Decreto Legislativo 713 es de noviembre de 1991.
- **Quedan fuera los días no laborables** que el Gobierno decreta cada año y los feriados regionales. La pantalla también lo dice.
- **Un control propio** (`Month`) y no la tabla, que solo colorea filas enteras o el texto. Hoy lleva un marco y el feriado una raya debajo del número, para no
  depender del color.
