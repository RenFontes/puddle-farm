# Puddle Farm — resumen y estado

> Documento de continuidad del proyecto. Actualizarlo cuando cambie el trabajo relevante. Última actualización: 2026-12-17.

## Qué hace el proyecto

Puddle Farm consulta Guilty Gear STRIVE mediante un puller autenticado con Steam, guarda partidas y datos de jugadores en PostgreSQL y los expone mediante una API Rust/Axum para un frontend Next.js. El frontend nunca consulta Steam directamente.

## Estado actual

- Rama de trabajo: `feature/remove-redis`. Los cambios de esta tarea siguen sin commit ni push.
- Redis se retiró como dependencia de ejecución y desarrollo; ya no hay configuración `REDIS_URL`, contenedor Redis ni módulo `src/imdb.rs`.
- PostgreSQL es el único almacén del backend. Las estadísticas se calculan desde SQL al recibir cada solicitud y los rankings oficiales se guardan como snapshots en PostgreSQL.
- Los conteos de jugadores por hora siguen guardándose en la tabla PostgreSQL `hourly_player_counts`; el puller los actualiza al arrancar y cada hora.
- El puller actualiza los rankings globales y por personaje cada 24 horas, y Legend cada hora. `cargo run -- rankings` los actualiza manualmente.
- Se añadió la migración `2026-12-17-130000_store_leaderboards_in_postgres` para guardar snapshots y su fecha; las publicaciones son transaccionales y mantienen los datos anteriores si falla una descarga.

## Consecuencias y seguimiento

- Popularidad, matchups, distribución y estadísticas globales se calculan desde PostgreSQL al recibir cada petición, con índices para los rangos de tiempo y agregados. Las consultas del jugador obtienen todos sus personajes en pocas consultas en vez de repetir consultas por personaje.
- Los rankings globales y por personaje se guardan como snapshots transaccionales en PostgreSQL. La descarga global se limita a las primeras 1.000 entradas, que es el máximo que muestra la paginación del frontend; así se evita recorrer decenas de miles de entradas y provocar rechazos de ArcSys.
- `/api/top`, `/api/top_legend` y `/api/top_char/:char` leen los snapshots desde PostgreSQL; el perfil del jugador recupera `top_global`, `top_char` e `is_legend` desde las tablas de rankings y el historial marca leyendas desde PostgreSQL.
- La salud de ingesta usa la tabla PostgreSQL `ingestion_heartbeat`, que el puller actualiza tras cada ciclo correcto (como antes hacía la clave de Redis). El límite de sincronización de rating sigue activo en memoria (una vez por minuto y jugador).
- La rama sigue sin commit ni push. La base local se comprobó activa y contiene 33.284 partidas y 5.172 jugadores.
- La migración `2026-12-17-130000_store_leaderboards_in_postgres` y la migración adicional `2026-12-17-150000_optimize_queries_and_pull_heartbeat` están aplicadas en la base local. `cargo test` pasa 60 pruebas (3 ignoradas que requieren servicios externos). El backend (puerto 8001) y el frontend (puerto 3000) quedaron levantados.
- Para actualizar rankings manualmente: `cargo run -- rankings` (o `rankings-global` / `rankings-legend`). Si ArcSys rechaza la sesión con status 3, borra `token.txt` con Steam abierto y vuelve a ejecutar el comando para generar una sesión nueva.
- Se añadió `cargo run -- backfill-replays <start_page> <pages>` para recuperar replays recientes que el puller no alcanzó a guardar. Usa la misma ingesta pero sin sobrescribir nombres actuales ni ratings más nuevos, pausa entre páginas y se detiene cuando el catálogo termina. El endpoint de replays de ArcSys actualmente solo sirve las páginas 0–99 (12.700 replays, ~la última hora); no permite recuperar el histórico antiguo de puddle.farm.

## Controles Classic/Nexus

- Los controles se guardan por jugador y partida en `games`; también se conserva el último control observado por jugador y personaje en `player_ratings`.
- Los valores conocidos se exponen en la API y las insignias están integradas en las vistas ladder y classic. Los valores desconocidos no muestran insignia.
- El usuario mantiene esta funcionalidad en su fork para alojarla allí.
