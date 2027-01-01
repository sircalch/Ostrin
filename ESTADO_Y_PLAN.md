# Ostrin — estado del proyecto y plan de avance

*Actualización 2027-01-01 (19): un campo con una función se llama como un método (`tool.run(x)`); `mut xs = []` toma su tipo de lo que se hace después con ella, y `[]` y `None` lo toman de lo que los rodea; los registros genéricos lo deducen antes de mirar sus funciones. Cuentas: 369 ejemplos, 681 pruebas de integración.*
*Actualización 2027-01-01 (18): `std.json` lee unas diez veces más rápido, da acceso directo (`v.get("a")`, `as_int`), dice la línea del fallo y escapa todos los caracteres de control; `Ok(())` vale para `Result<Void, E>`, y `Node(l, x, r)` da nombres nuevos a los campos en su orden. Cuentas: 369 ejemplos, 669 pruebas de integración.*

*Actualización 2027-01-01 (17): las ramas de un `match` deben dar un solo tipo (antes se aceptaba y el programa nativo fallaba), una rama que termina con `panic`, `return` o `break` no necesita valor, y una llamada genérica toma sus tipos del lugar al que va; comparar o llamar lo que no se puede se avisa al comprobar. Cuentas: 369 ejemplos, 658 pruebas de integración.*

*Actualización 2027-01-01 (16): los tipos de la biblioteca estándar (números exactos, complejos, polinomios, expresiones, JSON, fechas) se muestran como lo que son. Cuentas: 369 ejemplos, 653 pruebas de integración.*

*Actualización 2027-01-01 (15): el `to_string` propio de un tipo se respeta en `print`, `${}` y dentro de las colecciones, en todos los motores. Cuentas: 369 ejemplos, 649 pruebas de integración.*

*Actualización 2026-12-31 (14): dos fallos del código nativo encontrados con programas cotidianos (árbol de búsqueda, caché LRU) y más pistas de sintaxis. Cuentas: 369 ejemplos, 644 pruebas de integración.*

*Actualización 2026-12-31 (13): un rango es una lista fuera de un `for`: `(1 to n).map(f).sum()`. Cuentas: 369 ejemplos, 642 pruebas de integración.*

*Actualización 2026-12-31 (12): los métodos por defecto de un trait pueden llamar a funciones del programa; `Config { }` con todos sus valores por defecto; `x.round()`, `floor`, `ceil` y `sqrt` como métodos. Cuentas: 369 ejemplos, 640 pruebas de integración.*

*Actualización 2026-12-31 (11): un programa nativo que no cambió no se vuelve a compilar (`json_library`: de 1,1 s a 0,09 s). Cuentas: 369 ejemplos, 635 pruebas de integración y 43 unitarias.*

*Actualización 2026-12-31 (10): el mismo programa genera siempre el mismo C, con los tres generadores (antes cambiaba en 237 de 304 ejemplos). Cuentas: 369 ejemplos, 634 pruebas de integración.*

*Actualización 2026-12-31 (9): los errores de sintaxis dicen archivo, línea y columna, y qué escribir en lugar de lo que se trae de otros lenguajes (`;`, `&&`, `x++`, `0..3`, tuplas…). Cuentas: 369 ejemplos, 633 pruebas de integración.*

*Actualización 2026-12-31 (8): once métodos nuevos (`zip_with`, `map_indexed`, `windows`, `update`, `to_fixed`…). Los decimales fijos se redondean igual en todos los motores: en Windows el nativo daba 3 para 2.5 y el intérprete 2. Cuentas: 369 ejemplos, 632 pruebas de integración.*

*Actualización 2026-12-31 (7): en los programas nativos un `Char` es su punto de código, no un texto de una letra. Recorrer letras pasa de 1,04 s a 0,11 s y `Char` y `String` pueden tener métodos con el mismo nombre. Cuentas: 369 ejemplos, 630 pruebas de integración.*

*Actualización 2026-12-31 (6): un `impl` puede dar métodos a los tipos básicos (`impl Show for Int`, `impl<T: Show> Show for List<T>`), en el intérprete y en los programas nativos. Antes se aceptaban y fallaban al llamarlos. Cuentas: 369 ejemplos, 629 pruebas de integración.*

*Actualización 2026-12-31 (5): los textos, mapas, conjuntos, listas, opciones y resultados tienen 62 métodos más, los habituales en otros lenguajes (`get_or`, `merge`, `group_by`, `flat_map`, `index_of`, `repeat`, `and_then`…). Se escriben una sola vez, en `compiler/src/methods.ostrin`, para el intérprete y los programas nativos. Un registro con `Eq`, `Ord` o `Hash` declarados sirve en funciones que los piden. Cuentas: 369 ejemplos, 626 pruebas de integración.*

*Actualización 2026-12-31 (4): los programas nativos guardan hasta 4096 pilas de tareas para usarlas otra vez. Cincuenta oleadas de 1000 tareas en pausa tardan un tercio en Windows y una sexta parte en Linux. Cuentas: 369 ejemplos, 618 pruebas de integración.*

*Actualización 2026-12-31 (3): una función guardada en una variable, una lista o un mapa ya no necesita tipos en los programas nativos: se deducen de cómo se usa. Antes se tomaban por `Int` y programas corrientes no compilaban. Cuentas: 369 ejemplos, 617 pruebas de integración.*

*Actualización 2026-12-31 (2): los programas nativos ya no reservan memoria para los registros que no salen de una función. Frente a Rust, un trazador de rayos pasa de 9.7 veces su tiempo a igualarlo y un problema de n cuerpos, de 3.3 a 1.7. Cuentas: 369 ejemplos, 613 pruebas de integración.*

*Actualización 2026-12-31: las listas tienen 17 métodos nuevos (`sorted`, `contains`, `slice`, `sum`, `pop`…), iguales en el intérprete y en los tres generadores nativos, y un enum con `Ord` se puede ordenar. Cuentas: 369 ejemplos, 603 pruebas de integración.*

*Actualización 2026-12-30 (6): los tres generadores nativos coinciden con el intérprete en unas 400 formas del lenguaje probadas una a una: `loop` con valor, `m[clave]`, conjuntos, `dyn` dentro de listas y mapas, lambdas en funciones genéricas propias. El verificador rechaza lo que antes fallaba al ejecutar. Cuentas: 369 ejemplos, 586 pruebas de integración.*

*Actualización 2026-12-30 (5): elegir la siguiente tarea ya no recorre todas, un canal nativo reutiliza su memoria y cancelar llega a los `spawn_scope` anidados en el intérprete. Cuentas: 369 ejemplos, 575 pruebas de integración.*

*Actualización 2026-12-30 (4): una tarea nativa cancelada a mitad de una espera libera todo lo que tenía, y cancelar un `spawn_scope` ya no falla ni se cuelga con hilos del sistema. Cuentas: 369 ejemplos, 572 pruebas de integración.*

*Actualización 2026-12-30 (3): las tareas se pausan mientras esperan, en el intérprete y en los programas nativos (nota 35). Cuentas: 369 ejemplos, 567 pruebas de integración.*

*Actualización 2026-12-30 (2): un `receive` nativo que nadie puede contestar es un error y no `None`; las esperas nativas siguen el orden del intérprete. Cuentas: 369 ejemplos, 563 pruebas de integración.*

*Actualización 2026-12-30: las tareas nativas conservan su resultado (se puede recoger dos veces) y las terminadas se olvidan, sin crecer en programas largos. Cuentas: 369 ejemplos, 561 pruebas de integración.*

*Actualización 2026-12-29: en el código nativo, un valor leído de un campo sigue siendo válido aunque su dueño lo reemplace (`p.name + rename(p)` leía memoria liberada), y se liberan los argumentos creados para métodos incorporados. Cuentas: 369 ejemplos, 554 pruebas de integración.*

*Actualización 2026-12-29: los patrones comprueban todas las partes del valor en el código nativo (`Some(3)` aceptaba cualquier `Some`), aceptan números negativos y rangos de letras, y una lista toma el tipo de todos sus elementos. Cuentas: 369 ejemplos, 549 pruebas de integración.*

*Actualización 2026-12-29: el código nativo da los mismos resultados que el intérprete en bucles que intercambian variables, en el orden de evaluación y al cambiar una lista mientras se recorre; `drop` ya no libera memoria en uso. Cuentas: 369 ejemplos, 544 pruebas de integración.*

*Actualización 2026-12-29: el código nativo ya no libera antes de tiempo lo que se guarda en un enum, y una función propia gana a la incorporada del mismo nombre. Cuentas: 369 ejemplos, 533 pruebas de integración.*

*Actualización 2026-12-29: registros, enums, `match` y textos se ejecutan en la máquina de registros del intérprete, a la par de CPython. Cuentas: 369 ejemplos, 529 pruebas de integración.*

*Actualización 2026-12-29: los valores del intérprete comparten nombres y campos (registros 1,7 veces más rápidos). Cuentas: 369 ejemplos, 524 pruebas de integración.*

*Actualización 2026-12-29: los ciclos numéricos de métodos por defecto de traits distintos ya no se confunden en el intérprete. Cuentas: 369 ejemplos, 523 pruebas de integración.*

*Actualización 2026-12-29: el intérprete ejecuta funciones y ciclos numéricos en una máquina de registros. Cuentas: 369 ejemplos, 522 pruebas de integración.*

*Actualización 2026-12-29: `+=`, `-=`, `*=`, `/=` y `%=` sobre variables, campos y elementos. Cuentas: 369 ejemplos, 519 pruebas de integración.*

*Actualización 2026-12-29: los bloques pequeños de los programas nativos llevan su cabecera al lado en vez de en una tabla hash (un millón de registros vivos: 2,5 s a 0,26 s; árboles: 2,8 s a 0,5 s). Cuentas: 369 ejemplos, 518 pruebas de integración.*

*Actualización 2026-12-29: `List<T>()` crea una lista vacía. Cuentas: 369 ejemplos, 517 pruebas de integración.*

*Actualización 2026-12-28: los tipos y registros se pueden escribir con su módulo (`geometria.Forma { lado: 3 }`) y los registros genéricos admiten la llamada constructora. Cuentas: 369 ejemplos, 516 pruebas de integración.*

*Actualización 2026-12-28: guía de Ostrin para modelos de lenguaje (`ostrinc --guide` y `llms.txt`), con sus programas ejecutados por las pruebas; servidor MCP para agentes (`ostrinc --mcp`); `n as Float / 2.0` funciona. Cuentas: 369 ejemplos, 515 pruebas de integración.*

*Actualización 2026-12-28: los errores proponen el nombre correcto y el JSON trae el arreglo exacto para que lo apliquen editores y agentes de IA. Cuentas: 369 ejemplos, 512 pruebas de integración.*

*Actualización 2026-12-28: el comprobador valida los registros al construirlos (campos que faltan, sobran, se repiten o tienen otro tipo) y los argumentos con nombre. Cuentas: 369 ejemplos, 510 pruebas de integración.*

*Actualización 2026-12-28: los programas nativos reutilizan los bloques pequeños de memoria (registros unas 6 veces más rápidos, textos 1,8). Cuentas: 369 ejemplos, 506 pruebas de integración.*

*Actualización 2026-12-28: el intérprete es un 19 % más rápido en recursión y un 12 % en bucles aritméticos; sigue unas 3 a 4 veces por detrás de CPython. Cuentas: 369 ejemplos, 505 pruebas de integración.*

