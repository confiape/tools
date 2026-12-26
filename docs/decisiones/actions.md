# GitHub Actions

- **`ci` empieza siempre y salta los trabajos que no hacen falta.** `test`, `clippy` y `smoke` son obligatorios para unir. Con `paths`, el
  workflow no empezaría y el pull request esperaría para siempre; un trabajo saltado por su `if` cuenta como aprobado.
- **Ante la duda, se ejecuta todo.** `scripts/ci-changes.py` lista lo que no hace falta compilar, así que un archivo nuevo que no está en la
  lista lo ejecuta todo. También si no se sabe qué cambió o si el propio script falla. Se descartó una acción de terceros: son unas pocas reglas.
- **En `main` no se cancela la ejecución anterior de `ci`.** Cada push mira solo sus archivos: si uno de documentos cancelara el de código
  anterior, ese código quedaría sin probar y `main` parecería correcto.
- **`windows` usa `paths`** porque no es obligatorio. Si pasa a serlo, tiene que cambiar a lo mismo que `ci`.
- **Solo se automatiza lo que se puede romper a menudo y se prueba en pocos minutos.** Lo demás se prueba a mano o con un script, y la
  evidencia va en el pull request. Una prueba que falla por su entorno y no por la app cuesta más de lo que protege.
- **`transfer` corre los lunes y a mano**, no en los pull requests: junta dos apps, un emulador, permisos y red, tarda unos 12 minutos, y los
  fallos que dio al crearla eran de la prueba o del emulador. A cambio, un fallo en el envío se puede descubrir días después, así que quien lo
  cambia la lanza antes de entregar. Si falla dos veces por culpa del emulador, se deja solo a mano.
- **Un cambio solo en `android/` no compila nada en su pull request.** Se compila en local o con `transfer`.
- **Solo `main` guarda cachés**, y los demás las leen. GitHub da 10 GB y borra las más antiguas, y las de un pull request solo las lee él mismo.
  A cambio, un pull request que cambia las bibliotecas las compila en cada push.
- **`packages` hace los tres paquetes a la vez y por separado**: si un sistema falla, los demás salen igual. El de Windows no pasa las pruebas,
  porque algunas de red fallan ahí (issue 21) y lo dejarían sin paquetes. Los archivos se suben tal cual, sin otro ZIP alrededor.
