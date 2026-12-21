use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;
use std::time::Duration;

use chrono::Utc;
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Double, Integer, SmallInt},
};
use diesel_async::{AsyncPgConnection, RunQueryDsl};
use serde::Serialize;
use tokio::sync::Mutex;

use crate::CHAR_NAMES;

const UPDATE_TIMESTAMP_FORMAT: &str = "%Y-%m-%d %H:%M:%S";
pub const POPULARITY_CACHE_TTL: Duration = Duration::from_secs(10 * 60);

fn update_timestamp() -> String {
    Utc::now().format(UPDATE_TIMESTAMP_FORMAT).to_string()
}

#[derive(QueryableByName)]
#[diesel(check_for_backend(diesel::pg::Pg))]
struct StatsRow {
    #[diesel(sql_type = BigInt)]
    total_games: i64,
    #[diesel(sql_type = BigInt)]
    one_month_games: i64,
    #[diesel(sql_type = BigInt)]
    one_week_games: i64,
    #[diesel(sql_type = BigInt)]
    one_day_games: i64,
    #[diesel(sql_type = BigInt)]
    one_hour_games: i64,
    #[diesel(sql_type = BigInt)]
    total_players: i64,
    #[diesel(sql_type = BigInt)]
    one_month_players: i64,
    #[diesel(sql_type = BigInt)]
    one_week_players: i64,
    #[diesel(sql_type = BigInt)]
    one_day_players: i64,
    #[diesel(sql_type = BigInt)]
    one_hour_players: i64,
}

pub struct Stats {
    pub timestamp: String,
    pub total_games: i64,
    pub one_month_games: i64,
    pub one_week_games: i64,
    pub one_day_games: i64,
    pub one_hour_games: i64,
    pub total_players: i64,
    pub one_month_players: i64,
    pub one_week_players: i64,
    pub one_day_players: i64,
    pub one_hour_players: i64,
}

pub async fn get_stats(connection: &mut AsyncPgConnection) -> Result<Stats, diesel::result::Error> {
    let counts = diesel::sql_query(
        "WITH game_counts AS (
            SELECT COUNT(*) AS total_games,
                   COUNT(*) FILTER (WHERE timestamp > now() - interval '30 days') AS one_month_games,
                   COUNT(*) FILTER (WHERE timestamp > now() - interval '7 days') AS one_week_games,
                   COUNT(*) FILTER (WHERE timestamp > now() - interval '1 day') AS one_day_games,
                   COUNT(*) FILTER (WHERE timestamp > now() - interval '1 hour') AS one_hour_games
            FROM games
        ), player_activity AS (
            SELECT id_a AS player_id, timestamp FROM games
            WHERE timestamp > now() - interval '30 days'
            UNION ALL
            SELECT id_b AS player_id, timestamp FROM games
            WHERE timestamp > now() - interval '30 days'
        ), player_counts AS (
            SELECT COUNT(DISTINCT player_id) FILTER (
                       WHERE timestamp > now() - interval '30 days'
                   ) AS one_month_players,
                   COUNT(DISTINCT player_id) FILTER (
                       WHERE timestamp > now() - interval '7 days'
                   ) AS one_week_players,
                   COUNT(DISTINCT player_id) FILTER (
                       WHERE timestamp > now() - interval '1 day'
                   ) AS one_day_players,
                   COUNT(DISTINCT player_id) FILTER (
                       WHERE timestamp > now() - interval '1 hour'
                   ) AS one_hour_players
            FROM player_activity
        )
        SELECT game_counts.total_games,
               game_counts.one_month_games,
               game_counts.one_week_games,
               game_counts.one_day_games,
               game_counts.one_hour_games,
               (SELECT COUNT(*) FROM players) AS total_players,
               player_counts.one_month_players,
               player_counts.one_week_players,
               player_counts.one_day_players,
               player_counts.one_hour_players
        FROM game_counts CROSS JOIN player_counts",
    )
    .get_result::<StatsRow>(connection)
    .await?;

    Ok(Stats {
        timestamp: update_timestamp(),
        total_games: counts.total_games,
        one_month_games: counts.one_month_games,
        one_week_games: counts.one_week_games,
        one_day_games: counts.one_day_games,
        one_hour_games: counts.one_hour_games,
        total_players: counts.total_players,
        one_month_players: counts.one_month_players,
        one_week_players: counts.one_week_players,
        one_day_players: counts.one_day_players,
        one_hour_players: counts.one_hour_players,
    })
}