*Actualización 2026-12-28: el nativo ya no ejecuta dos veces una llamada cuyo resultado se descarta, ni pierde memoria en `for`, comparaciones de texto y claves temporales de `Map`/`Set`. Cuentas: 369 ejemplos, 504 pruebas de integración.*

*Actualización 2026-12-28: corregidas liberaciones dobles y fugas del nativo en interpolación y `match`; `read_file` rechaza en nativo lo que no es UTF-8. Cuentas: 369 ejemplos, 501 pruebas de integración.*

*Actualización 2026-12-27: `text.chars()` devuelve `List<Char>` en intérprete y nativo. Cuentas: 369 ejemplos, 499 pruebas de integración.*

*Actualización 2026-12-27: `Char` funciona en intérprete y código nativo (comparación, orden, hash, claves de `Map`/`Set`). Cuentas: 369 ejemplos, 497 pruebas de integración.*

*Actualización 2026-12-27: un registro o enumeración que contiene una referencia débil ya no puede pasar de una tarea a otra (E1058). Cuentas: 369 ejemplos, 495 pruebas de integración.*

*Actualización 2026-12-27: los valores del intérprete ocupan 72 bytes en vez de 128 y la compilación de publicación usa LTO ligero; los bucles van cerca de un 15 % más rápido y las llamadas cerca de un 10 %. Cuentas: 369 ejemplos, 494 pruebas de integración.*

*Actualización 2026-12-26: el código nativo libera las colecciones y argumentos temporales, y `Set.remove` libera el elemento. Cuentas: 369 ejemplos, 494 pruebas de integración.*

*Actualización 2026-12-26: los argumentos de dimensión escritos (`Box<Length>`) compilan en nativo. Cuentas: 369 ejemplos, 492 pruebas de integración.*

*Actualización 2026-12-26: `std.measurements.standard_uncertainty` devuelve la incertidumbre con su dimensión. Cuentas: 369 ejemplos, 490 pruebas de integración.*

*Actualización 2026-12-26: `try` libera las variables de la función al salir antes de tiempo y los errores de archivo dicen lo mismo en ambos backends. Cuentas: 369 ejemplos, 489 pruebas de integración.*

*Actualización 2026-12-25: `std.data` ajusta rectas de calibración con sus errores y `examples/beer_lambert.ostrin` recorre un caso de laboratorio completo. Cuentas: 369 ejemplos, 488 pruebas de integración.*

*Actualización 2026-12-25: `Weak<T>` rompe los ciclos de referencias en ambos backends. Cuentas: 368 ejemplos, 486 pruebas de integración.*

*Actualización 2026-12-25: las llamadas del intérprete reutilizan sus marcos (`fib(33)`: 7,5 s → 4,0 s). Cuentas: 368 ejemplos, 484 pruebas de integración.*

*Actualización 2026-12-25: las cadenas interpolan `${expr}` y las variantes nativas ya no liberan sus temporales. Cuentas: 368 ejemplos, 483 pruebas de integración.*

*Actualización 2026-12-25: los arrays de enteros compilan en nativo sin necesidad de arrays de decimales. Cuentas: 368 ejemplos, 481 pruebas de integración.*

*Actualización 2026-12-25: el verificador rechaza métodos inexistentes en los tipos del lenguaje. Cuentas: 368 ejemplos, 480 pruebas de integración.*

*Actualización 2026-12-25: el verificador rechaza nombres no definidos (`OSTRIN-E1049`). Cuentas: 368 ejemplos, 479 pruebas de integración.*

*Actualización 2026-12-25: el intérprete inserta en `Map` y `Set` en tiempo constante con claves enteras, `Bool` y `String`. Cuentas: 368 ejemplos, 478 pruebas de integración.*

*Actualización 2026-12-24: el desbordamiento de `Int` detiene el programa, los tipos inexistentes se rechazan (`OSTRIN-E1048`) y `xs[i] = v` funciona. Cuentas: 368 ejemplos, 477 pruebas de integración.*

*Actualización 2026-11-20 (2): se añade la prueba `shadowing_nested_control_flow_agrees_in_every_backend_path` (sombras con control de flujo anidado en la ruta IR nativa). Cuentas: 368 ejemplos, 474 pruebas de integración.*

*Actualización 2026-11-20: se añade la prueba de regresión `solve_checked_terminates_on_subnormal_and_extreme_entries_on_both_backends` (entradas subnormales y extremas de `std.linalg.solve_checked`). Cuentas: 368 ejemplos, 473 pruebas de integración.*

*Actualización 2026-11-17: rama `docs/design-34-polished-figures` y commits `0f38af69`, `16249f49`, `d6a69f60` (std.linalg validado, WASM y benchmark lineal). Cuentas: 368 ejemplos, 472 pruebas de integración, 503 `.ostrin` rastreados. `cargo test --release --no-fail-fast`: 40 unitarias, 6 diferenciales, 471 de integración, todas pasan.*

*Actualización 2026-11-07: `feat/viz-polished-normal` añade `examples/viz_polished_normal.ostrin` (figura polished de la densidad normal estándar); cuentas: 366 ejemplos, 470 pruebas de integración, 421 `.ostrin` rastreados.*

*Corte M2: 2026-11-01 · `main` remoto `0ae9051654` con los PR #235 a #266 fusionados (sin release nueva); el estado operativo vive en `docs/program-state-m1.json` (esquema v2). La fuente del compilador `434f3a258315a0ab8a4d2e37d4b3a9b7329befd2` corrige el préstamo de payloads `Option`/`Result` al hacer `unwrap` en HIR y la limpieza de iterables temporales en retornos. La suite completa local en Windows (2026-11-01) dejó 6 pruebas diferenciales, 427 de integración y 33 unitarias en verde. Las pruebas focalizadas del workflow y de la regresión pasan en Windows y Linux con ASan/leak-check/UBSan; diez casos WASI compilados conservan paridad y cero registros vivos. Los heads anteriores `0b011dd` y `13e53ce` fallaron en macOS por una liberación inválida; el HEAD corregido requiere CI nuevo, sin sustituirlo por ejecuciones históricas. El inventario medido sigue en 8788 IR + 46 HIR / 0 AST y cero divergencias. La evidencia y pendientes vigentes están en `docs/program-state-m1.json` y `validation/m1-hir-unwrap-ownership.json`. `v0.2.0` permanece publicada e intacta en `29c24c0bd607822dbc2609a54bfcce545ca563f6`; los hashes RC de `d0abbad` son históricos. El workflow usa datos sintéticos y propagación linealizada con fuentes independientes y compartidas dentro del perfil experimental de hasta 64 fuentes escalares. Ownership general, covarianza dimensional/de arrays, R3, integración/review y partes del perfil de rendimiento siguen abiertos.*

Validación remota del RC construido desde `d0abbad`: CI `38681256328`, Browser audit
`38681256349`, CodeQL `38681256503`, Security audit `38681256363`, Native sanitizers
`38681322946`, WASI `38681318079`, release artifacts `38681320600` y benchmarks
`38609662881` pasaron. Estos artefactos y hashes pertenecen a `d0abbad`, no a commits
documentales posteriores.
La compuerta oficial exige `cargo fmt --check`, Clippy con el lint `suspicious`, la suite del
compilador y las comprobaciones del sitio; los workflows de auditoría de dependencias,
CodeQL, sanitizers nativos y cobertura quedan registrados para el ciclo P5.

Este documento resume **qué existe hoy**, **qué no**, y **por dónde se puede avanzar**.
Para la historia detallada, ver `CONTEXTO_PROYECTO.md` (secciones 1–266); para el diseño
del lenguaje, `docs/design/` (27 documentos). La auditoría del sitio vive en
`docs/website-audit.md`.
La arquitectura de implementación está en [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md),
la visión de largo plazo en [`docs/VISION.md`](docs/VISION.md) y el trabajo futuro en
[`ROADMAP.md`](ROADMAP.md); este archivo conserva el estado comprobado y el plan activo.
La revisión del bloque de confianza por subsistema está organizada en
[`docs/review-map-v0.2.md`](docs/review-map-v0.2.md); el mapa no sustituye los
checks del head final ni cierra gates por sí mismo.

## 0. Estado de un vistazo

