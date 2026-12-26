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
- **Oculta**, la ventana se destruye de verdad, así que no dibuja ni guarda su imagen. Los trabajos siguen, y una alarma o
  una petición de envío la muestra.
- **El atajo global** viene apagado en todos los escritorios: quitarle una combinación de teclas a los demás programas lo decide el usuario.
- **Portapapeles.** GNOME da el portapapeles a un solo receptor por programa, y ya lo usa la biblioteca de la ventana para pegar:
  uno propio dejaba sin pegar a toda la app. Por eso en Wayland se mira por el puente de X11, en otra conexión, con límite de 64 KB
  y de 2 s. Sin ese puente no hay sugerencia. Queda en memoria solo un resumen numérico, para no repetir la que se descartó.