#[derive(QueryableByName)]
#[diesel(check_for_backend(diesel::pg::Pg))]
struct PopularityRow {
    #[diesel(sql_type = SmallInt)]
    char_id: i16,
    #[diesel(sql_type = BigInt)]
    per_player: i64,
    #[diesel(sql_type = BigInt)]
    per_character: i64,
    #[diesel(sql_type = BigInt)]
    per_player_total: i64,
    #[diesel(sql_type = BigInt)]
    per_character_total: i64,
}

#[derive(Clone)]
pub struct Popularity {
    pub per_player: Vec<(String, i64)>,
    pub per_character: Vec<(String, i64)>,
    pub per_player_total: i64,
    pub per_character_total: i64,
    pub last_update: String,
}

struct CachedPopularity {
    value: Popularity,
    fetched_at: tokio::time::Instant,
}

fn popularity_cache() -> &'static Mutex<Option<CachedPopularity>> {
    static CACHE: OnceLock<Mutex<Option<CachedPopularity>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn popularity_refresh_lock() -> &'static Mutex<()> {
    static REFRESH: OnceLock<Mutex<()>> = OnceLock::new();
    REFRESH.get_or_init(|| Mutex::new(()))
}

async fn refresh_popularity_cache_inner(
    connection: &mut AsyncPgConnection,
    reuse_existing: bool,
) -> Result<Popularity, diesel::result::Error> {
    let _refresh = popularity_refresh_lock().lock().await;
    if reuse_existing {
        if let Some(cached) = popularity_cache().lock().await.as_ref() {
            return Ok(cached.value.clone());
        }
    }

    // Keep serving the previous cache while the expensive query runs. Only
    // replace it after the new result has been fully calculated.
    let value = get_popularity(connection).await?;
    let age_secs = {
        let mut guard = popularity_cache().lock().await;
        let age_secs = guard.as_ref().map(|cached| cached.fetched_at.elapsed().as_secs());
        *guard = Some(CachedPopularity {
            value: value.clone(),
            fetched_at: tokio::time::Instant::now(),
        });
        age_secs
    };
    tracing::info!(
        previous_cache_age_secs = ?age_secs,
        "Refreshed popularity cache"
    );
    Ok(value)
}

/// Recompute popularity and atomically replace the cached value once ready.
/// If the query fails, the previous cache is kept untouched.
pub async fn refresh_popularity_cache(
    connection: &mut AsyncPgConnection,
) -> Result<Popularity, diesel::result::Error> {
    refresh_popularity_cache_inner(connection, false).await
}

/// The popularity query scans every game in the last month. Serve the cached
/// value while a background refresh runs; only compute on demand if the cache
/// is still empty after startup.
pub async fn get_popularity_cached(
    connection: &mut AsyncPgConnection,
) -> Result<Popularity, diesel::result::Error> {
    if let Some(cached) = popularity_cache().lock().await.as_ref() {
        return Ok(cached.value.clone());
    }
    refresh_popularity_cache_inner(connection, true).await
}