| Categoría | Contenido |
|---|---|
| **Implementado** | Compilador + intérprete (referencia semántica), checker con cantidades físicas, records/enums/traits/genéricos, `Option`/`Result`, colecciones, `Array<T>`, módulos y paquetes con lockfile, concurrencia cooperativa determinista, `--native-threads`, backend C con `--leak-check`, build WASI, playground WASM, LSP/DAP y extensión VS Code (VSIX local) |
| **En fallback** | La suite medida mantiene 8.788 funciones IR, 46 HIR y 0 fallbacks AST. HIR sigue siendo una ruta tipada para casos complejos; la cobertura fuera de esa suite y el ownership de agregados y escapes aún requieren pruebas específicas antes de reclamar soporte general. |
| **Experimental** | Todo el lenguaje (versión 0.x, sin garantía de estabilidad); `--native-threads`; `std.viz` (visualización 2D/3D en SVG); `std.measurements` (API escalar con paridad intérprete/nativo; `Measurement<Quantity<D>>` conserva el intérprete/WASM como superficie completa y tiene pruebas nativas de humo para formas documentadas cuyo `main` baja por IR, con cero fallbacks AST y divergencias de tipos en los casos medidos; eso no demuestra lowering tipado completo ni ownership general); inventarios `--effect-report` y `--provenance-report` con artefacto público en `website/provenance.html`, target/WASI y snapshot parcial `ostrin.runtime/v1`; los efectos científicos ya tienen inventario experimental, propagación interna y bundles R0–R2; el checking estático completo y la reclamación R3 siguen en desarrollo (`docs/design/26-efectos-cientificos.md`); paquetes científicos de ejemplo `tables`, `plot`, `autodiff` (modo directo); dependencias Git con `--fetch` |
| **Pendiente** | Ampliar la cobertura tipada y proteger el trinquete de 0 fallbacks AST en la suite medida; completar lowering tipado, ownership/ABI general y paridad de toda la superficie de `Measurement<Quantity<D>>` (el fixture de superficie directa ya pasa por IR con paridad y cero fugas; `div_quantity` conserva su error explícito para un cociente adimensional y `div_quantity_same` es la API correspondiente); arrays/covarianza/Monte Carlo de `Measurement<T>`, checking estático y R3 de efectos/procedencia, red, registry público, GPU, autodiff inverso, canales de distribución (Homebrew, winget, Scoop, Chocolatey, AUR), extensión en Marketplace y reconocimiento upstream de Ostrin en GitHub Linguist; propagación contextual en reasignaciones mutables en curso (ver [`docs/design/28-asignaciones-contextuales.md`](docs/design/28-asignaciones-contextuales.md)); `Figure.unit_line`/`unit_scatter` ya usan IR/C con paridad nativa, emisión WASI y cero fugas, mientras los trazados basados en listas conservan su frontera propia; contrato de ownership en [`docs/design/27-ownership-de-quantity-escalar.md`](docs/design/27-ownership-de-quantity-escalar.md) |
| **Release** | [`v0.2.0`](https://github.com/sircalch/Ostrin/releases/tag/v0.2.0) publicada el 2026-10-15 desde el tag de `29c24c0`, con archivos Linux x86_64, macOS ARM64, Windows x64 y WASI Preview 1 y checksums propios. El RC anterior de `d0abbad` conserva hashes separados en [`validation/release-candidate-v0.2.0.json`](validation/release-candidate-v0.2.0.json); instalación, compatibilidad y limitaciones están en [`docs/releases/v0.2.0-publication.md`](docs/releases/v0.2.0-publication.md). |
| **Higiene del repositorio** | La auditoría del 2026-10-07 retiró 49 ramas remotas y 53 referencias locales ya integradas, preservando los checkouts y sus archivos. Desde entonces se abrieron nuevas ramas de trabajo: el estado actual se obtiene con [`scripts/branch-hygiene-check.mjs`](scripts/branch-hygiene-check.mjs), no con los conteos históricos. Las ramas con commits únicos y los worktrees con cambios se preservan hasta verificar su destino. GitHub elimina las ramas de PR al fusionar. Política: [`CONTRIBUTING.md`](CONTRIBUTING.md) y [`docs/branch-hygiene.md`](docs/branch-hygiene.md). |

---

## 1. Qué es Ostrin

Un lenguaje de propósito general experimental centrado en tres ideas:

1. **Cantidades físicas como tipos**: `5 m / 2 s` lleva su dimensión en el sistema de tipos;
   sumar longitud con tiempo es un error de compilación.
2. **Inmutable por defecto**: `mut` es explícito; un binding mutable no se captura en `spawn`.
3. **Legibilidad**: expresiones, `match` exhaustivo, `try` explícito, `and/or/not`,
   saltos de línea significativos, sin `let`.

Implementación: compilador + intérprete + herramientas de editor, todo en Rust
(`compiler/src`, ~34 500 líneas de Rust), más una extensión de VS Code (`vscode-ostrin/`).

---

## 2. Arquitectura

| Componente | Archivo(s) | Función |
|---|---|---|
| Léxico / parser | `lexer/`, `parser/mod.rs` | Tokens, AST con rangos de origen |
| Módulos y paquetes | `modules.rs`, `package.rs`, `ostrin.toml` | Imports, `--project`, grafo transitivo de dependencias y lockfile portable |
| Verificador de tipos | `typeck/mod.rs` (~3 500 l.) | Tipos, dimensiones, traits, exhaustividad, genéricos |
| HIR/IR | `hir.rs`, `hir_c.rs`, `ir.rs`, `ir_c.rs` | HIR verificado, CFG con temporales explícitos y emisor C para escalares, `String`, constructores de arrays 1D–3D, parámetros, indexación, selección booleana `a[mask]`, cortes `to`/`until`, `not` sobre `Array<Bool>`, `where(mask, a, b)` para `Int`/`Float`/`Float32`/`Bool`, aritmética/comparaciones elemento a elemento y métodos de `Array<T>` numérico escalar, `Array<Quantity<D>>` en parámetros, indexación, ownership, `unit()`/`values()` y conversión desde `List<Quantity<D>>` conservando la unidad, `Option<Quantity<D>>`, `Result<Quantity<D>, String>` y `Result<Option<Quantity<D>>, String>` con ownership nativo/WASI y `match`; el wrapper anidado también pasa leak-check al forzar el backend AST, `Figure.unit_line`/`unit_scatter` genéricos ya migrados a IR/C con salida diferencial idéntica, emisión WASI y leak-check nativo en cero, `Result<Int, String>`/`Result<Float, String>` con `try`, `try catch` inline, handlers globales, aliases locales y handlers locales capturados compatibles, wrappers `Option`/`Result` sobre `List`, `Map` y `Set` con payload gestionado, `Result<String, String>`/`Result<Void, String>` de E/S de archivos, records concretos y records genéricos monomorfizados, iteradores de records concretos (`next() -> Option<T>`), iteradores genéricos monomorfizados (`Cursor<Int>`, `Cursor<List<String>>` y `Cursor<Result<String,String>>`), iteración de canales mediante `receive() -> Option<T>`, `spawn {}` con CFG y capturas inmutables, `spawn_scope {}` inline con grupos nativos, `Task.join()` y `Task.cancel()` tipados, paso de `Task<Void>` por argumento y retorno con paridad y cero fugas, `Option<Record>`, listas escalares en campos de records, con reemplazo por Phi de loop, y de cantidades, mapas/conjuntos escalares, incluidos mapas y sets en campos de records, enteros de ancho fijo y control de flujo, con fallback HIR/AST acotado |
| Intérprete | `interpreter/mod.rs` | Ejecución tree‑walking y scheduler cooperativo; referencia semántica |
| Servidor de lenguaje | `lsp.rs`, `symbols.rs`, `protocol.rs` | LSP sobre stdio |
| Adaptador de depuración | `dap.rs` + hooks del intérprete | DAP sobre stdio |
| **Backend nativo** | `codegen.rs`, `hir_c.rs` y runtimes C | Transpila a C y compila con gcc/clang/cc |
| CLI | `main.rs` | `--check --run --ast --tokens --json --lsp --dap --emit-c --compile --native-threads --effect-report --provenance-report` (inventarios experimentales conservadores) |
| Editor | `vscode-ostrin/` (v0.4.0) | Resaltado, LSP, DAP, comandos, VSIX |

Regla de oro del proyecto: **el intérprete es la referencia**. Cada capacidad del
backend nativo se valida comparando su salida con `--run`.

---

## 3. El lenguaje (lo que funciona)

**Tipos y valores**: `Int`, `Float`, `Bool`, `String`, `Char`, `Void`; `List<T>`, `Map<K,V>`,
`Set<T>`, `Option<T>`, `Result<T,E>`; cantidades `Quantity<Dim>` con unidades y conversiones
(`as`, `within`, `approximately`); `Int / Int` es división entera.

**Datos**: `record` (identidad por referencia, campos `mut`), `enum` con variantes
con/sin campos (tipos valor), genéricos en ambos, `derive(Eq, Ord, …)`.

**Funciones**: genéricas con cotas, argumentos nombrados y por defecto, lambdas y
**valores de función** (`fn(Int) -> Int`, cierres con captura por valor en nativo),
`try … catch`, recursión.

**Traits**: traits nominales, métodos por defecto, herencia de traits, `impl` genéricos
y especializados (`impl X for Box<Int>`), `impl` sobre `Quantity<D>`, `dyn Trait`,
sobrecarga de operadores vía `impl Add/Sub/Mul/Div/Eq/Ord…`, negación unaria (`neg`) y
escalar a la izquierda (`rmul`, `radd`, …).

**Control**: `if/else`, `while`, `for` (rangos `to`/`until`, listas, canales, iteradores
propios con `next`), `match` con guardas, patrones anidados, rangos y destructuración.

**Concurrencia**: el intérprete conserva el scheduler cooperativo determinista con `spawn`,
`join`, `spawn_scope`, `channel<T>()`, `select([channels])` y `yield()`. El backend nativo mantiene ese modo por defecto
para la paridad reproducible, y `--native-threads` habilita hilos del SO, mutexes/condiciones,
canales bloqueantes, selección entre canales y cancelación cooperativa en puntos seguros con la misma API; `spawn_scope` propaga cancelación a sus grupos activos y drena las tareas hijas. Se verifica en el checker que no se capturen bindings
`mut` (E1100) y el análisis HIR/IR rechaza por defecto reutilizar un valor movible después de
enviarlo (E1101); el detector sigue el CFG alcanzable hasta punto fijo, con operandos `Phi` ligados
a su arista predecesora; `--ownership-check` conserva el informe detallado.

La primera tarea que cruza completamente HIR→IR→C es `spawn {}` con CFG de bloques soportados,
incluyendo capturas inmutables por valor mediante un entorno C con retain/release, y `Task.join()`
cooperativo o sobre hilos nativos. `spawn_scope {}` también baja el grupo estructurado inline
cuando sus hijos usan la ABI nativa soportada; tareas anidadas con capturas propagadas comparten
esa ABI, `Task.cancel()` invoca el helper tipado del runtime para los handles que ya cruzan la
IR, y `yield()` usa el mismo punto de polling/checkpoint que el emisor HIR. Scopes anidados y
escapes complejos conservan el fallback verificado.

**Visualización**: `std.viz` (documento 23) dibuja figuras 2D y escenas 3D a SVG desde Ostrin; la
galería `website/viz.html` y las pestañas Plot/3D del Lab las ejecutan en el navegador.

**Métodos numéricos**: `std.numeric` (documento 24) resuelve raíces, integrales, derivadas, mínimos,
interpolación (lineal y spline cúbico), ODEs (`rk4`, `rk45` adaptativo), LU con pivoteo parcial, QR denso,
autovectores simétricos (`Eigen.values`, `Eigen.vectors`, reconstrucción), SVD fina (`U`, `s`, `Vᵀ`, rango, número de condición y pseudoinversa), Cholesky (`L`, reconstrucción y resolución triangular), FFT y álgebra compleja densa (`ComplexVector`, `ComplexMatrix`, adjunta, `matmul`, producto matriz-vector y `solve`), escrito en Ostrin; las pestañas ODE, Linear Algebra y
Complex del Lab lo ejecutan en el navegador.

**Numérico/científico**: literales científicos (`6.022e23`), enteros de ancho fijo, `Float32`, `Array<T>` (difusión, máscaras,
selección `a[mask]`, `where(mask, a, b)`, `not` sobre máscaras, rebanadas `to`/`until`, `@`), estadística, regresión, `det/inv/eigvals/norm`, `Rng` reproducible,
funciones elementales deterministas (idénticas en intérprete y nativo), LU/QR/SVD/Cholesky verificables y `std.numeric.Complex`
experimental con operaciones aritméticas, forma polar, conjugado, magnitud, potencias enteras y matrices/vectores complejos densos con partes separadas.
Los constructores `zeros`/`ones`, `norm`, `abs` escalar y `sqrt` también tienen lowering IR/C
tipado; QR, Cholesky y LU usan esos lowering sin caer al AST en los consumidores medidos, mientras
los agregados científicos que todavía no tienen representación IR conservan el fallback verificado.

**Datos**: métodos de `String`, `parse_csv`; `Map` y `Set` usan índice hash para claves/elementos
hashables, incluyendo colecciones estructurales, y conservan orden de iteración. Los records/enums
con `Hash + Eq` derivados usan buckets; una igualdad personalizada cae de forma segura a búsqueda
lineal. Paquetes de ejemplo en Ostrin: `tables`
(DataFrame mínimo), `plot` (SVG), `autodiff` (modo directo).

**Igualdad estructural**: `==`/`!=` compara recursivamente `List`, `Map`, `Set`, `Option` y
`Result` por valor en el intérprete y en el backend nativo; mapas y conjuntos no dependen del
orden de inserción.

**Biblioteca estándar** (pequeña): `print`, `args`, `yield`, `env`, `path_join`, `cwd`, `file_exists`,
`format`, `sum`, `panic`, `read_file`, `write_file`, `parse_int`, métodos de `List`
(`map/filter/fold/any/all/find/push/remove_at/length`),
`Map` (`get/set/remove/contains_key/count/keys/values`), `Set`, `Option`, `Result`.
`hash` ofrece hashes estables para escalares, `Option`/`Result`, colecciones y
records/enums con `derive(Hash)` cuyos campos sean recursivamente hashables, con
paridad entre intérprete y nativo; `std.json` añade un DOM, parseo estricto y serialización
portable con soporte para pares sustitutos UTF-16 y rechazo explícito de `\\u0000`; funciones,
arrays, canales y tareas siguen fuera.

**Diagnósticos**: códigos `OSTRIN-Exxxx` con ubicación; salida JSON Lines para editores.

---

## 4. Herramientas de editor

- **LSP** (v0.2→0.3.1): diagnósticos en vivo, hover, completado, definición, signature help,
  referencias y renombrado sobre **todo el workspace** (incluye buffers sin guardar y
  dependencias de `ostrin.toml`), tokens semánticos.
- **DAP** (v0.4.0): breakpoints reales, step over/into/out, pila de llamadas, variables,
  evaluación de expresiones; corre sobre el mismo intérprete.
- **VS Code**: resaltado, comandos check/run, formateo, outline, configuración de depuración;
  usa el servidor y cae a proveedores propios si no está disponible. VSIX empaquetado.

---

## 5. Backend nativo (`--emit-c` / `--compile`)

Transpila a C con expresiones‑sentencia GNU (`({ … })`); compilador vía `OSTRIN_CC`.
Monomorfización bajo demanda (funciones, records, enums, métodos, vtables, listas, mapas…).

La primera familia de funciones ya se emite desde la IR explícita: funciones escalares, la
familia gestionada `String` y la familia escalar de `Quantity` convierten temporales SSA en
temporales C, preservan división entera, aritmética comprobada de enteros de ancho fijo,
concatenación/comparación/impresión de texto, incluidos `char_at`, `slice` y `codepoint`, y
salida numérica, emiten ramas, recursión, bucles con estado y `phi`, y se cuentan
por separado en `--native-type-report` como `ir-generated`; el mismo informe expone ahora
`hir-generated` y `ast-fallback` para que la retirada del backend legado tenga un contador
visible. También publica líneas `native-source` agrupadas por archivo para localizar la deuda
por módulo y `ast-fallback-function` con identificadores estables para cada cuerpo pendiente;
la prueba diferencial comprueba que los nombres y las sumas por módulo coinciden con el total.
En el corte
actual, la suite de ejemplos suma 8 788 funciones IR, 46 HIR y 0 fallbacks AST; `native_backend_types_agree_with_the_checker` confirma 0 divergencias y una población AST vacía. La llamada global `parse_int(String)` ahora comparte el helper IR/C de `String.to_int()`, por lo que `stdlib_io.ostrin` ya no usa AST; los cortes R1 de `viz_histogram.ostrin`, `viz_boxplot.ostrin`, `viz_scatter_fit.ostrin`, `viz_violin.ostrin`, `viz_hexbin.ostrin`, `viz_bars.ostrin`, `viz_point_cloud.ostrin`, `viz_fft.ostrin` y `viz_dashboard.ostrin` importan `std.json` y conservan esa entrada en el camino tipado; `atan2` escalar para `Float` y `Float32` usa ahora el runtime determinista desde IR/C; `pow` escalar también usa `ostrin_dm_pow`/`ostrin_dm_powf`, y `detmath.ostrin` ya no conserva fallback AST. `math_functions.ostrin` verifica `atan2` y `abs` sobre enteros de ancho fijo con paridad nativa/WASI y leak-check; `abs` conserva el error del mínimo representable. Las coerciones `Float↔Float32` de bindings explícitos y agregados `List/Set<Float32>` ahora se insertan en IR, conservando la precisión de `float32.ostrin`. Las llamadas genéricas registradas por el checker se resuelven ahora en HIR antes de construir la IR, de modo que `numeric_units.ostrin` ya no necesita fallback AST. Las operaciones escalares reflejadas de `Complex` (`Float +|−|×|÷ Complex`) llaman sus métodos `radd`/`rsub`/`rmul`/`rdiv` desde IR/C con el orden de operandos preservado; el formato escalar de `Bool` también usa la ruta tipada. `numeric_complex.ostrin` queda en `ir=3, hir=0, ast=0`, con paridad intérprete/nativo/WASI y leak-check. `Quantity.to_string()` escalar y `Array<Float32>.to_string()` ya llaman a helpers nativos desde IR/C; el segundo elimina el fallback del punto de entrada de `arrays_3d`. Los patrones
superficiales de records con campos escalares y los enums no genéricos con variantes unitarias,
payloads escalares (incluidos enteros de ancho fijo), patrones simples y patrones anidados de enums por
valor ya bajan por IR/C, incluidos records genéricos, y los constructores, patrones y métodos del
ejemplo `shapes.ostrin` cruzan también payloads `Quantity` gestionados con paridad intérprete/nativo/WASI.
Los enums genéricos siguen fuera de este slice; los literales/rangos escalares de payloads
primitivos ya comparten IR/C. Los métodos
de records y enums concretos comparten ahora IR/C cuando sus campos y ownership son compatibles; los
records recursivos conservan HIR/AST hasta cerrar su contrato de ownership.
El lowering de ownership aplica el mismo contrato de llamada prestada a receptores y argumentos de
métodos que a llamadas ordinarias: los emisores nativos retienen valores gestionados que almacenan o
devuelven y liberan el último alias local después de cualquier método. Las cadenas de construcción de
`std.viz::Figure`, `Table` y `Scene3D` ya no fuerzan el `main` al AST; `viz_hexbin` conserva paridad
intérprete/nativo con `ir=1, hir=0, ast=0` en su informe.
La familia `Rng` también cruza IR/C: constructor, generación escalar, muestreo de arrays y
permutaciones conservan el stream reproducible del runtime y liberan sus referencias con el mismo
ownership que el backend legado.
Los combinadores `map`, `filter`, `fold`, `any`, `all` y `find` de listas escalar/gestionadas
usan ahora cierres IR con capturas y liberación de resultados, con paridad intérprete/nativo.
El builtin de datos `parse_csv` construye `List<List<String>>` desde IR/C, libera sus buffers
temporales y mantiene paridad en nativo y WASI.
Las listas de arrays numéricos (`List<Array<Int|Float|Float32|Bool>>`) también usan IR/C:
el runtime retiene cada array al insertarlo y el destructor de la lista libera sus elementos.
`viz_orbits.ostrin` conserva paridad intérprete/nativo/WASI y termina con `live_allocations=0`.
Las listas de arrays con cantidades (`List<Array<Quantity<D>>>`) reutilizan el backing
`Array_Float`, conservan su etiqueta de unidad y liberan cada array desde el destructor
de la lista; la prueba nativa confirma paridad y `live_allocations=0`.
Los iteradores genéricos sustituyen el elemento concreto de `impl Iterator<T>` también para
payloads gestionados anidados como `List<String>`, con paridad y `live_allocations=0` bajo
`--leak-check`.
El ejemplo `dataframe.ostrin` ya cruza IR/C en sus recorridos de `List<List<String>>`, ramas
`panic` y correlación de arrays, con salida idéntica y cero fallos AST en la prueba nativa.
`Array<Quantity<D>>` ya cruza IR/C para aritmética elemento a elemento con conversión de unidades,
comparaciones, negación, reducciones (`sum`/`min`/`max`/`mean`/`median`/`std`/`percentile`),
varianza con unidad al cuadrado, cortes por rango, `as<unit>` y `to_list`; `quantity_arrays.ostrin`
mantiene salida idéntica entre intérprete, nativo y WASI. La representación de arrays consume
sus temporales de texto; `Array<Quantity<D>>.to_list()` retiene las etiquetas dinámicas por
elemento y las libera con el destructor de la lista. El `--leak-check` completo de
`quantity_arrays.ostrin` termina ahora con
`live_allocations=0`, incluidas expresiones escalares de unidades y etiquetas que escapan a valores
escalares; la regresión exige cero, no un techo permisivo.
El puente IR de `zeros`/`ones`, `norm`, `abs` escalar y `sqrt` redujo el fallback en 348 funciones;
esta pasada añade conversiones escalares `as<Float/Float32>` y conversiones comprobadas a `Int`/enteros de ancho fijo,
`abs` sobre arrays y funciones matemáticas
deterministas (`sin`, `cos`, `ln`, `exp`, `pi`, `eye` y relacionadas), además de `histogram`,
`linspace`, `pow` binario y las funciones `norm_pdf`/`norm_cdf` para la preparación de histogramas
y violines, reduciendo de nuevo el fallback con paridad. `hash(String)` comparte ahora el helper estable del runtime con el emisor
legado, por lo que `std.viz::uid` también cruza IR/C y conserva ids SVG deterministas. El renderer
`std.viz::render` reemplazó la lambda que inspeccionaba `Figure.series` por un recorrido explícito;
la función completa ya cruza IR/C y mantiene bytes SVG idénticos.
QR y Cholesky ya se emiten desde IR/C; con LU, SVD, número de condición, autovectores y álgebra compleja densa,
`std.numeric` queda medido en `ir=77`, `hir=0`, `ast=0` por consumidor; las firmas de sus métodos de
trait que usan `Self` ahora se sustituyen por `Complex` antes de bajar a IR/C. Los diagnósticos de convergencia de
`secant` y `newton` ya convierten sus límites enteros a texto desde IR/C, y `powi` despacha `Complex` mediante
el operador `mul` registrado. Las cifras históricas de deuda por función de LU, SVD y álgebra compleja
quedaron superadas por la migración de métodos; el informe actual deja como deuda verificable los
recorridos y helpers que aún requieren agregados anidados y ownership no lineal. Las
instanciaciones genéricas `std.viz::Figure.unit_line`/`unit_scatter` ahora cruzan IR/C; la prueba
`viz_units.ostrin` conserva la salida diferencial, emite C para WASI y termina con
`live_allocations=0`. Las superficies hexbin, contourf, quiver, streamplot, tablas, campos vectoriales y
el renderer SVG ya comparten IR/C. Las funciones numéricas auxiliares y los agregados no lineales forman la siguiente deuda
verificable. Los marcadores de ownership de
`String`, `List<T>`, los núcleos escalares de `Map<K,V>`/`Set<T>` y `Option<T>` con payload
escalar o `String` también se consumen al generar C; `Map.get/remove` producen structs
`Option_<T>` por valor y retienen/transfieren sus strings correctamente. Los `for` sobre rangos
enteros también se bajan a CFG con dirección derivada del signo del paso: `to`/`until`, pasos
positivos/negativos y paso cero conservan la semántica del intérprete, incluyendo `break`/`continue`.
Agregados complejos, iteradores propios indirectos, tareas anidadas dentro de `spawn`,
`spawn_scope` y patrones distintos de `Some/None` y
payloads gestionados que no sean `String` caen de forma verificable a HIR y después al AST. Los
iteradores de records concretos y genéricos monomorfizados con `Iterator<T>` y `next() -> Option<T>` ya cruzan la IR, incluidos payloads gestionados como `List<String>` y `Result<String,String>`, incluida
la llamada de método nativa y la liberación del record iterador. Los canales sin spawn también cruzan
la IR con `send`, `close`, `receive` y `for`, incluida la liberación del handle al último uso.
Las instancias concretas de funciones y métodos genéricos pasan ahora por especialización,
ownership IR y emisor C cuando sus operaciones son representables; `native_hir_generics.ostrin`
registra 6 funciones IR y ninguna HIR, mientras el caso de métodos mantiene una función HIR de
fallback para el retorno de un record genérico. Las pruebas ejecutan ambas rutas con paridad y
`live_allocations=0`; records/enums genéricos aplicados y otras formas complejas aún usan fallback.

La misma ruta ya cubre la familia escalar de `Result`: `String.to_int()` y `to_float()` producen
`Result<Int,String>`/`Result<Float,String>` desde la IR, junto con `Ok`/`Err`, `match`, bindings
de variantes, `is_ok`, `is_err`, `unwrap`, `unwrap_or`, `ok`, `ok_or` y `try` sin `catch`. La rama de error construye
el `Result` de retorno y termina la función; la de éxito extrae el payload. El discriminante se
conserva en el path del binding y el ownership libera condicionalmente el payload activo.
`try catch` con lambda inline, handler global, alias local o handler local capturado compatible ya expande la rama de error y retorna un `Err`
del tipo envolvente. `Option<List<T>>` y `Result<List<T>, E>` ya cruzan la IR cuando la lista
usa elementos escalares o records, con ownership condicional del payload. También cruzan la IR
`Option<Map<Int,String>>` y `Result<Set<Int>,String>`, y los wrappers anidados conservan su
ownership recursivo en constructores y `match`. Los consumidores estructurales `unwrap`,
`unwrap_or`, `ok` y `ok_or` ya retienen el payload gestionado elegido antes de liberar el wrapper
o el argumento fallback; `examples/native_ir_managed_consumers.ostrin` verifica ambas ramas para
`Option<String>` y `Result<String,String>` desde la IR. Cadenas de extracción también cruzan IR/C
para `Option<Option<String>>` y `Result<Option<String>,String>`; el ejemplo
`native_ir_nested_wrappers.ostrin` prueba `unwrap`, `unwrap_or`, `ok` y `ok_or`, incluidos fallbacks,
con `hir-generated: 0` y `live_allocations=0`. Consumidores no lineales y wrappers fuera de los
tipos representables siguen usando fallback.

El runtime C generado centraliza las reservas en `ostrin_alloc`/`ostrin_calloc`/
`ostrin_realloc`, registra cada bloque y lo libera mediante `atexit` al terminar el
programa. Expone ya el ABI `ostrin_retain`/`ostrin_release` y `--leak-check` reporta
asignaciones vivas, pico y total antes de la limpieza. Los buffers temporales de arrays, CSV,
strings, cantidades, RNG y el detector E1101 también usan esa API. La primera familia
gestionada migrada a la IR es `String`, seguida por los núcleos escalares de `List<T>`,
`Map<K,V>` y `Set<T>`: literales, concatenación, igualdad estructural, llamadas, ramas con `phi`,
indexación, mutación, consultas hash, `print` y marcadores
`retain/release` ya se prueban en el emisor nativo con `--leak-check`. Los `Phi` simples de
ramas transfieren la referencia entrante sin retenerla de nuevo y los `Phi` de bucle liberan
el valor corriente tras su último uso seguro en el backedge. Records concretos,
campos anidados y `Option<Record>` ya atraviesan también la IR; records y colecciones
registran callbacks de destrucción tipados; sus campos/elementos por referencia se
retienen al almacenarse y se liberan al destruir el contenedor. El backend inserta ahora
`retain` para aliases y valores prestados, libera valores reemplazados y limpia los locales
propietarios directos al retornar; el mismo contrato se aplica al emisor HIR y al fallback AST.
`clone(x)` y `drop(x)` siguen disponibles para probar explícitamente el contrato en programas
nativos. El emisor también limpia bindings de referencia creados por expresiones de bloque
anidadas y por ramas/iteraciones de `while`/`for`, incluyendo `break`/`continue`; los escapes
complejos, los patrones anidados con payloads gestionados y la bajada completa de ownership sobre la IR siguen pendientes
fuera de las familias y consumidores cubiertos; las cadenas lineales de consumidores sobre los
wrappers anidados soportados ya tienen cobertura IR/C.

**Soportado** (todos los ejemplos ejecutables del repo, salvo lo listado en §6):
- Escalares, strings, recursión, `if/while/for`, `match` (con guardas y patrones anidados).
- Records (heap, por referencia) y enums (unión etiquetada por valor), ambos genéricos;
  métodos estáticos y genéricos; métodos por defecto de traits.
- `dyn Trait` con par tipado `data + vtable` en HIR/C, boxing de records no
  genéricos, dispatch por vtable y hooks de retain/release. Alias, argumento,
  retorno, reemplazo local, Phi, loop-Phi y `List<dyn Trait>` heterogénea con
  iteración/fold tienen pruebas de paridad y leak-check en los casos focales.
  Los campos de records no genéricos y la captura por closure ahora tienen
  pruebas nativas con paridad y cero fugas. Los dos fixtures nuevos también pasan
  WASI (run 38347835544), ASan y UBSan (run 38347772788). Boxing de records
  genéricos, captura por tarea y cancelación siguen pendientes según
  [`docs/design/15-dyn-trait.md`](docs/design/15-dyn-trait.md).
- `List/Map/Set/Option/Result`, combinadores con lambdas expandidas en línea, `try` y `try catch`
  inline para `Result` escalar con error `String`; `Option.map`/`then` para payloads
  escalares y `String` también usan IR. Wrappers de una capa sobre `List`, `Map` y `Set`
  escalares conservan sus marcadores de ownership en la IR.
- Funciones genéricas monomorfizadas por uso: sus instancias concretas elegibles también
  pueden generar el cuerpo desde el HIR ya especializado (`identity<T>`, `List<T>`,
  `Option<T>` y métodos estructurales), manteniendo AST como fallback para familias no migradas.
- `Option`/`Result` estructurales también se generan desde HIR: `Some`/`None`, `Ok`/`Err`,
  `match`, `is_some`/`is_none`, `is_ok`/`is_err`, `unwrap`, `unwrap_or`, `ok`/`ok_or`; los
  consumidores directos con payload `String` soportado ya usan IR/C con retención explícita, y
  propagación con `try`; `try catch` con lambda inline y handlers locales capturados compatibles
  ya usa IR para `Result` escalar y los combinadores `Result.map`, `Result.map_err`,
  `Result.then` y `Option.map`/`Option.then` con lambda inline también usan IR; aliases locales de
  funciones globales sin entorno se resuelven a llamadas estáticas. Handlers locales no
  compatibles o no lineales conservan el fallback AST. Las cadenas lineales `unwrap`/`unwrap_or`/`ok`/`ok_or` a través de
  `Option`/`Result` anidados soportados ya cruzan IR/C.
- `Quantity` (dimensión estática, unidad como cadena en ejecución) e `impl` sobre cantidades.
- Operadores de usuario, `derive(Eq/Ord)`, `Ordering` incorporado.
- `print` de records, enums, listas, mapas, sets, `Option`, `Result` (mismo formato que el intérprete).
- Argumentos nombrados y por defecto, iteradores propios, funciones incorporadas de E/S.
- `spawn`/`join`/`cancel`/`yield`/`select`/`spawn_scope`/canales con scheduler cooperativo determinista por defecto, igual
  que el intérprete. Con `--native-threads`, las tareas se ejecutan en hilos del SO y los
  canales usan espera/señalización bloqueante; el modo determinista sigue disponible para
  pruebas diferenciales.
- Primitivas de ownership `clone`/`drop` para valores gestionados; el ejemplo
  `ownership_primitives.ostrin` verifica que una lista y su buffer terminen con cero
  asignaciones vivas bajo `--leak-check`.

**Rechazado a propósito con mensaje claro** (mejor error que comportamiento distinto):
`for` sobre `Map/Set` (el intérprete tampoco lo permite), `?` dentro de una lambda, usar una
función genérica como valor, `Array` de tipos que no sean Int/Float/Float32/Bool.

---

## 6. Brechas conocidas

| Área | Estado |
|---|---|
| Cierres en nativo | Captura **por valor** (una variable `mut` cambiada después no se ve dentro), incluidas capturas transitivas de closures anidadas; lambda sin contexto de tipos exige anotación |
| Chequeo «movido tras enviar» (E1101) | Integrado por defecto en `--check`, `--run`, `--emit-c` y `--compile`; análisis de flujo sobre CFG alcanzable con punto fijo para loops y uso de operandos `Phi` en su arista; las guardas dinámicas siguen la vida del allocation, sin dejar direcciones reutilizadas marcadas; `--ownership-check` conserva el informe explícito |
| Paralelismo nativo (`--native-threads`, canales bloqueantes, `select`) | Hilos del SO, mutexes/condiciones, canales bloqueantes y `select(List<Channel<T>>)` implementados de forma opt-in; `select` conserva prioridad determinista y cede el hilo nativo entre intentos; `Task.cancel()` cancela pendientes, propaga a grupos activos de `spawn_scope` o solicita cancelación a tareas `Running`, observada en checkpoints seguros; `receive()` vuelve periódicamente al runtime sin conservar el mutex durante el checkpoint. En tareas nativas, `read_file`/`write_file` delegan la libc a un worker desacoplado y esperan con condición temporizada, por lo que la cancelación libera la tarea y el worker limpia su solicitud; la libc no se aborta de forma forzada. El runtime cooperativo/WASI conserva E/S síncrona y observa la cancelación al regresar |
| Memoria en nativo | Registro, destructores tipados para records/colecciones y entornos de tareas, `clone`/`drop`, cleanup automático de locales directos, bloques anidados, ramas, loops y cancelación de tareas en AST/HIR, y `--leak-check`; los destructores `Task_*` usan ahora la firma ABI `void (*)(void*)` que exige el registro del runtime, y la suite completa de ejemplos corre bajo UBSan con cancelación nativa incluida; `String`, `String.split/lines`, `List<String>.join`, `Result<Int, String>`, `Result<Float, String>`, records concretos, canales, `Option<Record>`, listas escalares/String, mapas/conjuntos escalares, incluidos mapas y sets en campos de records, wrappers sobre `List`/`Map`/`Set` y wrappers `Option`/`Result` anidados ya consumen ownership desde IR; `Option<Quantity>`, `Result<Quantity,String>` y `Result<Option<Quantity>,String>` pasan leak-check nativo, incluida compilación AST forzada; el backend AST libera operandos temporales de arrays de cantidades y conserva la propiedad de etiquetas escapadas desde consultas escalares; `unwrap`, `unwrap_or`, `ok` y `ok_or` retienen el payload gestionado que escapa del wrapper; el generador diferencial de wrappers cubre ambas ramas y parámetros con cero fugas; consumidores complejos y escapes siguen pendientes |
| IR de bloques | HIR→CFG disponible con `--ir`; el emisor C cubre ramas, bucles escalares con `phi`, rangos enteros direccionales (`to`/`until`, pasos y `break`/`continue`), `String` (incluidos `split/lines`, `char_at`, `slice` y `codepoint`), `List<String>.join`, igualdad estructural `==`/`!=` para `List`/`Map`/`Set` y wrappers `Option`/`Result` soportados, consumidores `unwrap`/`unwrap_or`/`ok`/`ok_or` con payload gestionado, `Result` escalar de parseo con `match`/consultas, `read_file`/`write_file` con resultados administrados y errores de archivo comprobados, `try`, `try catch` inline, handlers globales, aliases locales y handlers locales capturados compatibles, `map`/`map_err`/`then` de `Result`, `Option.map`/`then` escalar/String, records concretos con campos anidados, arrays numéricos escalares con constructores 1D–3D y `Array<Quantity<D>>` en parámetros, indexación, `unit()`/`values()`, aritmética elemento a elemento, comparaciones, reducciones, cortes por rango, conversiones y `to_list` con la etiqueta de unidad preservada; `Figure.unit_line`/`unit_scatter` sobre `Quantity` ya cruzan IR/C con paridad, emisión WASI y cero fugas nativas, mientras las conversiones desde listas con unidad preservada ya están cubiertas, iteradores de records concretos cuyo elemento sea un payload soportado y cuyo `next` esté registrado, canales con `send`/`close`/`receive` y `for` sobre `Option<T>`, `select(List<Channel<T>>)` sobre payloads soportados, `spawn {}` con CFG soportado, capturas inmutables, closures capturados con entorno y destructor, incluida la captura de `List<String>` por closure y tarea, `ClosureCall`, `Task.join()`, `Task.cancel()` y `yield()`, listas escalares/String/de cantidades, operaciones hash escalares, wrappers de una capa sobre `List`/`Map`/`Set`, wrappers `Option`/`Result` anidados con `match` y builtins portables de proceso/rutas (`args`, `env`, `cwd`, `path_join`, `file_exists`, `clone`, `drop`); los cambios de forma complejos y los agregados anidados siguen en HIR/AST, además de iteradores genéricos/indirectos, tareas anidadas o scopes, handlers locales no lineales y consumidores complejos que aún no reemplazan el backend C completo |
| Ownership/último uso | `--ownership-report`, `--ownership-check` y `--ownership-ir`; la IR ya inserta y consume retain/release lineal para `String`, arrays numéricos escalares y sus métodos (incluidas las listas de forma de `reshape`/`sum_axis`), `Result` con payload `String` (incluido `Result<Void, String>`), records concretos, `Option<Record>`, listas escalares/String (incluida la lista fresca de `args()`), mapas/conjuntos escalares, incluidos mapas y sets en campos de records y `Option<String>` (incluido el valor fresco de `env()`), con transferencia en `Phi` simples y liberación de `Phi` de bucle en backedges probados; `clone`/`drop` tienen lowering explícito en IR, los entornos de tareas retienen también cada `Channel<T>` capturado, los buffers temporales de `split/lines` transfieren y liberan sus strings, `Result` libera condicionalmente `value`/`error`, y `unwrap`/`unwrap_or`/`ok`/`ok_or` retienen payloads extraídos o fallbacks antes de la liberación del wrapper; la ruta AST conserva la misma regla para temporales frescos en llamadas genéricas, `print` y acceso a campos; `Option` escalar es por valor, mientras llamadas transferentes no lineales, agregados complejos, scopes y escapes siguen conservadores |
| Biblioteca estándar | Incluye `std.math`, `std.lists`, `std.strings` (incluidos `trim`, `split`, `lines`, `is_blank`, `format_text`, `format_float`, `char_at`, `slice` y `codepoint`), `std.time` (calendario gregoriano determinista, validación, ordinales, día de semana, ISO y `Result` de parseo), `std.json` (DOM, parser/serializer estricto y Unicode), `std.args`, `std.env`, `std.maps` (consultas genéricas de `Map<K,V>` con `Hash + Eq`), `std.viz`, `std.numeric` (raíces, cuadratura, interpolación, ODEs `rk4`/`rk45`, FFT, e integrales/derivadas/interpolación con unidades sobre `Array<Quantity<D>>`; documento 24) y el API experimental `std.measurements` (documento 25), que ya proyecta series `List<Measurement<Float>>` a valores e incertidumbres para `std.viz.errorbars`; red, métodos implícitos para sistemas rígidos, incertidumbre sobre `Quantity`/arrays y optimización multivariable siguen pendientes |
| Mensajes de error de E/S | `strerror` ≠ texto de Rust (difieren entre backends) |
| Unidades | `as` convierte a unidades compuestas (`v as km/h`) y comprueba la dimensión (E1026); `*`/`/` producen unidades canónicas (`kg*m^2/s^2`, `90 km/h * 30 min` → `45 km`); catálogo con N, J, W, Pa, Hz, V… y dimensiones con nombre (`Energy`, `Velocity`); `q.value()`/`q.unit()`. `Array<Quantity<D>>` (una unidad por array, aritmética elemento a elemento, reducciones con unidad, `as` sobre arrays, paridad nativa). `dimension`/`unit`/`define` declarados por el programa (registrados antes de analizar expresiones, con tabla nativa). Los puntos de temperatura escalares usan `temperature_point(value, scale)` con `K`, `degC` y `degF`, mientras `K` conserva su papel de intervalo lineal; hay paridad intérprete/nativo/WASI y se rechaza aritmética de puntos inválida. `List<TemperaturePoint>` (construcción, índice, iteración, conversión por elemento y diferencias) baja a IR sin fallback AST con paridad intérprete/nativo/WASI y `live_allocations=0`. Pendiente: `Array<T>` numérico de puntos, propagación de incertidumbre afín en `Measurement<TemperaturePoint>`, unidades afines definidas por el usuario y prefijos automáticos |
| Visualización | `std.viz` 0.1 (documento 23): marcas 2D, `quiver` y `streamplot` con campos vectoriales muestreados, boxplots agrupados con cuartiles y bigotes, violines KDE gaussianos, hexbin 2D, `contourf` con bandas rellenas, heatmap/contornos, superficies/trayectorias/nubes 3D, campos vectoriales 3D muestreados con flechas, cortes ortogonales XY/XZ/YZ e isosuperficies de `Array<Float>` 3D, layouts y ejes con unidades, SVG determinista idéntico en intérprete, nativo y WASM, tablas formateadas (`viz.table`) con filas/columnas marcadas, tooltips y resaltado al pasar el ratón sin scripts, filtro y ordenamiento en el explorador web, selección enlazada entre puntos y filas con marcadores deterministas, contratos `.bind(channel, event)` para `hover`, `focus` y `select` entre paneles, leyendas con identificadores estables y controles accesibles para ocultar/mostrar series, inspección con crosshair y lectura de tooltips en el explorador, barras de error alimentadas por series de `std.measurements`, animaciones por fotogramas (`viz.animate`) y de movimiento continuo (`moving_point`, `rod`, `morph`; SMIL dentro del SVG) con control de velocidad, ciclos finitos y modo `prefers-reduced-motion`, vídeo y controles temporales en la web, parámetros numéricos declarativos que reescriben asignaciones y vuelven a ejecutar Ostrin en WASM, cámara 3D interactiva que vuelve a ejecutar `.view(...)` en WASM, exportación WebM y MP4 mediante `MediaRecorder` cuando el navegador expone el códec, ambos con calidad 1×/2×, GIF con paleta/LZW y comentario de procedencia, descarga SVG/PNG 2×, HTML interactivo autocontenido con zoom, desplazamiento y crosshair, y vista de impresión PDF vectorial con tamaño de página y procedencia cuando el navegador lo permite, y procedencia reproducible (`source-hash`, `data-hash`, `seed`, `compiler`) embebida en SVG para figuras, tablas y escenas 3D y visible en la galería. Pendiente: `Array<Measurement<T>>`, render volumétrico completo, codecs adicionales y WebGPU; la galería nativa deja ~300 asignaciones vivas al salir (textos de unidades de cantidades), la salida es correcta |
| `Result<Void,E>` | Campo de valor de relleno (`char`) en C |
| Migración HIR/IR | HIR cubre escalares, records, enums/match, Option/Result, colecciones, cierres y formas genéricas; la IR/C ya emite instancias concretas soportadas de funciones y métodos genéricos (incluidos casos recursivos), `Array<Quantity<D>>` en parámetros, indexación y conversión desde listas con etiqueta de unidad, closures anidadas con capturas transitivas y ownership de entornos, con paridad y leak-check; records/enums genéricos aplicados, aritmética de arrays con unidades y retornos complejos conservan el fallback verificado |
| Paquetes | `--project` usa `entry`; resolución transitiva de manifiestos con alias globales sin colisión; lockfiles deterministas con rutas relativas, versión y SHA-256 de `ostrin.toml`/fuentes `.ostrin`; Git solo mediante `--fetch`, con caché local y commit resuelto; builds normales reutilizan y validan el lock, `--locked` lo exige; sin registro remoto |
| Rendimiento del intérprete | Tree‑walking simple; sin optimizaciones |
| `newlines.ostrin`, `advanced.ostrin` | Son muestras de sintaxis, no programas ejecutables |
| CI | Linux, macOS y Windows; incluye las pruebas diferenciales intérprete↔nativo, `cargo fmt --check` y Clippy `suspicious`; `security.yml` audita `Cargo.lock`, `codeql.yml` analiza Rust, `sanitizers.yml` ejecuta nativo/diferencial con AddressSanitizer + UBSan en Linux y `coverage.yml` genera un resumen y un artefacto LCOV reproducibles (Rust 1.98.1, cargo-llvm-cov 0.9.1) bajo demanda/semanal; el backend nativo enlaza `libm` explícitamente en Unix para paquetes con `sqrt`/`round` |
| Distribución | El tag público [`v0.2.0`](https://github.com/sircalch/Ostrin/releases/tag/v0.2.0) apunta a `29c24c0` y publicó archivos Linux x86_64, macOS ARM64, Windows x64 y WASI Preview 1 con SHA-256 propios. El [workflow de release](https://github.com/sircalch/Ostrin/actions/runs/38815035506) validó empaquetado, extracción y smoke tests desde ese tag; la matriz WASI de la release cubrió 28 programas. Los scripts de instalación Unix/PowerShell verifican checksum y versión. Playground de navegador sobre el compilador WASM; canales externos y registry público siguen pendientes. |

Deuda técnica notable: `codegen.rs` y `typeck/mod.rs` son archivos muy grandes y
convendría dividirlos; el backend nativo ya consume los tipos del checker y los ejemplos medidos suman **8 788 funciones generadas desde IR, 46 desde HIR y 0 en fallback AST**, con un trinquete
que impide que el fallback aumente sin justificación; los métodos de records y enums concretos
entran ahora en IR/C cuando sus campos y ownership son compatibles, mientras los records recursivos
conservan el fallback verificado; las familias migradas incluyen escalares,
`String` (incluidos `char_at`, `slice`, `codepoint`, `hash(String)` y el builtin `format`), `std.strings::format_text`, `std.viz::uid`, el recorrido IR de `std.viz::render`, `Complex` (con sustitución de `Self`), `List<String>.join` y `parse_csv` sobre `List<List<String>>`, conversiones numéricas comprobadas,
records concretos, `Option<Record>`, `List<T>` escalar, `Map`/`Set` escalares, `Option`
escalar/String y patrones `Some/None`, `Float32`, enteros de ancho fijo, records, enums, `match`,
`Option`/`Result`, listas/colecciones, cierres, instancias concretas de genéricos, records/enums
aplicados y métodos genéricos centrales, módulo `hir_c`); el resto sigue por el AST;
ver documento 20 y secciones 123–133 de `CONTEXTO_PROYECTO.md`);
Las claves/elementos compuestos ya pueden usar el índice interno cuando su contrato `Hash`/`Eq`
es compatible; si contienen estado mutable se reindexan antes de buscar y los comparadores
personalizados conservan el fallback lineal. El checker exige ahora `Hash + Eq` de forma estática
para `Map`/`Set`, también dentro de colecciones anidadas y bounds genéricos.

