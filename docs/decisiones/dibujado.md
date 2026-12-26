# Dibujado elegido

Medido en Linux con la misma ventana de 1100x740 (pantalla virtual, sin GPU), recién abierta:

| Opción de Slint | Memoria privada | Con JSON Pretty | Arranque |
|---|---|---|---|
| **software** (elegida) | 16,6 MB | 17,1 MB | 0,7 s |
| skia por software | 18,3 MB | 20,9 MB | 0,2 s |
| femtovg (OpenGL) | 82,9 MB | 85,6 MB | 0,4 s |
| skia OpenGL | 84,2 MB | 99,3 MB | 1,0 s |

El texto se ve igual en las cuatro. `software` no usa la GPU ni carga sus bibliotecas, y redibuja solo lo que
cambia. En Android, Slint solo ofrece Skia.
