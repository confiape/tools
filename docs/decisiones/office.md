# Word y Excel a PDF

- **`office2pdf`, como programa aparte.** Convertir bien un Word pide un motor de composición con sus fuentes. Dentro de la app sumaba unos
  35 MB (10,7 MB comprimido) a un programa de prueba, casi lo que ocupa Tools entero, para algo que muchos no usarán. Un motor propio serían
  miles de líneas y saldría peor. LibreOffice, si está instalado, daría un resultado distinto en cada equipo.
- **Se descarga solo al pulsar el botón**, de la publicación de su autor en GitHub. La dirección, el tamaño y el SHA-256 están fijos en
  `core/src/files/office.rs`: si no coinciden, no se instala nada. Para cambiar la versión se cambian los tres a la vez y se repite `office.py`.
- **En Linux, la versión `musl`**: la `gnu` pide glibc 2.43, más nueva que la de muchos sistemas.
- **Está en la carpeta de caché**, porque se puede volver a descargar. La limpieza al abrir la app no la toca, y se elimina desde la herramienta.
- **Lo ejecuta el proceso aparte**, así que hereda su límite de memoria y termina con él, también si se cierra o se mata la app. Tiene 5 minutos
  por documento. Se comprobó con `strace` en Linux que no abre conexiones.
- **Los avisos** del programa llegan en inglés y se traducen los que se conocen: fuentes cambiadas, gráficos y partes que faltan.
- **«Ver Word»** convierte a un PDF temporal y usa el visor de «Ver PDF». Un visor propio tendría el mismo problema de composición.
- **«Ver Excel» no lo usa**: en páginas se cortan los textos largos y la hoja queda repartida. Ver `excel.md`.
- **Sin Android**: desde Android 10 no se puede ejecutar un programa descargado, y dentro del APK pesaría demasiado.
- **Hojas grandes**: gasta mucha memoria. Con 6 columnas, 5000 filas pidieron 1,2 GB y 12 000 filas 3,4 GB, más que el límite de 3 GB: la
  app dice que el archivo es demasiado grande. Su opción `--streaming` gastó más todavía (5,5 GB) y tardó el doble, así que no se usa.
- **Celdas sin referencia**: si a las celdas les falta `r="A1"`, algo permitido pero raro, la 0.12.1 las pone todas en el mismo sitio y no
  avisa. Con archivos de Excel no pasa. «Ver Excel» sí las muestra.
- **Fuera**: `.doc` y `.xls`, que el programa no lee, y `.xlsm` y PowerPoint, que no se probaron.
