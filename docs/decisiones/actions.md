# GitHub Actions

- **`ci` empieza siempre y salta los trabajos que no hacen falta.** `test`, `clippy` y `smoke` son obligatorios para unir. Con `paths`, el
  workflow no empezaría y el pull request esperaría para siempre; un trabajo saltado por su `if` cuenta como aprobado.
- **Ante la duda, se ejecuta todo.** `scripts/ci-changes.py` lista lo que no hace falta compilar, así que un archivo nuevo que no está en la
  lista lo ejecuta todo. También si no se sabe qué cambió o si el propio script falla. Se descartó una acción de terceros: son unas pocas reglas.
- **En `main` no se cancela la ejecución anterior de `ci`.** Cada push mira solo sus archivos: si uno de documentos cancelara el de código
  anterior, ese código quedaría sin probar y `main` parecería correcto.
- **`windows` y `transfer` usan `paths`** porque no son obligatorios. Si alguno pasa a serlo, tiene que cambiar a lo mismo que `ci`.
- **Solo `main` guarda cachés**, y los demás las leen. GitHub da 10 GB y borra las más antiguas, y las de un pull request solo las lee él mismo.
  A cambio, un pull request que cambia las bibliotecas las compila en cada push.