---

## 7. Opciones de avance

Ordenadas por mi recomendación (valor / riesgo). Cada una es independiente.

### A. Cerrar la semántica del backend nativo (corto plazo)
1. **Retirar progresivamente el fallback AST**: métodos genéricos complejos y formas restantes; mantener la resolución de llamadas anidadas, los records/enums aplicados y las identidades de impl como base.
2. **Retirada progresiva del fallback AST**: conservar solo familias aún no migradas.
3. **Gestión de memoria**: convertir el registro global en ownership real: tipos con destructor, conteo/borrows y liberación por último uso.
4. **`==` estructural** para `List/Option/Map` — **cerrado en la IR** para `List`/`Map`/`Set` y wrappers `Option`/`Result` soportados, con paridad y leak-check; queda fuera la semántica matricial elemento a elemento de `Array`.
6. Reutilizar el checker: que `typeck` entregue tipos resueltos al codegen y eliminar la
   reinferencia (reduce errores y abre optimizaciones).

### B. Paralelismo nativo (medio plazo, requiere runtime)
El primer bloque ya está implementado detrás de `--native-threads`: hilos del sistema
operativo, mutexes/condiciones y canales bloqueantes, sin romper E1100/E1101 ni la paridad
determinista por defecto. `select(List<Channel<T>>)` ya está cerrado con prioridad
 determinista y polling no bloqueante; `Task.cancel()` cubre la transición segura de
