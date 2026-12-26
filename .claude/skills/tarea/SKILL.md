---
name: tarea
description: Hace una tarea de Tools Slint de principio a fin, desde tomar el issue hasta dejar el pull request listo para revisar. Úsala cuando pidan hacer, tomar o continuar un issue de este repositorio, o cuando pregunten qué tarea sigue.
argument-hint: "[número de issue]"
---

# Hacer una tarea

Issue pedido: $ARGUMENTS

Las reglas están en `AGENTS.md`, y aquí solo el orden. Si algo no coincide, manda `AGENTS.md`.

## 1. Comprobar el equipo

```sh
scripts/setup.sh check base                                                  # Linux
powershell -ExecutionPolicy Bypass -File scripts\setup.ps1 check base        # Windows
```

Agrega los grupos que la tarea necesite: `ui`, `windows`, `android`, `emulator` o `vm` en Linux, y `packages` en Windows. En Windows, los `.sh` se
ejecutan en Git Bash, y lo de Linux y Android no se puede probar: dilo antes de tomar una tarea de eso. Si falta algo, **no lo instales por tu cuenta**: usa
`sudo`, acepta licencias o pide una cuenta. Di qué falta y con qué orden se instala (`scripts/setup.sh install …`), y sigue con lo que no dependa de eso.

## 2. Elegir y tomar

1. Sin número, mira `scripts/task.sh list` y propón una. No tomes varias.
2. Lee el issue entero con sus comentarios: `gh issue view N -R confiape/tools --comments`.
3. **Antes de tomarla**, comprueba que los criterios se pueden cumplir aquí. Si hace falta comprar algo, una cuenta, un aparato o una decisión de
   una persona, dilo ahora.
4. `scripts/task.sh take N`, y trabaja solo en la carpeta que muestra. Si responde que ya está tomada, elige otra.
   Para continuar una que ya tomaste, entra en su carpeta: `take` no funciona dos veces.

## 3. Entender

1. Lee el tema en `docs/decisiones/`, y los límites de `PLAN.md`.
2. Reproduce el fallo, o mira cómo se comporta hoy, antes de cambiar nada. Apunta lo que viste: es el «antes» de la evidencia.
3. Si el issue se puede entender de dos formas que llevan a trabajos distintos, pregunta.

## 4. Hacer

1. La lógica va en `core/`, con su prueba. Si es un fallo, la prueba tiene que fallar sin el arreglo.
2. Mientras trabajas, pasa solo las pruebas de lo que tocas: `cargo test -p tools-core NOMBRE`.
3. Lo que encuentres y no pida el issue, anótalo para el pull request. No lo arregles ahí.

## 5. Probar

| Si cambiaste | Prueba |
|---|---|
| Cualquier código | `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets --locked -- -D warnings` |
| Una pantalla, o algo de Linux | `smoke`, que corre solo en el pull request |
| Algo de Windows | `windows`, que corre solo; lo que no cubre, con los scripts de `scripts/ui-tests/windows/` |
| El envío o la parte de Android | `gh workflow run transfer.yml --ref issue-N`, y `scripts/android.sh x86_64` |
| Un script de paquetes | Haz ese paquete |
| Solo documentos | Nada: comprueba los enlaces y las órdenes |

- **Antes de una prueba de interfaz en este equipo**, lee «Pruebas de la interfaz» de `AGENTS.md`. Con RustDesk en uso, no se lanzan aquí.
- El emulador de Android no abre ventanas y sí se puede usar. Uno a la vez, y apágalo al terminar.
- No agregues un workflow si el issue no lo pide.

## 6. Guardar la evidencia

Para cada criterio de aceptación, apunta:

- el commit que probaste, y el sistema con su versión;
- los pasos o la orden exacta;
- el resultado, con el texto que salió o el enlace a la ejecución;
- una captura solo si se trata de algo que se ve. **Ábrela y mírala** antes de darla por buena.

Todo es público: sin nombres, correos, rutas de tu carpeta personal, direcciones IP ni capturas del escritorio de alguien.
Si cambias el código después de probarlo, la evidencia ya no vale: repite esa prueba.

## 7. Entregar

1. `git fetch && git merge origin/main`, y otra vez las pruebas y clippy.
2. Mira tu propio `git diff origin/main...`: quita lo temporal y lo que no pida el issue.
3. Haz commit en inglés y sube la rama.
4. Abre el pull request, en español y con la plantilla. `Closes #N` **solo si se cumplen todos los criterios**. Si falta alguno, pon
   `Relacionado con #N` y di qué falta y quién puede hacerlo.
5. Espera el CI con `gh pr checks N --watch`, y arregla lo que falle por tu cambio. Si falla por otra cosa, di por qué lo sabes.
6. **No lo unas.** Lo decide una persona.
7. El tablero solo pasa la tarjeta a «Hecho» cuando se cierra el issue. Si tu pull request no lo cierra, comenta en el issue qué falta y quién
   puede hacerlo, ponle la etiqueta `bloqueado` y devuelve su tarjeta a «Pendiente». Si no, parecerá que alguien sigue trabajando en ella.

## 8. Informar

En pocas líneas: el enlace, cada criterio como cumplido, a medias o sin cumplir, y lo que quedó sin probar.
Di también lo que encontraste fuera de la tarea, por si merece un issue.

Cuando esté unido, la carpeta se borra con `git worktree remove ../tools-slint-N`. Puede ocupar varios GB.

## Si te bloqueas

Coméntalo en el issue con lo que intentaste y lo que hace falta, ponle la etiqueta `bloqueado`, y dilo. No dejes la tarea tomada en silencio.
