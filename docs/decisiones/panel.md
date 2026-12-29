# Panel fijo

- **La ventana entera, no otra.** Es la principal con su diseño estrecho, en un lado de la pantalla y de arriba abajo. Un diseño de tamaño fijo o paneles que
  se acoplan dentro de la app no la dejaban a la vista junto a los demás programas.
- **Reserva su espacio** en el escritorio, y las ventanas maximizadas terminan donde empieza. Solo quedarse encima taparía lo que se está usando.
- **En Linux es una ventana de X11** de tipo `DOCK`, con `_NET_WM_STRUT_PARTIAL` (`app/src/platform/desktop/linux/panel.rs`). GNOME no ofrece `layer-shell`,
  que además no está en la biblioteca de ventanas, y sí respeta lo que piden las ventanas de X11 a través de XWayland. Con el tipo normal o `UTILITY`, GNOME saca la
  ventana del espacio que ella misma reservó.
- **En Wayland, ponerlo o quitarlo reinicia la app.** La biblioteca de ventanas (winit) elige entre Wayland y X11 una vez por proceso. Usar siempre X11 empeoraría la
  ventana normal, que con escala fraccionaria se ve borrosa. El programa se sustituye a sí mismo (`exec`) y vuelve a la misma página; lo escrito se pierde, y
  «Ajustes» lo avisa. En X11 y en Windows solo se hace otra ventana, y se conserva todo.
- **El teclado lo pide la app** en cada clic. GNOME no se lo da a un panel: sin esto, lo que se escribe va a la otra ventana.
- **Con varias pantallas, en Linux** solo va en un lado que no siga en otra pantalla, empezando por la principal. X11 solo conoce el espacio junto a los bordes del escritorio
  entero: en el borde que une dos pantallas, GNOME dejaba la otra casi sin sitio. En Windows cada pantalla tiene el suyo, y va siempre en la principal.
- **La escala en Linux** la lee la app de los recursos de X11. La biblioteca de ventanas solo oye el cambio de un servicio que no está en todos los escritorios, y el
  panel se quedaba con la mitad del espacio que ocupaba.
- **La barra del escritorio** puede estar en el mismo lado. En Linux se mide cuánto ocupa antes de reservar, porque después ya no se distingue de lo reservado.
- **En Windows es una barra del escritorio** (`SHAppBarMessage`), como la de tareas. La que se registra es la ventana oculta que ya existía para la bandeja: oye los avisos
  sin meterse en los mensajes de la principal, que cambia cada vez que se oculta. Queda encima de las demás, y debajo de lo que llena la pantalla.
- **No tiene barra de título**, así que arriba salen los botones para volver a la ventana normal y para cerrar, en el sitio del que cambia el tema.
- **El estado del equipo va abajo**, siempre a la vista, y viene puesto: es lo que se quiere mirar de reojo, y con herramientas cortas ese sitio quedaba vacío.
  Es lo mismo que en la miniventana, con las mismas elecciones, y se mide una sola vez para las dos (`app/src/app/status.rs`). Con el panel cerrado no se mide nada.
  Poner el panel ya pregunta la IP pública, así que «Ajustes» lo dice debajo de él.
- **Con «Iniciar con el sistema»** aparece solo, como la miniventana: un panel fijo que no está no sirve.
- **Si el escritorio no obedece**, se comprueba un momento después y «Ajustes» lo dice.
