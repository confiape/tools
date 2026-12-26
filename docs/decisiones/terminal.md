# Usar las herramientas desde la terminal

- **Un programa aparte, `tools`**, en `cli/`. No depende de Slint, así que funciona sin escritorio, y en Windows es un programa de consola.
  Descartado: que `tools-slint` hiciera las dos cosas. En Windows un programa con ventana no escribe en la consola que lo abre, y en Linux arrastraría
  las bibliotecas del escritorio.
- **Un adaptador sobre `Ui`** (`core/src/terminal/`), no un comando por herramienta. Cada control es una opción con su `id`, y sus valores salen de
  las etiquetas: «Punto y coma (;)» es `punto-y-coma`. Para saber qué opciones hay, prueba los valores de cada control, porque algunos solo aparecen con otro.
- **Los nombres no cambian**: los usan los scripts. `core/src/terminal/options.txt` tiene todas las opciones, sus valores y lo que valen por defecto, y una
  prueba falla si algo no coincide. Si se cambia el texto de un control, se conserva el nombre de antes con `names`, en `catalog.rs`.
- **`catalog.rs` dice lo que la pantalla no**: entrada, resultado y botón que ejecuta. El issue lo ponía en `registry.rs`, pero nombrar esa lista mete en
  el programa todas las herramientas, con las de video, PDF y red. Aquí se copia cada entrada al compilar, y solo se enlazan las que se usan.
- **Una opción que no hace nada es un error**, también si existe: `--indent` con `--mode minificar`. En un script, ignorarla escondería el fallo.
- **La entrada no se toca**: `echo hola | tools base64` codifica también el salto de línea, como `base64`. Para no llevarlo, el texto se puede dar en una
  opción (`--source hola`), que en PowerShell es la única forma. Las de texto y datos quitan la marca UTF-8 del principio y leen
  el UTF-16 que escribe `>` en PowerShell 5; en las de codificación cada byte cuenta.
- **El resultado termina en salto de línea**, menos lo que decodifica Base64, que son los bytes exactos.
- **Sin resultado si falla**: la salida estándar queda vacía. El código es 1 si falla la herramienta y 2 si la orden está mal escrita.
- «Validar YAML» termina con 0 si solo hay avisos. Con claves repetidas no da resultado, igual que en la ventana, porque el texto no tiene un único sentido.
- «Comparar textos» da el parche completo y termina con 0 aunque haya diferencias: no es un fallo.

## Las que quedan fuera

- **Ver Markdown**: muestra el documento con su formato, y en la terminal no hay dónde dibujarlo.
- **Las demás categorías**, salvo la calculadora, no entran en esta primera parte. Algunas también son de texto, como cURL a código, `.env` y ConfigMap, Secret de Kubernetes,
  `docker run` a Compose, chmod, CIDR o bases numéricas, y servirían con una línea en `catalog.rs`. Las de archivos, PDF, imágenes, video y red necesitan
  además el proceso aparte, mostrar el progreso y poder cancelar.
- **«Mostrar todo»**, de «Comparar textos», solo cambia lo que se ve en la pantalla.

## Los paquetes

- El `.deb` lo pone en `/usr/bin/tools`. En Windows va en la carpeta de la app, y **el instalador no cambia el `PATH`**: con NSIS hay que leerlo y
  escribirlo entero, y uno largo se puede perder. El README dice cómo agregarlo.
- El `.deb` sigue pidiendo las bibliotecas del escritorio, porque lleva los dos programas. `tools` solo necesita la libc y `libgcc`, y se puede copiar suelto.
