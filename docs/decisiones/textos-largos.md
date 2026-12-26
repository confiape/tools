# Textos largos

- **Textos largos.** El campo de texto de Slint vuelve a colocar todas las letras con cada cambio: con 1 MB tarda
  de 0,5 a 1,2 s por tecla y pasa de 200 MB. Por eso un resultado de más de 60 KB, o una entrada de más de 150 KB
  (50 KB en Android), se muestra como una lista de líneas que solo crea las visibles. Se copia y se procesa completo.
  Una entrada larga tiene un botón «Editar» para usar el campo normal de todas formas.
