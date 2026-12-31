# 35. Tareas que se pausan

Estado: implementado en el intérprete y en los programas nativos (`compiler/src/interpreter/tasks.rs` y
`compiler/src/task_runtime.c`).

## 1. El problema

Antes, en el modo cooperativo, una tarea se ejecutaba entera sobre la pila de quien la espera. Si dentro de ella hay un
`receive` cuya respuesta depende de una tarea que está *debajo* en esa pila, no hay forma de continuar. Por eso estos
programas terminan con `channel receive would block`, tanto en el intérprete como en el programa nativo:

- dos tareas que se responden por canales (petición y respuesta);
- una cadena de tareas en la que la última confirma a la primera.

Con `--native-threads` funcionan. Son los patrones habituales de un programa de agentes, así que deben funcionar en el
modo por defecto, que además es determinista.

## 2. La regla

Cada tarea empezada tiene su propia pila y puede pausarse. Quien espera sigue esta regla:

1. Si lo que espera ya está listo, continúa.
2. Si no, ejecuta la tarea más antigua que pueda avanzar: una que no ha empezado, o una pausada cuya espera ya está
   lista. Cuando esa tarea termina o se pausa, vuelve al paso 1.
3. Si ninguna puede avanzar y quien espera es una tarea, se pausa y devuelve el control a quien la reanudó.
4. Si ninguna puede avanzar y quien espera es `main`, el programa está bloqueado: error.

La regla amplía la actual. Los pasos 1 y 2 son los de hoy, de modo que un programa que ya funcionaba conserva el orden;
solo cambia el caso en que hoy se da un error, que pasa a ser el paso 3.

Una espera es una de estas: un canal con datos o cerrado, uno de varios canales (`select`), una tarea terminada
(`join`). Una cancelación pendiente también la hace lista, para que la tarea salga por su punto de cancelación.

Un `join` en ciclo (A espera a B y B espera a A) se detecta siguiendo la cadena de esperas y conserva su mensaje.

## 3. Coste medido

Medidas del 2026-12-30 en el equipo de desarrollo, con otras pruebas en marcha (sirven como orden de magnitud):

| Operación | Windows (fibras) | Linux (`ucontext`) |
| --- | --- | --- |
| Crear la pila, ejecutar y destruirla | 11 a 13 µs | 12 a 14 µs |
| Reanudar y pausar una vez | 0,14 µs | 0,49 µs |
| `spawn` y `join` hoy, sin pila propia | 0,15 µs | sin medir |

Crear una pila por tarea haría `spawn` unas 80 veces más lento. Por eso las pilas se reutilizan: una tarea que termina
deja la suya para la siguiente. Además, un programa que no usa `receive`, `select` ni `yield` no necesita pausar nada, y
el compilador deja sus tareas como estaban.

Resultado en programas nativos, en Windows: `spawn` y `join` sin canales sigue en 0,1 µs; con canales pasa de 0,11 a
0,25 µs; una pregunta con su respuesta entre dos tareas cuesta 0,18 µs. En Linux, con el cambio de pila propio,
cuesta 0,09 µs. Con 8.000 tareas pausadas a la vez, elegir la
siguiente recorría toda la lista y el coste crecía con el cuadrado del número de tareas; el apartado 4 explica cómo se
evita ahora.

## 4. Implementación

- **Programas nativos**: fibras en Windows; en Linux y macOS, un cambio de pila propio para x86-64 y ARM64 y `ucontext`
  en las demás arquitecturas. Con `ucontext` los programas fallaban en macOS, que ya no lo mantiene. Al cambiar de pila se guardan y restauran la
  ejecución actual y la pila de `spawn_scope`. AddressSanitizer necesita que se le anuncie cada cambio.
- **Intérprete**: corrutinas con pila, con la biblioteca `corosensei`. Los valores no son compartibles entre
  hilos, así que un hilo por tarea no sirve. El estado que hoy describe «la ejecución actual» pasa a ser de cada tarea.
- **WebAssembly**: no hay pilas que cambiar. Se mantiene el comportamiento actual, con su error claro.
- **Elegir la siguiente**: sigue siendo la más antigua que puede continuar, pero ya no se pregunta a todas. Las candidatas
  están en una cola ordenada por antigüedad, y cada `spawn_scope` tiene otra con las suyas. Una tarea pausada sale de la
  cola y vuelve cuando algo la despierta: un mensaje, un canal que se cierra, una tarea que termina o una cancelación.
  Un mensaje despierta solo a la más antigua de las que esperan en ese canal, y esta, al continuar, despierta a la
  siguiente si queda algo para ella. Crear 8.000 tareas, pausarlas y reanudarlas pasó de 2,4 s a 0,4 s en nativo y de
  1,4 s a 0,6 s en el intérprete, en un equipo ocupado con otros trabajos; lo que queda es sobre todo crear las pilas.
  Se comprobó que el orden no cambia con 1.800 programas al azar, comparados con el planificador anterior.
- **Al salir de `main`**: las tareas pausadas se cancelan, para que liberen lo que tienen.
- **Memoria al cancelar**: una tarea nativa cancelada sale de todas sus funciones de un salto, sin pasar por las
  liberaciones del final de cada una. Por eso cada función anota, antes de una llamada en la que la tarea puede parar,
  qué variables tienen una referencia, y la cancelación las libera antes de saltar. Lo decide el compilador
  (`cancel_cleanup.rs`) sobre el C ya generado: en el emisor IR, a partir de sus `retain` y `release`; en los otros dos,
  una variable tiene una referencia si el código que siempre se ejecuta después la libera. Ante la duda no la anota:
  olvidar una pierde memoria, y anotar una de más la liberaría dos veces. Solo lo pagan las funciones que pueden parar
  en programas con `spawn`, y en un millón de preguntas entre dos tareas no se nota.

## 5. Dudas abiertas

- Si `yield()` debe pausar la tarea cuando nadie más puede avanzar. Hoy continúa; de momento no cambia.
- Tamaño de pila por tarea: reservar 1 MiB y ocupar solo lo usado permitió 10.000 tareas pausadas a la vez. Se reservan
  8 MiB en los programas nativos y 64 MiB en el intérprete, que usa marcos mucho mayores.