tareas pendientes, propaga cancelación a los grupos activos de `spawn_scope` y consume
las solicitudes de tareas `Running` en checkpoints cooperativos. Las esperas vacías de
 canal en `--native-threads` usan ahora una condición temporizada: liberan el mutex,
 alcanzan el checkpoint y solo después vuelven a esperar, por lo que una tarea cancelada
 no queda dormida indefinidamente. `read_file`/`write_file` aplican la misma política
 mediante workers nativos desacoplados: la tarea cancelada deja de esperar mientras el
 worker termina la llamada libc y libera su solicitud. La frontera restante es la E/S
 externa sin worker (red), la semántica equivalente para WASI/cooperativo y la
 administración global de recursos de I/O de más larga duración.

### C. Biblioteca estándar y ecosistema
Cadenas (split/trim/format), fechas, JSON, argumentos y entorno, `HashMap` real y formateo
configurable de floats ya están implementados en un `std` escrito en Ostrin y compilable por ambos
backends. El bloque JSON, `std.maps` y `std.strings.format_float` están verificados; después:
red y paquetes con registro (con consentimiento explícito del usuario para la red).

### D. Experiencia de desarrollador
El formateador oficial (`ostrinc --fmt`) y el runner de pruebas (`ostrinc --test`) ya están
implementados y cubiertos por pruebas de integración. Quedan documentación generada, acciones
de código en LSP (quick fixes), inlay hints, publicación de la extensión en el Marketplace y
canales de distribución adicionales (la release `v0.2.0`, la CI con matriz y los instaladores ya existen).

