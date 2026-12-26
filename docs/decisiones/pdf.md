# PDF

- **PDF.** Se leen con `hayro-syntax` y se escriben con código propio, que copia los objetos sin volver a comprimirlos.
  Los PDF con cualquier protección se rechazan, también los que se abren sin contraseña pero limitan la copia.
  «Ver PDF» sí abre estos últimos: solo se miran, y no se crea una copia que pierda esos límites.
- **PDF a imágenes** usa `hayro`, en Rust. Comparado con Poppler en PDF de cairo, LaTeX, Chrome, Ghostscript y matplotlib, y con
  escaneos, JPEG 2000 y fuentes sin incrustar: solo cambia el suavizado de los bordes.
- **Comprimir PDF** reduce las fotos y comprime lo que no lo estaba. No toca el texto ni los dibujos, rechaza los PDF
  firmados y no crea nada si ahorra menos del 3 %.
- **Ver PDF** dibuja una página cada vez, en el proceso aparte, que la devuelve en PNG por su salida: nada pasa por el disco.
  - Cada página abre un proceso y vuelve a leer el PDF. No se deja uno abierto: se prepara la página siguiente mientras se lee, y al
    pasar a ella ya está. Solo se guardan esa y la que se ve.
  - La ventana dice sus píxeles, para que la página salga nítida, y el zoom la vuelve a dibujar. El máximo es de 12 megapíxeles, que son
    36 MB en la ventana; con más zoom se ve algo borrosa.
  - En el escritorio la página se mueve dentro de un marco, con los controles siempre a la vista. En Android no: Slint da los gestos
    verticales a lo de fuera, y no habría forma de bajar. Allí la página se muestra entera y los botones se repiten a su final.
