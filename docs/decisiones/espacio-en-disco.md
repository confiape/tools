# Espacio en disco

- **Solo papelera, nunca borrar.** Es la segunda excepción a «no cambiar originales», después de «Renombrar archivos». Siempre se confirma
  viendo la lista, y lo que no se puede enviar se queda en su sitio con el motivo. No hay botón de borrado definitivo ni de vaciar la papelera.
- **Se mide lo que se ocupa, no lo que mide el archivo**: uno con huecos, como el disco de una máquina virtual, puede medir 64 GB y ocupar 10.
  En Windows, los de OneDrive que no están descargados cuentan 0.
- **En memoria solo quedan las carpetas** y los 200 archivos más grandes. Los de una carpeta se vuelven a leer al entrar en ella: guardar el
  nombre de todos costaría decenas de MB por millón.
- **Los enlaces no se siguen**, tampoco las uniones de Windows. Un archivo con varios enlaces duros se cuenta una vez, en la primera carpeta
  donde aparece. En Linux la lista avisa de que borrarlo no libera su espacio; en Windows no, porque habría que abrir cada archivo.
- **Otros discos no se cuentan** aunque estén montados dentro, y se dice cuáles son. Así se dejan fuera también `/proc` y las copias de Btrfs.
- **Leer carpetas en Windows** con `GetFileInformationByHandleEx`: da el espacio y el número de cada archivo sin abrirlo. La biblioteca
  estándar obligaría a abrirlos todos para reconocer los enlaces duros. Donde no existe, se usa ella, sin reconocerlos.
- **La papelera de Linux** se escribe según la [especificación de freedesktop](https://specifications.freedesktop.org/trash-spec/latest/). Se
  descartó el portal (`org.freedesktop.portal.Trash`), que no está en todos los escritorios, y `gio trash`, que es otro programa.
  Solo se mueve dentro del mismo disco: nunca se copia para borrar después.
- **La papelera de Windows** usa `IFileOperation`. Se descartó `SHFileOperation`: si algo no cabe en la papelera, pregunta y puede borrarlo.
  Aquí se mira la marca `TSF_DELETE_RECYCLE_IF_POSSIBLE` antes de cada elemento, y sin ella se cancela. **No basta**: en Windows 11, un archivo
  mayor que la papelera lleva la marca y se borra igual, y la opción de avisar (`FOF_WANTNUKEWARNING`) abre un diálogo que permite borrarlo. Por
  eso se lee antes el límite del registro (`BitBucket`), y un archivo que no cabe ni se intenta. Sin ese dato se usa el 5 % del disco, que es
  menos de lo que Windows pone. Al terminar se comprueba que el elemento está en la papelera.
- **Android no la tiene**: una app solo ve los archivos que se le dan, y el permiso para verlos todos está restringido en Google Play.