### E. Backends adicionales
El compilador, un programa Ostrin independiente y un proyecto con dependencia `path` ya se
construyen como `wasm32-wasip1` mediante el workflow WASI, con toolchain fijado, ejecución bajo
Node WASI y checksums reproducibles. La matriz de trece programas también compila y ejecuta un
contrato real de `args`/`env`, E/S de archivos, ownership gestionado y consumidores anidados
`Option`/`Result`; un script único captura stdout/stderr,
compara salidas exactas y limpia los artefactos temporales. La compilación usa el triple vigente
`wasm32-wasip1`, mantiene el alias CLI histórico y exige un host con WebAssembly exception
handling para la cancelación cooperativa basada en SJLJ. El hash de punteros y sus shifts están
verificados también para el ancho de 32 bits de WASI. El backend de programas conserva C
como representación intermedia y su runtime cooperativo separa los headers y primitivas de
`--native-threads`; la emisión local verifica que ningún programa WASI habilita hilos nativos.
El playground de navegador ya ejecuta el compilador WASM; la siguiente frontera es aislar más
contratos de plataforma antes de LLVM IR.

### F. Calidad y confianza
Fuzzing del lexer/parser/checker/HIR/IR y las fronteras `--native-type-report`/`--emit-c`
mediante fuentes mutadas, además de pruebas diferenciales
automáticas intérprete↔nativo sobre programas generados escalares y con ownership
(`Option`/`Result`) ya se ejecutan en la suite; `OSTRIN_FUZZ_ROUNDS` permite ampliar las
iteraciones. `--native-type-report` y la prueba diferencial ya miden la cobertura del backend
por archivo fuente y verifican la suma contra el total global. El siguiente incremento añade
casos de compilación nativa y divergencia semántica sobre las mutaciones válidas antes de
retirar más fallback AST; la cobertura ya deja resumen y LCOV por commit en Actions, y
`benchmarks.yml` conserva por commit las medianas de cargas escalares, arrays,
cantidades, métodos numéricos, álgebra lineal densa, álgebra compleja y visualización SVG
para intérprete y nativo. `website/benchmarks.html` publica el registro con commit,
entorno, iteraciones y hashes de salida; las comparaciones históricas y externas siguen
pendientes y no se presentan como resultados actuales.

