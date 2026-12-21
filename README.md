![Build Status](https://github.com/nemasu/puddle-farm/actions/workflows/rust.yml/badge.svg)
![Frontend Status](https://github.com/nemasu/puddle-farm/actions/workflows/frontend.yml/badge.svg)

# Puddle Farm
### About
This project is aimed to become a replacement for [Rating Update](https://github.com/nemasu/rating-update).

It is currently being hosted at [Puddle.farm](https://puddle.farm)

### Requirements
- Rust (cargo)
- Postgres
- Node.js
- Steam

### Major Changes from Rating Update
- Rocket 0.5 => Axum
- Sqlite3 => Postgres with Diesel ORM
- Handlebars (the templated frontend) => React
- Tracks official rating.
- PostgreSQL for application data and statistics.


## Getting Started

### Steam
A Steam account that owns GGST needs to be authenticated and the client running.

If you're not using a GUI, use `scripts/startx.sh` to start an Xvfb/x11vnc session and VNC into localhost:0 to log in.

To be able to start on boot, you will need to check "Remember me".

### Backend
#### Postgres
A postgresql server needs to be available, set the DATABASE_URL in your .env file accordingly.

eg. `DATABASE_URL="postgresql://user:password@localhost/puddle_farm"`

#### Diesel
Install diesel_cli, and create the database:
```
cargo install diesel_cli
source .env
diesel --database-url "${DATABASE_URL}" migration run
```

`cargo run` to start the server.

`cargo run pull` polls replays every two minutes and updates stored games and
ratings. It also refreshes hourly player-count history and stores official global,
character, and Legend leaderboard snapshots in PostgreSQL (daily for global and
character rankings, hourly for Legend). Statistics such as popularity and
matchups are calculated from PostgreSQL when requested. Run the API and puller
from the same directory so the API and puller can read the session in
`token.txt`. Start the Steam desktop client before starting the puller. To retry
a paused session after maintenance, touch `token.txt`. Remove it to have the
puller obtain a new session from Steam.

The production timer `puddle-farm-token-renew.timer` renews the GGST token every
24 hours. When a request fails because the session expired or was rejected
(status 3/4 or HTTP 401/403), the running process also requests
`puddle-farm-token-renew.service` automatically (rate-limited to once every 10
minutes). Install `systemd/puddle-farm-token-renew.sudoers` as
`/etc/sudoers.d/puddle-farm-token-renew` (mode 0440) so the puller user can
trigger the root-owned renewal service.

To refresh all leaderboard snapshots once without starting the continuous
puller, run `cargo run -- rankings` while Steam is running and logged in. The
command reuses `token.txt` or obtains a session from Steam if the file is absent.
To refresh only the global leaderboard, run `cargo run -- rankings-global`.
To refresh only the Legend leaderboard, run `cargo run -- rankings-legend`.

#### Development database (Docker, optional)

Requires [Docker](https://www.docker.com/) with Compose. If you don't want to
install Postgres locally, `docker/docker-compose.dev.yml` provides it, plus a
disposable `diesel_cli` container for running migrations (useful on
Windows, where linking `diesel_cli` against `libpq` can be a hassle):

```
docker compose -p puddle-farm-dev -f docker/docker-compose.dev.yml up -d postgres
docker compose -p puddle-farm-dev -f docker/docker-compose.dev.yml run --rm diesel migration run
```

Or use `scripts/seed/reset.sh` to do both from scratch (drops any existing
data/volumes first).

To populate the database with dummy data (players, ratings, and matches) so the
frontend has something to render without running `cargo run pull`, see
`scripts/seed/README.md`.

`cargo run hourly` refreshes the current hourly player-count history once.
`cargo run -- backfill-hourly-players <days>` repairs historical hourly player
counts.

To backfill older ranked replays from the catalog, run
`cargo run -- backfill-replays <start_page> <pages>` with Steam running. Page 0
is the newest replay page and each page holds 127 replays, so pass a start page
beyond the pages the puller already covers to fetch older history. The command
adds missing games without overwriting current player names or latest ratings,
pauses between pages, and can be resumed by running the next range. ArcSys
currently serves pages 0–99 (12,700 recent replays, roughly the most recent
hour); the command stops cleanly when the server reports the end of the
catalog. After backfilling games, run `backfill-hourly-players <days>` if the
hourly player chart should include the recovered period. Manual partition
recovery for the last N minutes is available with
`cargo run -- recover-replays <minutes>`; the puller runs the same partition
recovery automatically whenever a normal pull hits the replay-page limit. `/api/stats`, `/api/popularity`, `/api/matchups`, and `/api/distribution`
query PostgreSQL directly; there is no daily statistics job.

#### Player API

`GET /api/player/{player_id}/{char_id}/history` accepts optional inclusive UTC
dates `from` and `to` in `YYYY-MM-DD` format. Filtering applies before pagination.
An invalid date or reversed range returns HTTP 400.

The player page reads saved avatars and comments from PostgreSQL. Use **Refresh
avatar and comment** to fetch them from GGST. Each player can be refreshed once
every 24 hours, and the previous value is kept if its fetch fails.

To generate a new model.rs:

`diesel_ext -d "Selectable, Insertable, Queryable" > src\models.rs`

Some imports will need to be added to this file again.


### Frontend
To start the front end web server:

```
cd frontend
npm install
npm start
```
---
### Production
Release versions can be built with:

#### Backend:
```
cargo build --release
```

#### Frontend:
```
cd frontend
npm install
npm run build
```

The frontend uses Next.js with a Node.js server. Run `npm run preview` from
`frontend` after building
(default port 3000). SSR reads Rust through `GGST_API_INTERNAL_URL` (default
`http://127.0.0.1:8001`); nginx sends `/api` to Rust and other requests to Next.js.
See `frontend/README.md` for configuration and verification.

There is an nginx configuration example available: `nginx.conf.example`.

### Start on boot
Once it's configured and can run, it is possible to have it start on boot.

Edit the user and paths in the service files, and then copy them:

```
sudo cp systemd/* /etc/systemd/system/
sudo systemctl enable pf-x.service
sudo systemctl enable pf-web.service
sudo systemctl enable pf-pull.service
sudo systemctl enable pf-frontend.service

sudo systemctl enable nginx.service
```

Steam needs to automatically log into a user when it starts for this to work.
