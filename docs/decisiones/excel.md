# Excel

- **Lector propio**, con `zip` y `quick-xml`, que ya venían. `calamine` lee también `.xls`, `.xlsb` y `.ods`, pero guarda la hoja entera en
  memoria y no escribe los números con su formato, que es la mitad del trabajo.
- **Se lee por partes** de 50 filas y 20 columnas, en el proceso aparte. Cada parte abre un proceso y recorre el archivo hasta ella, como en
  «Ver PDF». La primera vez lo recorre entero para saber cuántas filas y columnas hay: el tamaño que declara el archivo falta a menudo o es falso.
- **Las fórmulas** muestran el resultado guardado. No se recalcula nada.
- **Los formatos** siguen los códigos de Excel. Lo que en Excel depende del equipo tiene aquí un valor fijo: fechas como 31/12/2024, punto
  para los decimales y coma para los miles. Las fracciones se ven como decimales.
- **Lo oculto se ve**: hojas (con «oculta» en su nombre), filas y columnas. No se muestran colores, gráficos, imágenes ni comentarios.
- **El CSV** es para otros programas: UTF-8 sin marca, comas, los números sin redondear ni símbolos y las fechas como 2024-12-31. Excel lo
  guarda como se ve, y así se pierden decimales.
- **`.xls` y los que tienen contraseña** se rechazan con el mismo mensaje, porque por fuera son iguales.