pub async fn get_popularity(
    connection: &mut AsyncPgConnection,
) -> Result<Popularity, diesel::result::Error> {
    let rows = diesel::sql_query(
        "WITH appearances AS (
            SELECT char_a AS char_id, id_a AS player_id
            FROM games WHERE timestamp > now() - interval '1 month'
            UNION ALL
            SELECT char_b AS char_id, id_b AS player_id
            FROM games WHERE timestamp > now() - interval '1 month'
        ), grouped AS (
            SELECT char_id,
                   COUNT(DISTINCT player_id)::BIGINT AS per_player,
                   COUNT(*)::BIGINT AS per_character
            FROM appearances
            GROUP BY char_id
        ), totals AS (
            SELECT COUNT(DISTINCT player_id)::BIGINT AS per_player_total
            FROM appearances
        )
        SELECT characters.char_id::SMALLINT AS char_id,
               COALESCE(grouped.per_player, 0)::BIGINT AS per_player,
               COALESCE(grouped.per_character, 0)::BIGINT AS per_character,
               totals.per_player_total,
               (SELECT COUNT(*)::BIGINT FROM games
                WHERE timestamp > now() - interval '1 month') AS per_character_total
        FROM generate_series(0, $1) AS characters(char_id)
        CROSS JOIN totals
        LEFT JOIN grouped ON grouped.char_id = characters.char_id
        ORDER BY characters.char_id",
    )
    .bind::<Integer, _>(i32::try_from(CHAR_NAMES.len() - 1).unwrap())
    .get_results::<PopularityRow>(connection)
    .await?;

    let per_player = rows
        .iter()
        .map(|row| (CHAR_NAMES[row.char_id as usize].1.to_string(), row.per_player))
        .collect();
    let per_character = rows
        .iter()
        .map(|row| (CHAR_NAMES[row.char_id as usize].1.to_string(), row.per_character))
        .collect();

    Ok(Popularity {
        per_player,
        per_character,
        per_player_total: rows.as_slice().first().map_or(0, |row| row.per_player_total),
        per_character_total: rows.as_slice().first().map_or(0, |row| row.per_character_total),
        last_update: update_timestamp(),
    })
}

#[derive(QueryableByName)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Matchup {
    #[diesel(sql_type = SmallInt)]
    pub opponent_char: i16,
    #[diesel(sql_type = BigInt)]
    pub wins: i64,
    #[diesel(sql_type = BigInt)]
    pub total_games: i64,
}

#[derive(QueryableByName)]
#[diesel(check_for_backend(diesel::pg::Pg))]
struct MatchupCounts {
    #[diesel(sql_type = SmallInt)]
    own_char: i16,
    #[diesel(sql_type = SmallInt)]
    opponent_char: i16,
    #[diesel(sql_type = BigInt)]
    wins: i64,
    #[diesel(sql_type = BigInt)]
    total_games: i64,
    #[diesel(sql_type = BigInt)]
    vanq_wins: i64,
    #[diesel(sql_type = BigInt)]
    vanq_total_games: i64,
}

#[derive(Serialize)]
pub struct MatchupChar {
    pub char_name: String,
    pub char_short: String,
    pub matchups: Vec<MatchupEntry>,
}

#[derive(Serialize)]
pub struct MatchupEntry {
    pub char_name: String,
    pub char_short: String,
    pub wins: i64,
    pub total_games: i64,
}

#[derive(Serialize)]
pub struct MatchupsResponse {
    pub last_update: String,
    pub data_all: Vec<MatchupChar>,
    pub data_vanq: Vec<MatchupChar>,
}

fn build_matchup_chars(counts: &HashMap<(i16, i16), (i64, i64)>) -> Vec<MatchupChar> {
    CHAR_NAMES
        .iter()
        .enumerate()
        .map(|(own_char, (char_short, char_name))| MatchupChar {
            char_name: (*char_name).to_string(),
            char_short: (*char_short).to_string(),
            matchups: CHAR_NAMES
                .iter()
                .enumerate()
                .map(|(opponent_char, (opponent_short, opponent_name))| {
                    let (wins, total_games) = counts
                        .get(&(own_char as i16, opponent_char as i16))
                        .copied()
                        .unwrap_or_default();
                    MatchupEntry {
                        char_name: (*opponent_name).to_string(),
                        char_short: (*opponent_short).to_string(),
                        wins,
                        total_games,
                    }
                })
                .collect(),
        })
        .collect()
}

