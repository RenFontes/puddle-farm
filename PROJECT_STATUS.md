# Puddle Farm — resumen y estado

> Documento de continuidad del proyecto. Actualizar la sección de estado y las decisiones cuando cambie el trabajo relevante. Última actualización: 2026-12-17.

## Qué hace el proyecto

Puddle Farm consulta los servicios de Guilty Gear STRIVE mediante un puller autenticado con Steam, guarda partidas y datos de jugadores y los ofrece por una API Rust/Axum a un sitio Next.js. El frontend no consulta Steam directamente. Actualmente el backend usa PostgreSQL como base de datos principal y Redis para snapshots, estadísticas calculadas y estado temporal.

## Trabajo actual: controles Classic/Nexus

- Los controles llegan en cada replay y se guardan por jugador y partida en `games`; también se conserva el último control observado por jugador y personaje en `player_ratings`.
- Las API devuelven el control conocido y las insignias Classic/Nexus están integradas en las vistas ladder y classic, incluidos historial, perfil y rankings. Los valores desconocidos no muestran insignia.
- La migración de esta funcionalidad quedó consolidada en una migración reversible.
- El usuario decidió mantener esta implementación en su fork para alojarla allí, aunque el mantenedor del repositorio original expresó preferencia por no asociar el control al rating/rango.

## Estado del repositorio

- Rama local: `feature/control-type-badges`, último commit confirmado `96732b4`.
- El último estado remoto verificado puso tanto `fork/feature/control-type-badges` como `fork/master` en `96732b4`. No se verificó en esta actualización el estado actual del PR #63 contra el repositorio original.
- La suite reportada antes de consolidar la migración fue de 61 pruebas aprobadas y 4 ignoradas. Después de esa consolidación solo se reportó `git diff --check`; no se volvió a ejecutar la suite.
- El árbol de trabajo verificado tiene tres archivos modificados ajenos a esta tarea (`frontend/next-env.d.ts`, `frontend/package-lock.json`, `src/ggst_api.rs`) y cuatro archivos `.idea` sin seguimiento. Mantenerlos fuera de commits que no les correspondan.
- En una ejecución local anterior se levantaron PostgreSQL y Redis con datos en `D:\puddle-data`, además del backend y frontend de desarrollo. No se comprobó en esta actualización si esos servicios siguen activos.

## Redis: qué hace y opciones

Redis no es la fuente canónica de partidas, pero tampoco es solo una caché descartable. El puller publica los rankings globales, por personaje y Legend; conserva marcas de actualización y backoff para reintentos; los trabajos de estadísticas publican contadores, popularidad, matchups y distribución; además se usa para el heartbeat del puller y el límite temporal de sincronización de rating. Varios endpoints leen esos valores.

### Opciones recomendadas

1. **Conservar Redis.** Es la opción de menor riesgo y requiere menos cambios. Conviene si el hosting ya ofrece Redis o si sus datos de memoria resultan pequeños; aquí no se midió el consumo real del servidor.
2. **Quitar Redis y usar PostgreSQL como único almacén.** Es una opción razonable para un servidor sencillo que ya necesita PostgreSQL. El trabajo es de tamaño medio: persistir snapshots y marcas en tablas, guardar las estadísticas calculadas en PostgreSQL, reemplazar el límite temporal y el heartbeat, y mantener publicaciones atómicas para que un fallo al actualizar no borre un ranking válido. Es preferible conservar los cálculos periódicos y no recalcular estadísticas pesadas en cada petición.
3. **Añadir SQLite solo como reemplazo de Redis.** No es recomendable: dejaría dos bases de datos (PostgreSQL y SQLite) y no eliminaría la complejidad de operar PostgreSQL. SQLite no ofrece por sí mismo la semántica de Redis; habría que implementar expiración, coordinación y actualizaciones en transacciones.
4. **Reemplazar también PostgreSQL por SQLite.** Sería un proyecto mucho mayor y no parece justificado por el tamaño del sitio. El código usa `AsyncPgConnection`, Diesel con backend PostgreSQL, bloqueos advisory y SQL específico de PostgreSQL (por ejemplo, `generate_series`, intervalos y tipos `TIMESTAMPTZ`/`BYTEA`). Además, la ingesta y los jobs concurrentes tendrían que adaptarse al modelo de escritura de SQLite.

**Recomendación actual:** si el objetivo es reducir servicios en el servidor compartido, evaluar primero quitar Redis y trasladar el estado compartido que hoy guarda a PostgreSQL; conservar PostgreSQL y los trabajos periódicos. Antes de decidir, medir el consumo de memoria real de Redis y el uso de CPU/consultas de PostgreSQL en el servidor destino. No se ha implementado todavía ningún cambio para eliminar Redis.

## Archivos clave para el trabajo con Redis

- `src/main.rs`: estado y pools, creación de conexiones, endpoints de rankings/estadísticas y health check.
- `src/imdb.rs`: lectura y escritura de valores, estadísticas, snapshots, heartbeat y rate limit.
- `src/pull.rs`: sincronización y publicación de rankings, marcas de actualización y backoff.
- `src/stats.rs`: trabajos horarios/diarios; calculan datos desde PostgreSQL y publican resultados en Redis.
- `Cargo.toml`, `README.md`, `docker/docker-compose.dev.yml` y `systemd/`: dependencias e instrucciones de ejecución/despliegue.