La matriz de compilación ejecuta además ambos generadores diferenciales con ocho semillas
por generador en cada sistema operativo; el job de AddressSanitizer repite ese corpus con
dieciséis semillas y `--leak-check`. El valor local continúa siendo cuatro semillas salvo
que se defina `OSTRIN_FUZZ_SEEDS`, de modo que el gate ampliado queda explícito y reproducible.

### G. Producto
**Homepage 3.0 (2026-09-24).** La portada muestra el estado de la release derivado de
`CHANGELOG.md`, un Scientific Lab de doce demos (Plot, Linear Algebra, Complex, Statistics, Monte Carlo,
Autodiff, Units, Data, Concurrency) que ejecutan programas de `examples/` con `ostrinc.wasm`
en el navegador —incluidos proyectos multiarchivo con los paquetes `plot` y `autodiff`—, la
etapa source → HIR → IR → C de una función real, y tarjetas de capacidades con enlaces a su
evidencia. `scripts/lab-data.mjs` registra las salidas con el mismo WASM y su modo check falla
ante cualquier deriva; `website-check.mjs` valida evidencias, enlaces al repositorio y claims de
release. La documentación se separa en Learn, Reference, Guides, Examples y Cookbook.

El sitio web y el playground real WASM ya están publicados; la primera base de descubrimiento
añade SEO técnico, cifras centralizadas, una demo viva en la portada y enlaces compartibles. El
Scientific Lab ahora guarda en la URL la pestaña activa y sus parámetros numéricos: un enlace
copiado puede reconstruir el mismo experimento sin servidor ni estado oculto, y el botón Atrás
restaura la configuración anterior.
El catálogo ya tiene demos live para cantidades, biblioteca estándar, records/enums y concurrencia,
con Run/Check/Reset/Copy sobre el mismo módulo WASM. CI valida ahora enlaces, metadata, sitemap,
robots, el artefacto WASM generado por Pages y la metadata generada de versión/métricas. `showcase.html` expone programas source-backed de
cantidades, tablas, SVG y autodiff; `community.html` y las plantillas de GitHub preparan la
contribución sin inventar canales externos. `docs.html` añade una ruta guiada de 14 pasos con
enlaces a fuentes, referencia, playground y showcase; los pasos distinguen `available` de `early`
sin prometer capacidades no implementadas. El playground y sus live examples renderizan ahora
diagnósticos JSON reales con código, ubicación, severidad y mensaje, y seleccionan la línea
diagnosticada en el editor. La versión y las métricas públicas ahora salen de
`scripts/site-facts.mjs`/`website/site-data.js`, con una comprobación de frescura en CI. Siguiente:
el panel público de benchmarks debe crecer con histórico por commit sin mezclar entornos ni
convertir ratios locales en comparaciones entre lenguajes. El explorador Viz ofrece además
exportación MP4 cuando `MediaRecorder` expone un códec H.264 compatible; en navegadores WebM-only
el control queda deshabilitado con un motivo explícito y se conserva WebM/GIF como ruta portable.
La demo Measurements muestra el API experimental de `std.measurements`: el ejemplo escalar conserva su paridad intérprete/nativo; la forma `Measurement<Quantity<D>>` muestra en WASM constructores explícitos para estados exactos, desconocidos y con fuentes, suma correlacionada, producto dimensional, incertidumbre coherente y cocientes de dimensiones iguales y distintas. Hay pruebas nativas de humo para operaciones seleccionadas, con salida coincidente, emisión C para WASI y `live_allocations=0`; sus cuerpos `main` bajan por IR con cero fallbacks AST y cero divergencias de tipos en los casos medidos. Esto no acredita lowering tipado completo ni ownership general. La ruta directa que instancia `div_quantity` para dimensiones iguales continúa como frontera nativa explícita. Los constructores exacto/desconocido y el constructor con fuente rechazan nominales no finitos tanto en la unidad declarada como en la unidad coherente; la incertidumbre también valida records construidos directamente. `from_source` separa la identidad estable de la etiqueta; `standard` conserva la compatibilidad usando la etiqueta como identidad. La figura de barras de error de la galería proyecta cinco mediciones a `std.viz.errorbars`. Ownership/ABI nativos generales de cantidades y operaciones numéricas de arrays. `Array<Measurement<Float>>` ya tiene un perfil estructural verificable para construcción, indexación, slicing y `to_list`, con paridad, emisión WASI y cero fugas; el perfil escalar denso de covarianza está implementado experimentalmente; covarianza dimensional/de arrays, Monte Carlo y cobertura permanecen pendientes.
La regresión visual automatizada ya cubre seis superficies públicas en desktop/tablet/móvil y siete
figuras representativas; sus baselines Chromium para Windows y Ubuntu 24.04 se comparan en Pages CI.
Queda pendiente la auditoría completa con lector de pantalla y continuar mejorando la arquitectura
de información según evidencia de uso.
### H. Distribución y reconocimiento en GitHub