pub async fn get_matchups(
    connection: &mut AsyncPgConnection,
) -> Result<MatchupsResponse, diesel::result::Error> {
    let rows = diesel::sql_query(
        "WITH player_games AS (
            SELECT char_a AS own_char, char_b AS opponent_char, winner, TRUE AS is_player_a,
                   value_a, value_b
            FROM games
            WHERE timestamp > now() - interval '1 month'
              AND game_floor = 0 AND value_a > 0 AND value_b > 0
            UNION ALL
            SELECT char_b AS own_char, char_a AS opponent_char, winner, FALSE AS is_player_a,
                   value_a, value_b
            FROM games
            WHERE timestamp > now() - interval '1 month'
              AND game_floor = 0 AND value_a > 0 AND value_b > 0
        )
        SELECT own_char,
               opponent_char,
               COUNT(*) FILTER (
                   WHERE (is_player_a AND winner = 1) OR (NOT is_player_a AND winner = 2)
               )::BIGINT AS wins,
               COUNT(*)::BIGINT AS total_games,
               COUNT(*) FILTER (
                   WHERE value_a >= 10001600 AND value_b >= 10001600
                     AND ((is_player_a AND winner = 1) OR (NOT is_player_a AND winner = 2))
               )::BIGINT AS vanq_wins,
               COUNT(*) FILTER (
                   WHERE value_a >= 10001600 AND value_b >= 10001600
               )::BIGINT AS vanq_total_games
        FROM player_games
        GROUP BY own_char, opponent_char",
    )
    .get_results::<MatchupCounts>(connection)
    .await?;

    let mut all = HashMap::new();
    let mut vanq = HashMap::new();
    for row in rows {
        if CHAR_NAMES.get(row.own_char as usize).is_none()
            || CHAR_NAMES.get(row.opponent_char as usize).is_none()
        {
            continue;
        }
        all.insert(
            (row.own_char, row.opponent_char),
            (row.wins, row.total_games),
        );
        vanq.insert(
            (row.own_char, row.opponent_char),
            (row.vanq_wins, row.vanq_total_games),
        );
    }

    Ok(MatchupsResponse {
        last_update: update_timestamp(),
        data_all: build_matchup_chars(&all),
        data_vanq: build_matchup_chars(&vanq),
    })
}

#[derive(QueryableByName, Serialize)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct DistributionResult {
    #[diesel(sql_type = Integer)]
    pub lower_bound: i32,
    #[diesel(sql_type = Integer)]
    pub upper_bound: i32,
    #[diesel(sql_type = BigInt)]
    pub count: i64,
    #[diesel(sql_type = Double)]
    pub percentage: f64,
    #[diesel(sql_type = Double)]
    pub percentile: f64,
}

#[derive(QueryableByName)]
#[diesel(check_for_backend(diesel::pg::Pg))]
struct DistributionRow {
    #[diesel(sql_type = Integer)]
    lower_bound: i32,
    #[diesel(sql_type = Integer)]
    upper_bound: i32,
    #[diesel(sql_type = BigInt)]
    count: i64,
    #[diesel(sql_type = Double)]
    percentage: f64,
    #[diesel(sql_type = Double)]
    percentile: f64,
    #[diesel(sql_type = BigInt)]
    one_month_players: i64,
}

#[derive(Serialize)]
pub struct DistributionEntry {
    pub one_month_players: i64,
    pub distribution_rating: Vec<DistributionResult>,
}

