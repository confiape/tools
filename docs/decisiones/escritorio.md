# Integración con el escritorio

- **Soltar archivos** en la ventana funciona en Windows y en Linux con X11. La biblioteca de ventanas (winit 0.30)
  no lo ofrece en Wayland, así que ahí el texto no lo promete.
- **Sin bibliotecas nuevas.** La bandeja (StatusNotifierItem y su menú), el portal y la ventana única usan `zbus`, y lo de X11 y
  Wayland `x11rb` y `wayland-client`, que ya venían con Slint. El `SystemTray` de Slint no avisa si no hay bandeja.
- **Ventana única.** En Linux, un nombre en el bus de la sesión con la interfaz `org.freedesktop.Application`. En Windows, un
  `mutex` con el identificador del usuario y un mensaje a una ventana oculta. Sin puertos ni archivos que otro usuario pueda tocar.
  Si la que está abierta no responde en unos segundos, la nueva se abre igual.
- **Bandeja.** GNOME la quita con la pantalla bloqueada. Al perderla se esperan 10 s, y mientras dure el bloqueo, antes de mostrar
  la ventana. Al iniciar con el sistema se la espera 30 s.
- **Nombre de la ventana.** Es el del archivo `tools-slint.desktop`: sin él, KDE muestra un icono de Wayland y no hay con qué escribir reglas.
- **Inicio con el sistema.** Se usa `~/.config/autostart`. Sway y otros hechos con su biblioteca no lo leen, y no se cambia su
  configuración: la app dice qué añadir.
- **Oculta**, la ventana se destruye de verdad, así que no dibuja ni guarda su imagen. Los trabajos siguen, y una alarma o
  una petición de envío la muestra.
- **El atajo global** viene apagado en todos los escritorios: quitarle una combinación de teclas a los demás programas lo decide el usuario.
  En Wayland lo da el portal, y donde no existe (Sway) la app dice cómo poner uno en el escritorio. KDE avisa del atajo sin dar permiso
  para tomar el teclado, y solo se lo da a una ventana nueva: si la de Tools está detrás de otra, se cierra y se abre con lo que tenía.
- **Portapapeles.** En Wayland se mira con el protocolo de los gestores de portapapeles (`ext-data-control`, o el `wlr-data-control`
  anterior), en otra conexión, con límite de 64 KB y de 2 s. Lo tienen KDE y Sway, que solo lo comparten con los programas de X11 cuando
  uno de ellos tiene el teclado. GNOME no lo tiene, y da el portapapeles a un solo receptor por programa, que ya usa la biblioteca de
  la ventana para pegar: uno propio dejaba sin pegar a toda la app. Ahí se mira por el puente de X11. Sin ninguno de los dos no hay
  sugerencia. Queda en memoria solo un resumen numérico, para no repetir la que se descartó.
