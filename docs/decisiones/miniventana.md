# Miniventana de estado

- **En el mismo proceso.** Un proceso aparte costaba 8,4 MB más. En Windows es una ventana normal de Slint sin marco.
- **En Linux es una ventana propia de X11** (`app/src/platform/desktop/linux/floating.rs`) que dibuja el `SoftwareRenderer` de Slint,
  aunque la principal sea de Wayland: un programa de Wayland no puede elegir su sitio ni quedarse encima. Sin servidor X se usa una ventana normal.
- **Lecturas directas** de `/proc`, `/sys` y Win32, sin bibliotecas nuevas (`core/src/status/`). Procesador, memoria y red cada 2 s; las IP
  privadas cada 10 s; disco, batería y tiempo encendido cada minuto. Con la ventana cerrada no se mide nada.
- **IP pública:** al abrir, al cambiar de red y cada 30 min, nunca dos veces en un minuto. Si falla, espera 1, 5, 15 y 30 min.
- **Sitio:** se guarda la distancia a la esquina más cercana de su pantalla, así que sirve aunque cambie la resolución. Si esa pantalla
  ya no está, va a la primera. KDE con escala da el área de trabajo sin ella, y se corrige con el tamaño del escritorio.
- **Si el escritorio no obedece** (Sway elige el lugar; Sway y labwc no la dejan encima), se comprueba medio segundo después de ponerla y
  «Ajustes» lo dice. Ese lugar no se guarda como si lo hubiera elegido el usuario.
- Cerrarla la apaga en «Ajustes». Si era lo último a la vista y no hay bandeja, la app termina.
- **Llevarla a una pantalla con otra escala cambia su tamaño**, igual que una línea más. Por el tamaño solo no se distinguen, y la
  miniventana volvía a su sitio anterior dos segundos después de soltarla. Ahora, si con otro tamaño está en otra pantalla y la suya sigue
  conectada, es que la llevó el usuario. Si la suya ya no está, la movió Windows, y va a la primera.
- **En Windows, la app dice qué tamaño debe tener al cambiar de escala.** Mientras se arrastra, Windows ya la cambió de tamaño antes de
  avisar, y la biblioteca de ventanas (winit 0.30.13) la cambiaba otra vez: salía cortada al ir a una escala menor y con un borde vacío al ir
  a una mayor. Corregirla después de soltarla la dejaría mal mientras se arrastra.