pub async fn get_distribution(
    connection: &mut AsyncPgConnection,
) -> Result<DistributionEntry, diesel::result::Error> {
    let rows = diesel::sql_query(
        "WITH buckets AS (
            SELECT
              unnest(ARRAY[-10000000, 1, 1000, 2000, 3000, 4200, 5400, 6600, 8800, 11000,
                           13200, 15600, 18000, 20400, 24400, 28400, 32400, 36600, 40800,
                           10000000, 10001600, 10001700, 10001800]) AS lower_bound,
              unnest(ARRAY[1, 1000, 2000, 3000, 4200, 5400, 6600, 8800, 11000, 13200,
                           15600, 18000, 20400, 24400, 28400, 32400, 36600, 40800,
                           10000000, 10001600, 10001700, 10001800, 200000000]) AS upper_bound
        ), bucket_counts AS (
            SELECT b.lower_bound, b.upper_bound, COUNT(t.value) AS bucket_count
            FROM player_ratings t
            LEFT JOIN buckets b ON t.value >= b.lower_bound AND t.value < b.upper_bound
            GROUP BY b.lower_bound, b.upper_bound
        ), percentiles AS (
            SELECT lower_bound, upper_bound, bucket_count,
                   SUM(bucket_count) OVER (ORDER BY lower_bound) AS cumulative_sum,
                   SUM(bucket_count) OVER () AS total_count,
                   SUM(CASE WHEN upper_bound != 1 THEN bucket_count ELSE 0 END)
                       OVER (ORDER BY lower_bound) AS cumulative_sum_ranked_only,
                   SUM(bucket_count) FILTER (WHERE upper_bound != 1)
                       OVER () AS total_count_excluding_placement
            FROM bucket_counts
        )
        SELECT p.lower_bound, p.upper_bound, p.bucket_count AS count,
               CASE
                   WHEN p.total_count = 0 THEN 0.0
                   WHEN p.upper_bound = 1 THEN
                       CAST(ROUND(p.bucket_count * 100.0 / p.total_count, 2) AS FLOAT)
                   WHEN p.total_count_excluding_placement = 0 THEN 0.0
                   ELSE CAST(ROUND(p.bucket_count * 100.0 / p.total_count_excluding_placement, 2) AS FLOAT)
               END AS percentage,
               CASE
                   WHEN p.upper_bound = 1 OR p.total_count_excluding_placement = 0 THEN 0.0
                   ELSE CAST(ROUND(100.0 - ((p.cumulative_sum_ranked_only - p.bucket_count)
                       * 100.0 / p.total_count_excluding_placement), 2) AS FLOAT)
               END AS percentile,
               (SELECT COUNT(DISTINCT player_id)::BIGINT FROM (
                   SELECT id_a AS player_id FROM games
                   WHERE timestamp > now() - interval '1 month'
                   UNION
                   SELECT id_b AS player_id FROM games
                   WHERE timestamp > now() - interval '1 month'
               ) AS active_players) AS one_month_players
        FROM percentiles p
        ORDER BY p.lower_bound",
    )
    .get_results::<DistributionRow>(connection)
    .await?;

    let one_month_players = rows
        .as_slice()
        .first()
        .map_or(0, |row| row.one_month_players);
    let distribution_rating = rows
        .into_iter()
        .map(|row| DistributionResult {
            lower_bound: row.lower_bound,
            upper_bound: row.upper_bound,
            count: row.count,
            percentage: row.percentage,
            percentile: row.percentile,
        })
        .collect();

    Ok(DistributionEntry {
        one_month_players,
        distribution_rating,
    })
}

const CLASSIC_CONTROL: i16 = 0;
const NEXUS_CONTROL: i16 = 1;

#[derive(QueryableByName)]
#[diesel(check_for_backend(diesel::pg::Pg))]
struct ControlGames {
    #[diesel(sql_type = SmallInt)]
    control_type_a: i16,
    #[diesel(sql_type = SmallInt)]
    control_type_b: i16,
    #[diesel(sql_type = SmallInt)]
    char_a: i16,
    #[diesel(sql_type = SmallInt)]
    char_b: i16,
    #[diesel(sql_type = BigInt)]
    games: i64,
    #[diesel(sql_type = BigInt)]
    wins_a: i64,
    #[diesel(sql_type = BigInt)]
    wins_b: i64,
}

#[derive(Default, Serialize)]
struct ControlRecord {
    wins: i64,
    games: i64,
}

impl ControlRecord {
    fn add(&mut self, wins: i64, games: i64) {
        self.wins += wins;
        self.games += games;
    }
}

#[derive(Default, Serialize)]
struct ControlRecords {
    classic: ControlRecord,
    nexus: ControlRecord,
}

#[derive(Default, Serialize)]
struct MirrorMatchesData {
    games: i64,
    overall: ControlRecords,
    by_character: BTreeMap<String, ControlRecords>,
}

#[derive(Default, Serialize)]
struct ControlsData {
    classic_vs_classic: i64,
    classic_vs_nexus: i64,
    nexus_vs_nexus: i64,
    overall: ControlRecords,
    by_character: BTreeMap<String, ControlRecords>,
    character_win_rates: BTreeMap<String, ControlRecords>,
    mirror: MirrorMatchesData,
}

