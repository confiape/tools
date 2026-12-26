# Calculadora

- **Un campo donde se escribe la cuenta**, sin teclado de botones: en el PC ya hay uno y en Android sale el del sistema.
- **Fracciones exactas** sobre `num-bigint`, que ya estaba. Con números de coma flotante, `0,1 + 0,2` no da `0,3`. Las raíces que no son exactas llevan unas
  51 cifras, y dos números que solo se distinguen en las últimas son el mismo: `√2 × √2 − 2` da 0. La pantalla dice cuándo un resultado está redondeado.
- **Un punto o una coma solos son el decimal**: `1.234` es 1 con 234 milésimas, y la pantalla lo avisa, porque también podrían ser miles. Con los dos, el último
  es el decimal: `1.234,5` y `1,234.5` son lo mismo. Repetido, separa miles: `1.234.567`. Descartado: seguir el idioma del sistema, porque la misma cuenta daría
  otro resultado en otro equipo. El resultado usa el signo decimal de la cuenta, y nunca separa los miles, para poder pegarlo en otro sitio.
- **`200 + 10%` es 220**, como en las calculadoras de bolsillo y del teléfono. Multiplicando, dividiendo o entre paréntesis, `10%` es 0,1.
- **`2(3)` es un error**, no un producto: `6/2(1+2)` da 1 o 9 según a quién se pregunte.
- **`-2^2` es −4** y `2^3^2` es 2^9, como en matemáticas.
- **Lo que falta al final no es un error**, porque se está escribiendo: `2+` dice qué falta, sin rojo, y los paréntesis sin cerrar se entienden. En la terminal, lo
  que falta sí termina con 1.
- **Límites**: 1000 caracteres y resultados de unas 1200 cifras. El tamaño de una potencia se estima antes de calcularla, así que `9^9^9` falla al momento.