**Objetivo:** subir la definición de Ostrin al proyecto oficial
[`github/linguist`](https://github.com/github-linguist/linguist) para que GitHub reconozca
los archivos `.ostrin` y los muestre como Ostrin en el mapa de lenguajes.

El trabajo se cierra con cuatro evidencias, en este orden:

1. uso público distribuido suficiente y licencias trazables para las muestras;
2. entrada `languages.yml`, gramática TextMate, muestras representativas y validación local
   con `github-linguist`;
3. propuesta upstream aceptada y publicada en una versión de Linguist;
4. verificación en GitHub de la clasificación de `.ostrin`, seguida de la actualización de
   la release, el sitio y [`docs/linguist.md`](docs/linguist.md).

El borrador, el requisito de uso público y el procedimiento reproducible ya están documentados
en [`docs/linguist.md`](docs/linguist.md), y el snapshot ejecutable de búsqueda pública queda
registrado en [`docs/linguist-usage.md`](docs/linguist-usage.md). Hasta completar los puntos 1–3
no se añadirá una regla local de `.gitattributes` que pueda aparentar reconocimiento oficial.

**Presencia, adopción y distribución (trabajo previo a Linguist).** La calidad del sitio no
sustituye la adopción independiente; por eso el plan mantiene un frente explícito para:

- publicar la extensión de VS Code y mejorar instaladores documentados antes de abrir canales
  adicionales como Homebrew, winget, Scoop, Chocolatey o AUR;
- definir un registry de paquetes y plantillas públicas para proyectos científicos, con una guía
  de publicación que permita a usuarios reales crear repositorios propios con `.ostrin`;
- añadir una página de releases y novedades, búsqueda de documentación, casos de estudio y una
  galería de proyectos externos verificables, sin fabricar repositorios ni contar forks;
- convertir cada experimento de Viz en un bundle reproducible descargable con `source.ostrin`,
  datos, figuras, `provenance.json`, manifest, commit, hashes, semilla, parámetros, cámara y
  comando de replay. Las 30 figuras source-backed de la galería ya publican `ostrin.experiment/v0`
  como artefactos con cuatro archivos y hashes calculados; la CI del sitio ejecuta los 30 con
  `ostrinc.wasm` y compara el SVG byte a byte. Los bundles 3D registran además sus parámetros y
  cámara, y los de azar conservan su semilla declarada. `surface`, `lines` y
  `pendulum-calibration` ya añaden cortes ejecutables input-driven: leen `data.json` o
  `parameters.samples` con snapshots y sensibilidad declarados;
  `scripts/experiment-replay.mjs --all` descubre en el registro source-backed y verifica los doce
  bundles R1/R2 en WASI, demostrando que repetir la misma entrada y semilla conserva el SVG y que cambiar la entrada declarada cambia la figura; CI ya no
  mantiene una lista manual de IDs. `surface` y `lines` fueron los primeros cortes R2 porque sus snapshots
  `data.json`, capacidades de filesystem y sensibilidad de parámetros están verificadas; ahora los doce
  cortes input-driven reclaman R2, los nueve de azar sembrado conservan su evidencia R1 y el checkout local mantiene R3 pendiente. Website CI 38162721694 produjo evidencia host-bound 29/29 en aquel corte histórico. `histogram` fue el primer corte
  R1, `boxplot` el segundo, `scatter-fit` el tercero, `violin` el cuarto, `hexbin` el quinto, `bars` el sexto, `point-cloud` el séptimo, `fft` el octavo y `dashboard` el noveno: los nueve consumen `seed` desde `data.json`, registran
  algoritmo/versión/partición; el replay repite la misma semilla para exigir determinismo y después cambia la semilla para exigir una figura distinta.
  Los manifiestos de figura ya serializan el estado vivo seleccionado desde el explorador
  (parámetros, cámara 3D opcional y URL compartible), y la galería ofrece una cita BibTeX con
  metadatos de fuente y versión. Los bundles que invocan `rng(seed)` ya incluyen evidencia
  source-backed del contrato `ostrin.rng/v1` (xoshiro256**, splitmix64, Marsaglia polar y
  `detmath::ln`) con hashes de las implementaciones intérprete/nativa; `histogram`, `boxplot`,
  `scatter-fit`, `violin`, `hexbin`, `bars`, `point-cloud`, `fft` y `dashboard` ya conservan esa evidencia R1 dentro de sus contratos input-driven R2 y la sensibilidad de semilla
  verificada en CI.
  Los nueve experimentos de galería que consumen `rng(seed)` ya tienen el comando de replay y
  la sensibilidad de semilla verificados como evidencia R1 dentro de R2. Los dieciocho bundles restantes conservan R0 por
  ser deterministas o no declarar todavía una sensibilidad de entradas compatible. El documento 26
  define el alcance exacto del replay y exige tolerancias abs/rel por métrica antes de comparar plataformas;
  los runtime snapshots declaran que esa comparación aún no se ejecuta. Los 30 bundles ya incluyen un
  resumen normalizado del reporte experimental y conservador de efectos del compilador, con hashes del
  analizador. Falta capturar metadatos del host, registrar tolerancias aplicadas en resultados comparativos,
  extender el contrato input-driven a más fixtures y conservar R3 como pendiente;
- publicar benchmarks históricos por commit y métricas de adopción solo con una política de
  privacidad clara. Estas evidencias alimentan después el snapshot de Linguist y la propuesta
  upstream, pero no se presentan como adopción hasta que existan usuarios y proyectos externos.

---

## 8. Ruta sugerida

| Fase | Contenido | Resultado |
|---|---|---|
| **1** (1–2 semanas) | A.1–A.4 + F (diferenciales) | Nativo semánticamente equivalente al intérprete |
| **2** | C básico + D (`fmt`, `test`, CI) | Lenguaje usable para programas reales pequeños |
| **3** | A.2, A.5 + gestión de memoria | Backend nativo robusto y eficiente |
| **4** | B (concurrencia real) | Cumple la promesa de «concurrencia segura por defecto» |
| **5** | E (WASM) + G (playground) | Difusión |
| **6** | Definición upstream para GitHub Linguist, validación local y clasificación de `.ostrin` tras la aceptación | Ostrin visible como lenguaje en GitHub |

El corte de trabajo del 2026-10-08 inició la fase de calidad, corrección científica,
reproducibilidad y usabilidad externa. La auditoría inicial de ramas quedó cerrada (§0): los refs remotos obsoletos y ramas
locales limpias/fusionadas se retiraron; se preservaron los checkouts con cambios y los commits
únicos aún no integrados. GitHub elimina nuevas ramas al fusionar. La matriz inicial de ownership
por tipo y contexto está en [`docs/ownership-matrix.md`](docs/ownership-matrix.md). Se cerró una
ruta HIR para enums gestionados dentro de `Result` y una primera ruta IR/C para `Message::Text(String)`
seleccionado en un `Phi` de ramas. La regresión fuerza IR (`ir=3, hir=0, ast=0`), comprueba paridad,
`live_allocations=0` y emite los dispatchers tipados para WASI. La captura de enum por closure
también cruza IR con paridad, destructor del entorno, cero asignaciones vivas y emisión de C WASI;
la captura diferida por tarea también cruza IR y pasa con scheduler cooperativo y `--native-threads`.
Las pruebas focales de branch `Phi`, loop `Phi`, closure, captura y cancelación de tarea pasan bajo ASan y UBSan en WSL. El smoke
matrix runtime de 23 programas compila y ejecuta con Node WASI y wasi-sdk 34 (run
[38347316359](https://github.com/sircalch/Ostrin/actions/runs/38347316359)), incluyendo las
capturas y cancelación de tareas con payload gestionado. Para ello, el driver WASI enlaza `libsetjmp` de wasi-libc, que
resuelve los símbolos generados por SJLJ. La suite completa de 327 pruebas de integración pasa en Windows. El
corte anterior de 282 ejemplos pasó completo bajo ASan y UBSan; las
cuatro regresiones de enums gestionados pasan focalmente bajo ASan y UBSan. La prueba
`native_ir_nested_wrappers_preserve_recursive_ownership` ahora fuerza una lista de
`Result<Option<Result<Option<String>,String>>,String>` por IR, la modifica en un loop con errores
en capas distintas y comprueba paridad, `live_allocations=0` y el destructor recursivo emitido para
WASI. Su ejecución en ASan/UBSan queda incluida en los jobs de sanitizer; el run 38112752608 terminó correctamente. El siguiente bloque técnico sigue siendo cerrar otros riesgos altos en agregados, escapes, `Phi`, closures y
tareas. Después se
amplía el camino HIR/IR de forma segura, sin sacrificar semántica ni memoria. Tras publicar
`v0.2.0`, siguen la generalización de R1/R2, el cierre verificable de R3, la inferencia estática de
efectos, `Measurement<T>` con cantidades/arreglos/covarianza, la validación numérica y la auditoría
de accesibilidad y arquitectura web. La evidencia numérica vigente y sus límites se consultan en
[`validation/quality-scorecard.json`](validation/quality-scorecard.json), sus reportes enlazados y los
workflows correspondientes; este párrafo no sustituye sus resultados por plataforma.
El gate de evidencia de [`v0.2.0`](docs/release-readiness-v0.2.json) conserva sus 12 criterios
`READY` para el alcance declarado; el inventario histórico de esa release es 7.198 IR + 41 HIR, con cero fallbacks
AST. El inventario de desarrollo indicado arriba es independiente de esa release congelada. El manifiesto distingue la revisión fuente `d0abbad` de los binarios RC, la revisión fija
de evidencia `aaa9f16` y el tag público `v0.2.0`, que apunta al commit fuente final `29c24c0`.
Los artefactos publicados se reconstruyeron desde ese tag y tienen hashes propios; los hashes
del RC no se reutilizaron. La procedencia, los checksums reales, la instalación, compatibilidad,
limitaciones e instrucciones de rollback están en
[`docs/releases/v0.2.0-publication.md`](docs/releases/v0.2.0-publication.md).
La clasificación de Ostrin por GitHub Linguist y el crecimiento del ecosistema dependen de
evidencia de uso externo y validación upstream. GPU, autodiff inverso, registry público y red
permanecen fuera de la etapa inmediata.
El scorecard verificable de calidad se genera con [`scripts/quality-scorecard.mjs`](scripts/quality-scorecard.mjs)
y queda en [`validation/quality-scorecard.json`](validation/quality-scorecard.json); reúne pruebas marcadas,
la frontera HIR/IR/AST, ownership, niveles R0–R3, readiness y presencia de artefactos de validación.
La página pública [`website/status.html`](website/status.html) presenta esas dimensiones por separado,
con `status-data.js` generado desde el scorecard y sin convertirlas en una calificación agregada.
El snapshot externo de Linguist queda en [`validation/linguist-usage.json`](validation/linguist-usage.json):
la preparación local está lista, pero la consulta actual encuentra 0 archivos públicos `.ostrin` y
mantiene pendiente cualquier PR upstream.

---

## 9. Cómo verificar el estado

```powershell
cd compiler
    cargo test                                   # 6 diferenciales + 681 de integración + 43 unitarias
cargo run -- --run ..\examples\physics.ostrin
cargo run -- --compile ..\examples\collections.ostrin
cd ..
node scripts/project-plan-check.mjs              # ratchets y límites públicos del plan
node scripts/quality-scorecard.mjs --write        # snapshot verificable de calidad y release readiness
node scripts/status-page.mjs --write              # datos generados para el dashboard público
node scripts/linguist-usage-report.mjs --json --output validation/linguist-usage.json
node --test scripts/project-plan-check.test.mjs
node scripts/quantity-ownership-check.mjs        # frontera de ownership de Quantity
node --test scripts/quantity-ownership-check.test.mjs
```

Ejemplos nativos dedicados: `native_*.ostrin` (records, métodos, enums, genéricos,
dyn, listas, closures, option, result, unidades, display, derive, args nombrados,
colecciones, trait defaults, métodos genéricos, builtins, concurrencia).

\r\n

### Medición del inventario de desarrollo y fases M1

El inventario completo se volvió a ejecutar en Windows y Linux: 8.788 IR + 46 HIR,
0 AST y 0 divergencias, con 245 módulos fuente medidos. El conteo agrega los
módulos estándar por cada ejemplo que los importa; el aumento frente al mínimo
anterior no representa esa cantidad de capacidades nuevas ni código único.
El péndulo separa carga, análisis, reporte y renderizado mediante un resultado
con arrays/listas y cantidades de aceleración. Sus cuerpos propios son
9 IR + 2 HIR, sin AST. El profiler externo Linux/GCC registra las fronteras y un
control sin instrumentación; sus observaciones internas incluyen el coste de la
instrumentación. El overhead de Measurement y el tiempo puro del loader siguen
sin aislarse. Los PR de desarrollo y los gates M1 siguen pendientes de integración.

La entrada M1 usa ahora las mismas dos listas JSON que el oráculo independiente,
sin doce campos escalares espejo ni un contador de seis filas en el código.
Acepta 3–31 pares y verifica el límite del perfil de covarianza de 64 fuentes;
el caso analítico de tres filas produce g=π². Se eliminó un helper IR obsoleto:
la reducción del inventario en un cuerpo no representa un aumento de fallback.