#[derive(QueryableByName)]
#[diesel(check_for_backend(diesel::pg::Pg))]
struct CharacterControlRecordRow {
    #[diesel(sql_type = SmallInt)]
    char_id: i16,
    #[diesel(sql_type = SmallInt)]
    control_type: i16,
    #[diesel(sql_type = BigInt)]
    games: i64,
    #[diesel(sql_type = BigInt)]
    wins: i64,
}

impl ControlsData {
    fn add_games(&mut self, row: ControlGames) {
        let (classic_char, classic_wins, nexus_char, nexus_wins) =
            match (row.control_type_a, row.control_type_b) {
                (CLASSIC_CONTROL, CLASSIC_CONTROL) => {
                    self.classic_vs_classic += row.games;
                    return;
                }
                (NEXUS_CONTROL, NEXUS_CONTROL) => {
                    self.nexus_vs_nexus += row.games;
                    return;
                }
                (CLASSIC_CONTROL, NEXUS_CONTROL) => {
                    (row.char_a, row.wins_a, row.char_b, row.wins_b)
                }
                (NEXUS_CONTROL, CLASSIC_CONTROL) => {
                    (row.char_b, row.wins_b, row.char_a, row.wins_a)
                }
                _ => return,
            };

        self.classic_vs_nexus += row.games;
        let decided_games = classic_wins + nexus_wins;
        self.overall.classic.add(classic_wins, decided_games);
        self.overall.nexus.add(nexus_wins, decided_games);
        if let Some(&(code, _)) = CHAR_NAMES.get(classic_char as usize) {
            self.by_character
                .entry(code.to_owned())
                .or_default()
                .classic
                .add(classic_wins, decided_games);
        }
        if let Some(&(code, _)) = CHAR_NAMES.get(nexus_char as usize) {
            self.by_character
                .entry(code.to_owned())
                .or_default()
                .nexus
                .add(nexus_wins, decided_games);
        }

        if row.char_a == row.char_b {
            self.mirror.games += row.games;
            self.mirror
                .overall
                .classic
                .add(classic_wins, decided_games);
            self.mirror.overall.nexus.add(nexus_wins, decided_games);
            if let Some(&(code, _)) = CHAR_NAMES.get(classic_char as usize) {
                let entry = self.mirror.by_character.entry(code.to_owned()).or_default();
                entry.classic.add(classic_wins, decided_games);
                entry.nexus.add(nexus_wins, decided_games);
            }
        }
    }

    fn add_character_record(
        &mut self,
        char_id: i16,
        control_type: i16,
        wins: i64,
        games: i64,
    ) {
        let Some(&(code, _)) = CHAR_NAMES.get(char_id as usize) else {
            return;
        };
        let entry = self.character_win_rates.entry(code.to_owned()).or_default();
        match control_type {
            CLASSIC_CONTROL => entry.classic.add(wins, games),
            NEXUS_CONTROL => entry.nexus.add(wins, games),
            _ => {}
        }
    }
}

#[derive(Serialize)]
pub struct ControlsSnapshot {
    timestamp: String,
    data: ControlsData,
}

