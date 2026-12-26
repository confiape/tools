# PDF

- **PDF.** Se leen con `hayro-syntax` y se escriben con código propio, que copia los objetos sin volver a comprimirlos.
  Los PDF con cualquier protección se rechazan, también los que se abren sin contraseña pero limitan la copia.
- **PDF a imágenes** usa `hayro`, en Rust. Comparado con Poppler en PDF de cairo, LaTeX, Chrome, Ghostscript y matplotlib, y con
  escaneos, JPEG 2000 y fuentes sin incrustar: solo cambia el suavizado de los bordes.
- **Comprimir PDF** reduce las fotos y comprime lo que no lo estaba. No toca el texto ni los dibujos, rechaza los PDF
  firmados y no crea nada si ahorra menos del 3 %.