pub async fn get_controls(
    connection: &mut AsyncPgConnection,
) -> Result<ControlsSnapshot, diesel::result::Error> {
    let rows = diesel::sql_query(
        "
        SELECT control_a AS control_type_a, control_b AS control_type_b,
               char_a, char_b,
               COUNT(*)::BIGINT AS games,
               COUNT(*) FILTER (WHERE winner = 1)::BIGINT AS wins_a,
               COUNT(*) FILTER (WHERE winner = 2)::BIGINT AS wins_b
        FROM games
        WHERE timestamp >= (now() AT TIME ZONE 'UTC') - interval '30 days'
          AND timestamp <= (now() AT TIME ZONE 'UTC')
          AND control_a IN ($1, $2)
          AND control_b IN ($1, $2)
        GROUP BY control_a, control_b, char_a, char_b
        ",
    )
    .bind::<SmallInt, _>(CLASSIC_CONTROL)
    .bind::<SmallInt, _>(NEXUS_CONTROL)
    .get_results::<ControlGames>(connection)
    .await?;

    let mut data = ControlsData::default();
    for row in rows {
        data.add_games(row);
    }

    let character_rows = diesel::sql_query(
        "
        SELECT char_id, control_type,
               SUM(games)::BIGINT AS games,
               SUM(wins)::BIGINT AS wins
        FROM (
            SELECT char_a AS char_id, control_a AS control_type,
                   COUNT(*) FILTER (WHERE winner IN (1, 2))::BIGINT AS games,
                   COUNT(*) FILTER (WHERE winner = 1)::BIGINT AS wins
            FROM games
            WHERE timestamp >= (now() AT TIME ZONE 'UTC') - interval '30 days'
              AND timestamp <= (now() AT TIME ZONE 'UTC')
              AND control_a IN ($1, $2)
            GROUP BY char_a, control_a
            UNION ALL
            SELECT char_b AS char_id, control_b AS control_type,
                   COUNT(*) FILTER (WHERE winner IN (1, 2))::BIGINT AS games,
                   COUNT(*) FILTER (WHERE winner = 2)::BIGINT AS wins
            FROM games
            WHERE timestamp >= (now() AT TIME ZONE 'UTC') - interval '30 days'
              AND timestamp <= (now() AT TIME ZONE 'UTC')
              AND control_b IN ($1, $2)
            GROUP BY char_b, control_b
        ) AS sides
        GROUP BY char_id, control_type
        ",
    )
    .bind::<SmallInt, _>(CLASSIC_CONTROL)
    .bind::<SmallInt, _>(NEXUS_CONTROL)
    .get_results::<CharacterControlRecordRow>(connection)
    .await?;
    for row in character_rows {
        data.add_character_record(row.char_id, row.control_type, row.wins, row.games);
    }

    Ok(ControlsSnapshot {
        timestamp: update_timestamp(),
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::{build_matchup_chars, ControlGames, ControlsData};
    use std::collections::HashMap;

    #[test]
    fn control_stats_count_matchup_types_and_decided_wins() {
        let mut data = ControlsData::default();
        data.add_games(ControlGames {
            control_type_a: super::CLASSIC_CONTROL,
            control_type_b: super::CLASSIC_CONTROL,
            char_a: 0,
            char_b: 1,
            games: 5,
            wins_a: 3,
            wins_b: 2,
        });
        data.add_games(ControlGames {
            control_type_a: super::NEXUS_CONTROL,
            control_type_b: super::NEXUS_CONTROL,
            char_a: 0,
            char_b: 1,
            games: 2,
            wins_a: 1,
            wins_b: 1,
        });
        data.add_games(ControlGames {
            control_type_a: super::CLASSIC_CONTROL,
            control_type_b: super::NEXUS_CONTROL,
            char_a: 0,
            char_b: 1,
            games: 4,
            wins_a: 3,
            wins_b: 1,
        });
        data.add_games(ControlGames {
            control_type_a: super::NEXUS_CONTROL,
            control_type_b: super::CLASSIC_CONTROL,
            char_a: 1,
            char_b: 0,
            games: 3,
            wins_a: 2,
            wins_b: 1,
        });

        assert_eq!(data.classic_vs_classic, 5);
        assert_eq!(data.nexus_vs_nexus, 2);
        assert_eq!(data.classic_vs_nexus, 7);
        assert_eq!(data.overall.classic.wins, 4);
        assert_eq!(data.overall.classic.games, 7);
        assert_eq!(data.overall.nexus.wins, 3);
        assert_eq!(data.overall.nexus.games, 7);
        let classic_code = crate::CHAR_NAMES[0].0;
        let nexus_code = crate::CHAR_NAMES[1].0;
        assert_eq!(data.by_character[classic_code].classic.wins, 4);
        assert_eq!(data.by_character[classic_code].classic.games, 7);
        assert_eq!(data.by_character[classic_code].nexus.wins, 0);
        assert_eq!(data.by_character[nexus_code].classic.wins, 0);
        assert_eq!(data.by_character[nexus_code].nexus.wins, 3);
        assert_eq!(data.by_character[nexus_code].nexus.games, 7);
    }

    #[test]
    fn control_stats_track_classic_vs_nexus_mirror_matches() {
        let mut data = ControlsData::default();
        data.add_games(ControlGames {
            control_type_a: super::CLASSIC_CONTROL,
            control_type_b: super::NEXUS_CONTROL,
            char_a: 0,
            char_b: 0,
            games: 4,
            wins_a: 3,
            wins_b: 1,
        });
        data.add_games(ControlGames {
            control_type_a: super::NEXUS_CONTROL,
            control_type_b: super::CLASSIC_CONTROL,
            char_a: 1,
            char_b: 1,
            games: 2,
            wins_a: 0,
            wins_b: 2,
        });
        data.add_games(ControlGames {
            control_type_a: super::CLASSIC_CONTROL,
            control_type_b: super::NEXUS_CONTROL,
            char_a: 0,
            char_b: 1,
            games: 5,
            wins_a: 3,
            wins_b: 2,
        });

        assert_eq!(data.classic_vs_nexus, 11);
        assert_eq!(data.mirror.games, 6);
        assert_eq!(data.mirror.overall.classic.wins, 5);
        assert_eq!(data.mirror.overall.classic.games, 6);
        assert_eq!(data.mirror.overall.nexus.wins, 1);
        assert_eq!(data.mirror.overall.nexus.games, 6);
        assert_eq!(data.mirror.by_character.len(), 2);
        let classic_mirror = &data.mirror.by_character[crate::CHAR_NAMES[0].0];
        assert_eq!(classic_mirror.classic.wins, 3);
        assert_eq!(classic_mirror.classic.games, 4);
        assert_eq!(classic_mirror.nexus.wins, 1);
        assert_eq!(classic_mirror.nexus.games, 4);
        let nexus_mirror = &data.mirror.by_character[crate::CHAR_NAMES[1].0];
        assert_eq!(nexus_mirror.classic.wins, 2);
        assert_eq!(nexus_mirror.classic.games, 2);
        assert_eq!(nexus_mirror.nexus.wins, 0);
        assert_eq!(nexus_mirror.nexus.games, 2);
    }

    #[test]
    fn character_win_rates_combine_all_control_matchups() {
        let mut data = ControlsData::default();
        data.add_character_record(0, super::CLASSIC_CONTROL, 3, 5);
        data.add_character_record(0, super::CLASSIC_CONTROL, 1, 4);
        data.add_character_record(0, super::NEXUS_CONTROL, 2, 3);
        data.add_character_record(1, super::NEXUS_CONTROL, 4, 7);
        data.add_character_record(99, super::CLASSIC_CONTROL, 1, 1);
        data.add_character_record(0, 7, 1, 1);

        let classic = &data.character_win_rates[crate::CHAR_NAMES[0].0].classic;
        assert_eq!(classic.wins, 4);
        assert_eq!(classic.games, 9);
        let nexus = &data.character_win_rates[crate::CHAR_NAMES[0].0].nexus;
        assert_eq!(nexus.wins, 2);
        assert_eq!(nexus.games, 3);
        let other_nexus = &data.character_win_rates[crate::CHAR_NAMES[1].0].nexus;
        assert_eq!(other_nexus.wins, 4);
        assert_eq!(other_nexus.games, 7);
        assert_eq!(data.character_win_rates.len(), 2);
    }

    #[test]
    fn matchup_matrix_fills_unobserved_pairs_with_zero_counts() {
        let matrix = build_matchup_chars(&HashMap::new());

        assert_eq!(matrix.len(), crate::CHAR_NAMES.len());
        assert!(matrix.iter().all(|character| {
            character.matchups.len() == crate::CHAR_NAMES.len()
                && character
                    .matchups
                    .iter()
                    .all(|entry| entry.wins == 0 && entry.total_games == 0)
        }));
    }

    #[test]
    fn matchup_matrix_preserves_counts_for_a_pair() {
        let mut counts = HashMap::new();
        counts.insert((0, 1), (7, 10));

        let matrix = build_matchup_chars(&counts);
        let sol = matrix.iter().find(|character| character.char_short == "SO").unwrap();
        let ky = sol.matchups.iter().find(|entry| entry.char_short == "KY").unwrap();

        assert_eq!((ky.wins, ky.total_games), (7, 10));
    }
}
