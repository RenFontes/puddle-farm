use crate::{ggst_api, schema::player_ratings};

use diesel::prelude::*;
use diesel_async::{AsyncConnection, AsyncPgConnection, RunQueryDsl};
use std::time::{Duration, Instant};
use tokio::time;
use tracing::{debug, error, info, warn};

use crate::schema::{games, players};
use chrono::{NaiveDateTime, Utc};
use diesel::dsl::*;

use crate::models::*;

use diesel_async::scoped_futures::ScopedFutureExt;

fn control_type_for_replay(timestamp: NaiveDateTime, control_type: i64) -> Option<i16> {
    let nexus_release_date = chrono::NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
    if timestamp.date() < nexus_release_date {
        return Some(0);
    }

    match control_type {
        0 => Some(0),
        1 => Some(1),
        _ => None,
    }
}

#[derive(Debug)]
enum ReplayPullError {
    Transient(String),
    Session(String),
    Database(diesel::result::Error),
}

impl std::fmt::Display for ReplayPullError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transient(message) | Self::Session(message) => formatter.write_str(message),
            Self::Database(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for ReplayPullError {}

impl From<diesel::result::Error> for ReplayPullError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Database(error)
    }
}

define_sql_function! {
    fn coalesce(x: diesel::sql_types::Nullable<diesel::sql_types::Timestamp>, y: diesel::sql_types::Timestamp) -> diesel::sql_types::Timestamp;
}

pub const ONE_MINUTE: u64 = 1 * 60;
const REPLAY_PULL_INTERVAL_SECONDS: i64 = (ONE_MINUTE * 2) as i64;
#[cfg(test)]
mod replay_schedule_tests {
    use super::{ReplayStopReason, ggst_api, replay_page_stop_reason};

    #[test]
    fn short_replay_page_stops_at_the_end_of_the_listing() {
        assert_eq!(
            replay_page_stop_reason(1, 1, 1),
            Some(ReplayStopReason::ShortPage)
        );
    }

    #[test]
    fn fully_known_replay_page_stops_after_catching_up() {
        assert_eq!(
            replay_page_stop_reason(ggst_api::REPLAYS_PER_PAGE, 127, 127),
            Some(ReplayStopReason::CaughtUp)
        );
    }

    #[test]
    fn partially_known_replay_page_keeps_catching_up() {
        assert_eq!(
            replay_page_stop_reason(ggst_api::REPLAYS_PER_PAGE, 127, 126),
            None
        );
    }
}

// Safety cap on replay pages fetched in one cycle (30 pages of 127 replays,
// roughly half an hour of games at typical rates). Steady state stops after a
// page or two once a fully-known page is reached, so the cap only bounds
// catch-up depth after downtime and bootstrap cost on an empty database.
// Catch-up failures past page 0 degrade to a partial fetch instead of a
// failed cycle.
const MAX_REPLAY_PAGES: usize = 30;
const REPLAY_CATALOG_PAGE_LIMIT: usize = 100;
const BACKFILL_PAGE_DELAY_MS: u64 = 1000;
const GLOBAL_LEADERBOARD_REFRESH_SECONDS: u64 = 6 * 60 * 60;
const LEGEND_LEADERBOARD_REFRESH_SECONDS: u64 = 60 * 60;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReplayStopReason {
    ShortPage,
    CaughtUp,
    PageLimit,
    PartialError,
}

impl ReplayStopReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::ShortPage => "short_page",
            Self::CaughtUp => "caught_up",
            Self::PageLimit => "page_limit",
            Self::PartialError => "partial_error",
        }
    }
}

#[derive(Debug)]
struct ReplayPullStats {
    pages: usize,
    entries: usize,
    known: usize,
    new_matches: usize,
    stop_reason: ReplayStopReason,
    elapsed: Duration,
    newest: Option<NaiveDateTime>,
    oldest: Option<NaiveDateTime>,
}

fn replay_page_stop_reason(
    page_len: usize,
    checked: i64,
    existing: i64,
) -> Option<ReplayStopReason> {
    if page_len < ggst_api::REPLAYS_PER_PAGE {
        Some(ReplayStopReason::ShortPage)
    } else if checked > 0 && existing == checked {
        Some(ReplayStopReason::CaughtUp)
    } else {
        None
    }
}

// TODO: Move database operations into db.rs.

pub async fn pull_and_update_continuous(state: crate::AppState) {
    let pull_state = state.clone();
    let pull_task = tokio::spawn(async move {
        let mut interval = time::interval(Duration::from_secs(REPLAY_PULL_INTERVAL_SECONDS as u64));
        interval.set_missed_tick_behavior(time::MissedTickBehavior::Skip);

        loop {
            interval.tick().await;

            let token = match get_token_with_retry().await {
                Ok(token) => token,
                Err(error) => {
                    error!("Could not get a GGST API session: {error}");
                    continue;
                }
            };

            if ggst_api::handle_blocked_session(&token).await {
                continue;
            }

            debug!("Replay pull");

            let mut connection = match pull_state.db_pool.get().await {
                Ok(connection) => connection,
                Err(error) => {
                    error!(%error, "Could not get a database connection for replay ingestion");
                    continue;
                }
            };
            let previous_timestamp = latest_replay_timestamp(&mut connection).await.ok().flatten();

            let pull_result = connection
                .transaction::<_, ReplayPullError, _>(|conn| {
                    let request_token = token.clone();
                    async move { grab_games(conn, &request_token).await }.scope_boxed()
                })
                .await;

            match pull_result {
                Ok(stats) => {
                    log_replay_pull(&stats);
                    if let Err(error) = crate::db::record_successful_pull(&mut connection).await {
                        error!(%error, "Could not record successful replay pull heartbeat");
                    }
                    if stats.stop_reason == ReplayStopReason::PageLimit {
                        match previous_timestamp {
                            Some(recover_since) => {
                                info!(%recover_since, "Replay backlog exceeded normal pull window; recovering older replays");
                                if let Err(error) =
                                    recover_older_replays(&mut connection, &token, recover_since)
                                        .await
                                {
                                    error!(%error, "Older replay recovery failed");
                                }
                            }
                            None => {
                                warn!("Replay backlog exceeded normal pull window on an empty database; skipping older recovery");
                            }
                        }
                    }
                }
                Err(ReplayPullError::Session(error)) => {
                    tracing::error!(
                        error = %error,
                        "GGST replay pull stopped until a new API session is available"
                    );
                    ggst_api::block_session(&token, &error).await;
                }
                Err(error) => {
                    error!("Replay pull failed; the current session will be retried: {error}");
                }
            }
        }
    });

    let stats_state = state.clone();
    let stats_task = tokio::spawn(crate::hourly_players::run_scheduled(stats_state));
    let leaderboard_task = tokio::spawn(run_leaderboard_sync(state));
    tokio::select! {
        _ = stats_task => {},
        _ = pull_task => {},
        _ = leaderboard_task => {},
    }
}

async fn save_leaderboard_snapshot(
    state: &crate::AppState,
    snapshot: (String, String),
) -> Result<(), String> {
    let mut connection = state
        .db_pool
        .get()
        .await
        .map_err(|error| format!("Could not get database connection: {error}"))?;
    crate::db::replace_leaderboard_snapshots(vec![snapshot], &mut connection).await
}

async fn refresh_global_leaderboards(state: &crate::AppState) -> Result<(), String> {
    let snapshot = fetch_global_leaderboard(&GameLeaderboards).await?;
    save_leaderboard_snapshot(state, snapshot).await
}

async fn refresh_character_leaderboards(state: &crate::AppState) -> Result<(), String> {
    let mut failures = Vec::new();
    for (char_idx, (char_short, _)) in crate::CHAR_NAMES.iter().enumerate() {
        match fetch_character_leaderboard(&GameLeaderboards, char_idx).await {
            Ok(snapshot) => {
                if let Err(error) = save_leaderboard_snapshot(state, snapshot).await {
                    error!(character = char_short, %error, "Could not save character leaderboard");
                    failures.push(format!("{char_short}: {error}"));
                }
            }
            Err(error) => {
                error!(character = char_short, %error, "Could not fetch character leaderboard");
                failures.push(format!("{char_short}: {error}"));
                if ggst_api::is_session_blocked_error(&error) {
                    break;
                }
            }
        }
    }

    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!("Some character leaderboards failed: {}", failures.join("; ")))
    }
}

async fn refresh_ranked_leaderboards(state: &crate::AppState) -> Result<(), String> {
    refresh_global_leaderboards(state).await?;
    refresh_character_leaderboards(state).await
}

async fn refresh_legend_leaderboard(state: &crate::AppState) -> Result<(), String> {
    let snapshot = fetch_legend_leaderboard(&GameLeaderboards).await?;
    let mut connection = state
        .db_pool
        .get()
        .await
        .map_err(|error| format!("Could not get database connection: {error}"))?;
    crate::db::replace_leaderboard_snapshots(snapshot, &mut connection).await
}

pub async fn sync_leaderboards_once(state: crate::AppState) -> Result<(), String> {
    refresh_legend_leaderboard(&state).await?;
    refresh_ranked_leaderboards(&state).await
}

pub async fn sync_global_leaderboard_once(state: crate::AppState) -> Result<(), String> {
    refresh_global_leaderboards(&state).await
}

pub async fn sync_legend_leaderboard_once(state: crate::AppState) -> Result<(), String> {
    refresh_legend_leaderboard(&state).await
}

async fn run_leaderboard_sync(state: crate::AppState) {
    if let Err(error) = refresh_legend_leaderboard(&state).await {
        error!(%error, "Legend leaderboard refresh failed; the previous snapshot was kept");
    }
    if let Err(error) = refresh_ranked_leaderboards(&state).await {
        error!(%error, "Ranked leaderboard refresh was incomplete; successful snapshots were kept");
    }

    let mut global_interval = time::interval(Duration::from_secs(
        GLOBAL_LEADERBOARD_REFRESH_SECONDS,
    ));
    global_interval.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    global_interval.tick().await;

    let mut legend_interval = time::interval(Duration::from_secs(
        LEGEND_LEADERBOARD_REFRESH_SECONDS,
    ));
    legend_interval.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    legend_interval.tick().await;

    loop {
        tokio::select! {
            _ = global_interval.tick() => {
                if let Err(error) = refresh_ranked_leaderboards(&state).await {
                    error!(%error, "Ranked leaderboard refresh was incomplete; successful snapshots were kept");
                }
            }
            _ = legend_interval.tick() => {
                if let Err(error) = refresh_legend_leaderboard(&state).await {
                    error!(%error, "Legend leaderboard refresh failed; the previous snapshot was kept");
                }
            }
        }
    }
}

fn log_replay_pull(stats: &ReplayPullStats) {
    let newest = stats
        .newest
        .map(|timestamp| {
            timestamp
                .and_utc()
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        })
        .unwrap_or_else(|| "n/a".into());
    let newest_age_seconds = stats
        .newest
        .map(|timestamp| {
            Utc::now()
                .timestamp()
                .saturating_sub(timestamp.and_utc().timestamp())
                .max(0)
                .to_string()
        })
        .unwrap_or_else(|| "n/a".into());
    let span_minutes = stats
        .newest
        .zip(stats.oldest)
        .map(|(newest, oldest)| newest.signed_duration_since(oldest).num_minutes().max(0))
        .unwrap_or(0);

    info!(
        pages = stats.pages,
        entries = stats.entries,
        known = stats.known,
        new_matches = stats.new_matches,
        stop_reason = stats.stop_reason.as_str(),
        elapsed_ms = stats.elapsed.as_millis() as u64,
        newest = %newest,
        newest_age_seconds = %newest_age_seconds,
        span_minutes,
        "GGST replay pull completed"
    );
}

type LeaderboardSnapshot = Vec<(String, String)>;

async fn fetch_legend_leaderboard(
    source: &impl LeaderboardSource,
) -> Result<LeaderboardSnapshot, String> {
    let entries: Vec<crate::responses::LeaderboardEntry> = source.legend().await?;
    Ok(vec![(
        "leaderboard_legend".to_owned(),
        serde_json::to_string(&entries).map_err(|error| error.to_string())?,
    )])
}

trait LeaderboardSource: Sync {
    async fn legend(&self) -> Result<Vec<crate::responses::LeaderboardEntry>, String>;
    async fn mr(
        &self,
        page: i64,
        character: i64,
    ) -> Result<Vec<crate::responses::LeaderboardEntry>, String>;
    async fn lp(
        &self,
        page: i64,
        character: i64,
    ) -> Result<Vec<crate::responses::LeaderboardEntry>, String>;
    async fn pause(&self) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn retry_ggst_request<T, F, Fut>(operation: &str, mut request: F) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, String>>,
{
    let first_error = match request().await {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };
    if ggst_api::is_session_blocked_error(&first_error) {
        warn!(
            operation,
            error = %first_error,
            "GGST request skipped while the API session is blocked"
        );
        return Err(first_error);
    }
    warn!(operation, error = %first_error, "GGST request failed; retrying once");
    tokio::time::sleep(Duration::from_millis(750)).await;
    match request().await {
        Ok(value) => Ok(value),
        Err(second_error) => {
            // If the retry only failed because the first failure paused the
            // session, report and return the original cause instead of the
            // derived "session is blocked" message.
            let reported_error = if ggst_api::is_session_blocked_error(&second_error) {
                &first_error
            } else {
                &second_error
            };
            error!(operation, error = %reported_error, "GGST request failed after retry");
            crate::alerts::notify_request_failure(operation, reported_error).await;
            if ggst_api::is_session_blocked_error(&second_error) {
                Err(first_error)
            } else {
                Err(second_error)
            }
        }
    }
}

struct GameLeaderboards;
impl LeaderboardSource for GameLeaderboards {
    async fn legend(&self) -> Result<Vec<crate::responses::LeaderboardEntry>, String> {
        retry_ggst_request("ranking legend", || async {
            Ok(ggst_api::get_rank_match_legend()
                .await?
                .into_iter()
                .map(Into::into)
                .collect())
        })
        .await
    }
    async fn mr(
        &self,
        page: i64,
        character: i64,
    ) -> Result<Vec<crate::responses::LeaderboardEntry>, String> {
        let operation = format!("ranking MR page {page} character {character}");
        retry_ggst_request(&operation, || async {
            Ok(ggst_api::get_rank_match_mr(page, character)
                .await?
                .into_iter()
                .map(Into::into)
                .collect())
        })
        .await
    }
    async fn lp(
        &self,
        page: i64,
        character: i64,
    ) -> Result<Vec<crate::responses::LeaderboardEntry>, String> {
        let operation = format!("ranking LP page {page} character {character}");
        retry_ggst_request(&operation, || async {
            Ok(ggst_api::get_rank_match_lp(page, character)
                .await?
                .into_iter()
                .map(Into::into)
                .collect())
        })
        .await
    }
}

async fn fetch_global_leaderboard(
    source: &impl LeaderboardSource,
) -> Result<(String, String), String> {
    use crate::responses::LeaderboardEntry;

    info!("Syncing global leaderboard");

    let mut mr_all: Vec<LeaderboardEntry> = Vec::new();
    let mut page = 0i64;
    loop {
        match source.mr(page, -1).await {
            Ok(players) => {
                let n = players.len();
                if n == 0 {
                    info!("MR: page {page} empty, done ({} total)", mr_all.len());
                    break;
                }
                mr_all.extend(players.into_iter().map(LeaderboardEntry::from));
                info!("MR: page {page} ({n} entries, {} total)", mr_all.len());
                if n < 20 {
                    info!("MR: partial page, done ({} total)", mr_all.len());
                    break;
                }
                if mr_all.len() >= 1000 {
                    info!("MR: reached 1000 entries, stopping ({} total)", mr_all.len());
                    break;
                }
                page += 1;
                source.pause().await;
            }
            Err(e) => {
                return Err(format!(
                    "sync_global_leaderboards: MR page {page} failed: {e}"
                ));
            }
        }
    }
    mr_all.truncate(1000);

    let mr_keys: std::collections::HashSet<(String, i64)> = mr_all
        .iter()
        .map(|e| (e.player_id.clone(), e.char_id))
        .collect();
    let mr_count = mr_all.len();

    let mut lp_filtered: Vec<LeaderboardEntry> = Vec::new();
    let mut page = 0i64;
    while mr_count < 1000 {
        match source.lp(page, -1).await {
            Ok(players) => {
                let n = players.len();
                if n == 0 {
                    info!("LP: page {page} empty, done ({} kept)", lp_filtered.len());
                    break;
                }
                let before = lp_filtered.len();
                for mut entry in players.into_iter().map(LeaderboardEntry::from) {
                    if !mr_keys.contains(&(entry.player_id.clone(), entry.char_id)) {
                        entry.rank = (mr_count + lp_filtered.len() + 1) as i64;
                        lp_filtered.push(entry);
                    }
                }
                info!(
                    "LP: page {page} ({n} entries, {} kept after dedup, {} total)",
                    lp_filtered.len() - before,
                    lp_filtered.len()
                );
                if n < 20 {
                    info!("LP: partial page, done ({} kept)", lp_filtered.len());
                    break;
                } else if mr_count + lp_filtered.len() >= 1000 {
                    info!(
                        "LP: reached 1000 combined entries, stopping ({} total)",
                        mr_count + lp_filtered.len()
                    );
                    break;
                }
                page += 1;
                source.pause().await;
            }
            Err(e) => {
                return Err(format!(
                    "sync_global_leaderboards: LP page {page} failed: {e}"
                ));
            }
        }
    }

    let lp_count = lp_filtered.len();
    let mut combined = mr_all;
    combined.extend(lp_filtered);

    info!(
        "Combined leaderboard: {} MR + {} LP = {} total",
        mr_count,
        lp_count,
        combined.len()
    );
    Ok((
        "leaderboard_all".to_owned(),
        serde_json::to_string(&combined).map_err(|error| error.to_string())?,
    ))
}

async fn fetch_character_leaderboard(
    source: &impl LeaderboardSource,
    char_idx: usize,
) -> Result<(String, String), String> {
    use crate::responses::LeaderboardEntry;

    let (char_short, _) = crate::CHAR_NAMES
        .get(char_idx)
        .ok_or_else(|| format!("Invalid character index: {char_idx}"))?;
    let char_id = char_idx as i64;

    let mut mr_char: Vec<LeaderboardEntry> = Vec::new();
    let mut page = 0i64;
    loop {
        match source.mr(page, char_id).await {
            Ok(players) => {
                let n = players.len();
                if n == 0 {
                    info!(
                        "Char {char_short} MR: page {page} empty, done ({} total)",
                        mr_char.len()
                    );
                    break;
                }
                mr_char.extend(players.into_iter().map(LeaderboardEntry::from));
                info!(
                    "Char {char_short} MR: page {page} ({n} entries, {} total)",
                    mr_char.len()
                );
                if n < 20 || mr_char.len() >= 1000 {
                    info!("Char {char_short} MR: done ({} total)", mr_char.len());
                    break;
                }
                page += 1;
                source.pause().await;
            }
            Err(e) => {
                return Err(format!(
                    "sync_global_leaderboards: char {char_short} MR page {page} failed: {e}"
                ));
            }
        }
    }
    mr_char.truncate(1000);

    let mr_player_ids: std::collections::HashSet<String> =
        mr_char.iter().map(|e| e.player_id.clone()).collect();
    let mr_count = mr_char.len();

    let mut lp_char: Vec<LeaderboardEntry> = Vec::new();
    let mut page = 0i64;
    loop {
        match source.lp(page, char_id).await {
            Ok(players) => {
                let n = players.len();
                if n == 0 {
                    info!(
                        "Char {char_short} LP: page {page} empty, done ({} kept)",
                        lp_char.len()
                    );
                    break;
                }
                let before = lp_char.len();
                for mut entry in players.into_iter().map(LeaderboardEntry::from) {
                    if !mr_player_ids.contains(&entry.player_id) {
                        entry.rank = (mr_count + lp_char.len() + 1) as i64;
                        lp_char.push(entry);
                    }
                }
                info!(
                    "Char {char_short} LP: page {page} ({n} entries, {} kept after dedup, {} total)",
                    lp_char.len() - before,
                    lp_char.len()
                );
                if n < 20 || mr_count + lp_char.len() >= 1000 {
                    info!("Char {char_short} LP: done ({} kept)", lp_char.len());
                    break;
                }
                page += 1;
                source.pause().await;
            }
            Err(e) => {
                return Err(format!(
                    "sync_global_leaderboards: char {char_short} LP page {page} failed: {e}"
                ));
            }
        }
    }

    let mut combined = mr_char;
    combined.extend(lp_char);
    combined.truncate(1000);

    let key = format!("leaderboard_char_{char_idx}");
    let snapshot = (
        key,
        serde_json::to_string(&combined).map_err(|error| error.to_string())?,
    );

    source.pause().await;
    Ok(snapshot)
}

#[cfg(test)]
async fn fetch_global_leaderboards(
    source: &impl LeaderboardSource,
) -> Result<LeaderboardSnapshot, String> {
    let mut snapshot = vec![fetch_global_leaderboard(source).await?];
    for char_idx in 0..crate::CHAR_NAMES.len() {
        snapshot.push(fetch_character_leaderboard(source, char_idx).await?);
    }
    info!("Syncing global leaderboards - Done");
    Ok(snapshot)
}

async fn update_player_info(
    connection: &mut AsyncPgConnection,
    new_game: &Game,
    name_a: &str,
    name_b: &str,
) -> Result<(), String> {
    //Update player name in the player table
    insert_into(players::table)
        .values(&Player {
            id: new_game.id_a,
            name: name_a.to_owned(),
            platform: new_game.platform_a,
            api_key: None,
            rcode_check_code: None,
        })
        .on_conflict(players::id)
        .do_update()
        .set((
            players::name.eq(name_a.to_owned()),
            players::platform.eq(new_game.platform_a),
        ))
        .execute(connection)
        .await
        .unwrap();

    insert_into(players::table)
        .values(&Player {
            id: new_game.id_b,
            name: name_b.to_owned(),
            platform: new_game.platform_b,
            api_key: None,
            rcode_check_code: None,
        })
        .on_conflict(players::id)
        .do_update()
        .set((
            players::name.eq(name_b.to_owned()),
            players::platform.eq(new_game.platform_b),
        ))
        .execute(connection)
        .await
        .unwrap();

    //Update player rating
    insert_into(player_ratings::table)
        .values(&PlayerRating {
            id: new_game.id_a,
            char_id: new_game.char_a,
            value: new_game.value_a,
            control: new_game.control_a,
        })
        .on_conflict((player_ratings::id, player_ratings::char_id))
        .do_update()
        .set((
            player_ratings::value.eq(new_game.value_a),
            player_ratings::control.eq(new_game.control_a),
        ))
        .execute(connection)
        .await
        .unwrap();

    insert_into(player_ratings::table)
        .values(&PlayerRating {
            id: new_game.id_b,
            char_id: new_game.char_b,
            value: new_game.value_b,
            control: new_game.control_b,
        })
        .on_conflict((player_ratings::id, player_ratings::char_id))
        .do_update()
        .set((
            player_ratings::value.eq(new_game.value_b),
            player_ratings::control.eq(new_game.control_b),
        ))
        .execute(connection)
        .await
        .unwrap();

    Ok(())
}

/// Historical backfill must not overwrite current names or latest ratings with
/// older replay data. Only add players and rating rows that are still missing.
async fn update_player_info_historical(
    connection: &mut AsyncPgConnection,
    new_game: &Game,
    name_a: &str,
    name_b: &str,
) -> Result<(), diesel::result::Error> {
    insert_into(players::table)
        .values(&Player {
            id: new_game.id_a,
            name: name_a.to_owned(),
            platform: new_game.platform_a,
            api_key: None,
            rcode_check_code: None,
        })
        .on_conflict(players::id)
        .do_nothing()
        .execute(connection)
        .await?;

    insert_into(players::table)
        .values(&Player {
            id: new_game.id_b,
            name: name_b.to_owned(),
            platform: new_game.platform_b,
            api_key: None,
            rcode_check_code: None,
        })
        .on_conflict(players::id)
        .do_nothing()
        .execute(connection)
        .await?;

    insert_into(player_ratings::table)
        .values(&PlayerRating {
            id: new_game.id_a,
            char_id: new_game.char_a,
            value: new_game.value_a,
            control: new_game.control_a,
        })
        .on_conflict((player_ratings::id, player_ratings::char_id))
        .do_nothing()
        .execute(connection)
        .await?;

    insert_into(player_ratings::table)
        .values(&PlayerRating {
            id: new_game.id_b,
            char_id: new_game.char_b,
            value: new_game.value_b,
            control: new_game.control_b,
        })
        .on_conflict((player_ratings::id, player_ratings::char_id))
        .do_nothing()
        .execute(connection)
        .await?;

    Ok(())
}

#[derive(diesel::QueryableByName)]
struct NameIdRow {
    #[diesel(sql_type = diesel::sql_types::Integer)]
    id: i32,
}

async fn get_or_create_name_id(
    connection: &mut AsyncPgConnection,
    name: &str,
    cache: &mut std::collections::HashMap<String, i32>,
) -> Result<i32, diesel::result::Error> {
    if let Some(id) = cache.get(name) {
        return Ok(*id);
    }
    let row = diesel::sql_query(
        "INSERT INTO name_catalog (name)
         VALUES ($1)
         ON CONFLICT (name) DO UPDATE SET name = EXCLUDED.name
         RETURNING id",
    )
    .bind::<diesel::sql_types::Text, _>(name)
    .get_result::<NameIdRow>(connection)
    .await?;
    cache.insert(name.to_owned(), row.id);
    Ok(row.id)
}

async fn store_replays(
    connection: &mut AsyncPgConnection,
    mut replays: Vec<crate::responses::Replay>,
    historical: bool,
) -> Result<usize, ReplayPullError> {
    replays.reverse();

    let mut new_games = 0usize;
    let mut name_cache: std::collections::HashMap<String, i32> =
        std::collections::HashMap::new();

    //Try to keep order if possible
    let mut seconds_offset = 0;

    // A record that fails to parse here came from a response that already
    // decrypted and deserialized, so the session is healthy and a new one
    // cannot fix the record; skip it instead of pausing pulling.
    macro_rules! field_or_skip {
        ($parse:expr, $field:literal, $value:expr) => {
            match $parse {
                Ok(parsed) => parsed,
                Err(_) => {
                    warn!("Skipping replay with invalid {}: {}", $field, $value);
                    continue;
                }
            }
        };
    }

    for r in replays {
        let game_timestamp = field_or_skip!(
            NaiveDateTime::parse_from_str(&r.timestamp, "%Y-%m-%d %H:%M:%S"),
            "timestamp",
            r.timestamp
        );

        let fixed_timestamp;

        // If the game_timestamp is more than 2 seconds in the future, set it to current time
        if game_timestamp > Utc::now().naive_utc()
            && game_timestamp > Utc::now().naive_utc() + chrono::Duration::seconds(2)
        {
            fixed_timestamp = Some(chrono::SubsecRound::round_subsecs(
                Utc::now().naive_utc() + chrono::Duration::seconds(seconds_offset),
                0,
            ));
        } else {
            fixed_timestamp = None;
        }

        let name_a = r.player1.name.clone();
        let name_b = r.player2.name.clone();
        let name_a_id = get_or_create_name_id(connection, &name_a, &mut name_cache).await?;
        let name_b_id = get_or_create_name_id(connection, &name_b, &mut name_cache).await?;

        let new_game = Game {
            timestamp: game_timestamp,
            real_timestamp: fixed_timestamp,
            id_a: field_or_skip!(r.player1.id.parse::<i64>(), "player 1 id", r.player1.id),
            name_a_id,
            char_a: field_or_skip!(
                i16::try_from(r.player1_character),
                "player 1 character",
                r.player1_character
            ),
            platform_a: field_or_skip!(
                i16::try_from(r.player1.platform),
                "player 1 platform",
                r.player1.platform
            ),
            control_a: control_type_for_replay(game_timestamp, r.player1_control_type),
            id_b: field_or_skip!(r.player2.id.parse::<i64>(), "player 2 id", r.player2.id),
            name_b_id,
            char_b: field_or_skip!(
                i16::try_from(r.player2_character),
                "player 2 character",
                r.player2_character
            ),
            platform_b: field_or_skip!(
                i16::try_from(r.player2.platform),
                "player 2 platform",
                r.player2.platform
            ),
            control_b: control_type_for_replay(game_timestamp, r.player2_control_type),
            winner: field_or_skip!(i16::try_from(r.winner), "winner", r.winner),
            game_floor: field_or_skip!(i16::try_from(r.floor), "floor", r.floor),
            value_a: r.player1.rating,
            value_b: r.player2.rating,
        };

        if historical {
            if let Err(e) =
                update_player_info_historical(connection, &new_game, &name_a, &name_b).await
            {
                error!("update_player_info_historical failed: {e}");
            }
        } else if let Err(e) = update_player_info(connection, &new_game, &name_a, &name_b).await {
            error!("update_player_info failed: {e}");
        }

        let count = insert_into(games::table)
            .values(&new_game)
            .on_conflict_do_nothing()
            .execute(connection)
            .await?;

        if count > 0 {
            crate::alias_history::record_game_names(
                connection,
                new_game.id_a,
                &name_a,
                new_game.id_b,
                &name_b,
                new_game.real_timestamp.unwrap_or(new_game.timestamp),
            )
            .await?;
            if fixed_timestamp.is_some() {
                seconds_offset += 1;
                debug!(
                    "Fixing timestamp {} -> {} - {} vs {}",
                    r.timestamp,
                    fixed_timestamp.unwrap(),
                    r.player1.name,
                    r.player2.name
                );
            }

            new_games += 1;
        }
    }

    Ok(new_games)
}

async fn get_token_with_retry() -> Result<String, String> {
    match ggst_api::get_token(true).await {
        Ok(token) => Ok(token),
        Err(first_error) => {
            warn!(error = %first_error, "Could not get GGST API session; retrying once");
            tokio::time::sleep(Duration::from_millis(750)).await;
            match ggst_api::get_token(true).await {
                Ok(token) => Ok(token),
                Err(second_error) => {
                    error!(error = %second_error, "Could not get GGST API session after retry");
                    crate::alerts::notify_request_failure("GGST login/token", &second_error).await;
                    Err(second_error)
                }
            }
        }
    }
}

#[derive(diesel::QueryableByName)]
struct LatestReplayTimestampRow {
    #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Timestamp>)]
    timestamp: Option<NaiveDateTime>,
}

async fn latest_replay_timestamp(
    connection: &mut AsyncPgConnection,
) -> Result<Option<NaiveDateTime>, diesel::result::Error> {
    let row = diesel::sql_query(
        "SELECT MAX(COALESCE(real_timestamp, timestamp)) AS timestamp FROM games",
    )
    .get_result::<LatestReplayTimestampRow>(connection)
    .await?;
    Ok(row.timestamp)
}

async fn existing_game_count(
    connection: &mut AsyncPgConnection,
    replays: &[crate::responses::Replay],
) -> Result<(i64, i64), diesel::result::Error> {
    let mut existing_query = games::table
        .filter(sql::<diesel::sql_types::Bool>("FALSE"))
        .into_boxed();
    let mut checked: i64 = 0;
    for r in replays {
        let (Ok(ts), Ok(id_a), Ok(id_b)) = (
            NaiveDateTime::parse_from_str(&r.timestamp, "%Y-%m-%d %H:%M:%S"),
            r.player1.id.parse::<i64>(),
            r.player2.id.parse::<i64>(),
        ) else {
            continue;
        };
        checked += 1;
        existing_query = existing_query.or_filter(
            games::timestamp
                .eq(ts)
                .and(games::id_a.eq(id_a))
                .and(games::id_b.eq(id_b)),
        );
    }
    let existing = if checked > 0 {
        existing_query.count().get_result(connection).await?
    } else {
        0
    };
    Ok((checked, existing))
}

async fn grab_games(
    connection: &mut AsyncPgConnection,
    token: &str,
) -> Result<ReplayPullStats, ReplayPullError> {
    let started = Instant::now();
    debug!("Grabbing replays");

    let mut replays = Vec::new();
    let mut pages_fetched = 0;
    let mut known = 0;
    let mut stop_reason = ReplayStopReason::PageLimit;

    for page in 0..MAX_REPLAY_PAGES {
        let page_replays = match ggst_api::get_replay_page(token, page).await {
            Ok(r) => r,
            Err(e) if page > 0 && !e.blocks_session() => {
                warn!(
                    "get_replay_page({page}) failed during catch-up, using the {} replays fetched so far: {e}",
                    replays.len()
                );
                stop_reason = ReplayStopReason::PartialError;
                break;
            }
            Err(e) if e.blocks_session() => return Err(ReplayPullError::Session(e.to_string())),
            Err(e) => return Err(ReplayPullError::Transient(e.to_string())),
        };

        pages_fetched += 1;
        let page_len = page_replays.len();

        // Pagination stops when an entire page already exists in the database
        // (primary-key lookups), which means this fetch has bridged into the
        // previous cycle's data. Existence is checked per game rather than by
        // comparing timestamps: client clocks skew in both directions, so a
        // single stray timestamp must not end pagination early. A partially
        // known boundary page keeps paginating one more page.
        let (checked, existing) = existing_game_count(connection, &page_replays).await?;
        known += usize::try_from(existing).unwrap_or(0);

        replays.extend(page_replays);

        if let Some(reason) = replay_page_stop_reason(page_len, checked, existing) {
            stop_reason = reason;
            break;
        }
    }

    if stop_reason == ReplayStopReason::PageLimit {
        warn!(
            "Catch-up depth exhausted after {pages_fetched} pages without reaching already-stored games; older games in this window are likely lost"
        );
    }

    let num_replays = replays.len();
    debug!("Got {num_replays} replays over {pages_fetched} pages.");
    let newest = replays
        .iter()
        .filter_map(|replay| {
            NaiveDateTime::parse_from_str(&replay.timestamp, "%Y-%m-%d %H:%M:%S").ok()
        })
        .max();
    let oldest = replays
        .iter()
        .filter_map(|replay| {
            NaiveDateTime::parse_from_str(&replay.timestamp, "%Y-%m-%d %H:%M:%S").ok()
        })
        .min();

    let new_matches = store_replays(connection, replays, false).await?;

    debug!("Grabbing replays - Done");
    Ok(ReplayPullStats {
        pages: pages_fetched,
        entries: num_replays,
        known,
        new_matches,
        stop_reason,
        elapsed: started.elapsed(),
        newest,
        oldest,
    })
}

fn replay_catalog_reached_end(error: &ggst_api::ReplayPageError) -> bool {
    // The replay endpoint answers page indices past the end of the catalog
    // with server status 1 instead of an empty list.
    error.to_string().contains("GGST server returned status 1")
}

enum RecoveryPartitionResult {
    Complete,
    Saturated,
}

async fn fetch_recovery_replay_page(
    token: &str,
    page: usize,
    params: crate::requests::ReplayQueryParams,
) -> Result<Vec<crate::responses::Replay>, ReplayPullError> {
    match ggst_api::get_replay_page_with_query(token, page, params).await {
        Ok(replays) => Ok(replays),
        Err(error) if error.blocks_session() => {
            let message = format!("replay recovery page {page} failed: {error}");
            ggst_api::block_session(token, &message).await;
            Err(ReplayPullError::Session(message))
        }
        Err(error) => Err(ReplayPullError::Transient(format!(
            "replay recovery page {page} failed: {error}"
        ))),
    }
}

async fn crawl_recovery_partition(
    connection: &mut AsyncPgConnection,
    token: &str,
    params: &crate::requests::ReplayQueryParams,
    recover_since: NaiveDateTime,
    pages_fetched: &mut usize,
) -> Result<RecoveryPartitionResult, ReplayPullError> {
    for page in 0..REPLAY_CATALOG_PAGE_LIMIT {
        let page_replays = fetch_recovery_replay_page(token, page, params.clone()).await?;
        if page_replays.is_empty() {
            debug!(page, ?params, "Replay recovery partition reached an empty page");
            return Ok(RecoveryPartitionResult::Complete);
        }

        let current_time = Utc::now().naive_utc();
        let mut oldest: Option<NaiveDateTime> = None;
        let mut newest: Option<NaiveDateTime> = None;
        for replay in &page_replays {
            if let Ok(raw_timestamp) =
                NaiveDateTime::parse_from_str(&replay.timestamp, "%Y-%m-%d %H:%M:%S")
            {
                // Match the future-clock correction used when storing games so
                // skewed client timestamps do not move the recovery boundary.
                let timestamp = if raw_timestamp > current_time + chrono::Duration::seconds(2) {
                    current_time
                } else {
                    raw_timestamp
                };
                oldest = Some(oldest.map_or(timestamp, |current| current.min(timestamp)));
                newest = Some(newest.map_or(timestamp, |current| current.max(timestamp)));
            }
        }

        let page_len = page_replays.len();
        let (checked, existing) = existing_game_count(connection, &page_replays).await?;
        let all_known = checked > 0 && existing == checked;

        if newest.is_some_and(|newest| newest < recover_since) {
            return Ok(RecoveryPartitionResult::Complete);
        }

        if !all_known {
            connection
                .transaction::<_, ReplayPullError, _>(|conn| {
                    async move { store_replays(conn, page_replays, true).await }.scope_boxed()
                })
                .await?;
        }
        *pages_fetched += 1;
        debug!(
            page,
            page_len,
            all_known,
            ?params,
            "Replay recovery page processed"
        );

        if all_known && oldest.is_some_and(|oldest| oldest <= recover_since) {
            return Ok(RecoveryPartitionResult::Complete);
        }
        if page_len < ggst_api::REPLAYS_PER_PAGE {
            return Ok(RecoveryPartitionResult::Complete);
        }
    }

    Ok(RecoveryPartitionResult::Saturated)
}

fn split_recovery_filter(
    params: &crate::requests::ReplayQueryParams,
) -> Vec<crate::requests::ReplayQueryParams> {
    if params.min_rank < params.max_rank {
        let mid = params.min_rank + (params.max_rank - params.min_rank) / 2;
        let mut left = params.clone();
        left.max_rank = mid;
        let mut right = params.clone();
        right.min_rank = mid + 1;
        return vec![left, right];
    }
    if params.winner == 0 {
        let mut player_one = params.clone();
        player_one.winner = 1;
        let mut player_two = params.clone();
        player_two.winner = 2;
        return vec![player_one, player_two];
    }
    if params.char_2 == -1 {
        return (0..crate::CHAR_NAMES.len() as i64)
            .map(|char_id| {
                let mut child = params.clone();
                child.char_2 = char_id;
                child
            })
            .collect();
    }
    Vec::new()
}

async fn recover_older_replays(
    connection: &mut AsyncPgConnection,
    token: &str,
    recover_since: NaiveDateTime,
) -> Result<(), ReplayPullError> {
    let mut pending = std::collections::VecDeque::new();
    for char_idx in 0..crate::CHAR_NAMES.len() {
        let mut params = crate::requests::ReplayQueryParams::default();
        params.char_1 = char_idx as i64;
        pending.push_back(params);
    }

    let mut pages_fetched = 0usize;
    let mut partitions = 0usize;
    while let Some(params) = pending.pop_front() {
        partitions += 1;
        match crawl_recovery_partition(
            connection,
            token,
            &params,
            recover_since,
            &mut pages_fetched,
        )
        .await?
        {
            RecoveryPartitionResult::Complete => {}
            RecoveryPartitionResult::Saturated => {
                let children = split_recovery_filter(&params);
                if children.is_empty() {
                    warn!(
                        ?params,
                        "Replay recovery partition saturated and cannot be split further; older games might be missing"
                    );
                } else {
                    info!(
                        ?params,
                        children = children.len(),
                        "Splitting saturated replay recovery partition"
                    );
                    for child in children {
                        pending.push_back(child);
                    }
                }
            }
        }
    }

    info!(
        partitions,
        pages = pages_fetched,
        %recover_since,
        "Older replay recovery finished"
    );
    Ok(())
}

pub async fn recover_replays_back_minutes(
    state: crate::AppState,
    minutes: i64,
) -> Result<(), String> {
    if minutes <= 0 {
        return Err("minutes must be greater than 0".to_owned());
    }
    let token = crate::ggst_api::get_token(true).await?;
    let mut connection = state
        .db_pool
        .get()
        .await
        .map_err(|error| format!("Could not get database connection: {error}"))?;
    let latest = latest_replay_timestamp(&mut connection)
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "No stored games to use as replay recovery boundary".to_owned())?;
    let recover_since = latest - chrono::Duration::minutes(minutes);
    info!(%recover_since, minutes, "Starting manual older replay recovery");
    recover_older_replays(&mut connection, &token, recover_since)
        .await
        .map_err(|error| error.to_string())
}

pub async fn backfill_replays(
    connection: &mut AsyncPgConnection,
    token: &str,
    start_page: usize,
    page_count: usize,
) -> Result<(), String> {
    if page_count == 0 {
        return Ok(());
    }
    info!(start_page, page_count, "Starting replay backfill");
    let mut total_entries = 0usize;
    let mut total_new = 0usize;
    let mut last_completed_page: Option<usize> = None;

    for offset in 0..page_count {
        let page = start_page + offset;
        let page_replays = match ggst_api::get_replay_page(token, page).await {
            Ok(replays) => replays,
            Err(error) if replay_catalog_reached_end(&error) => {
                info!(
                    page,
                    "Replay catalog ended before page {page}; stopping backfill"
                );
                break;
            }
            Err(error) if error.blocks_session() => {
                let message = format!("backfill replay page {page} failed: {error}");
                ggst_api::block_session(token, &message).await;
                return Err(message);
            }
            Err(error) => {
                return Err(format!("backfill replay page {page} failed: {error}"));
            }
        };

        if page_replays.is_empty() {
            info!(page, "Backfill reached an empty replay page; stopping");
            break;
        }

        let page_len = page_replays.len();
        let oldest = page_replays
            .iter()
            .filter_map(|replay| {
                NaiveDateTime::parse_from_str(&replay.timestamp, "%Y-%m-%d %H:%M:%S").ok()
            })
            .min();
        let newest = page_replays
            .iter()
            .filter_map(|replay| {
                NaiveDateTime::parse_from_str(&replay.timestamp, "%Y-%m-%d %H:%M:%S").ok()
            })
            .max();

        let inserted = connection
            .transaction::<_, ReplayPullError, _>(|conn| {
                async move { store_replays(conn, page_replays, true).await }.scope_boxed()
            })
            .await
            .map_err(|error| error.to_string())?;

        total_entries += page_len;
        total_new += inserted;
        last_completed_page = Some(page);
        info!(
            page,
            entries = page_len,
            inserted,
            total_entries,
            total_new,
            oldest = ?oldest,
            newest = ?newest,
            "Backfilled replay page"
        );

        if page_len < ggst_api::REPLAYS_PER_PAGE {
            info!(page, "Backfill reached a partial replay page; stopping");
            break;
        }
        if offset + 1 < page_count {
            tokio::time::sleep(Duration::from_millis(BACKFILL_PAGE_DELAY_MS)).await;
        }
    }

    info!(
        last_completed_page = ?last_completed_page,
        total_entries,
        total_new,
        "Replay backfill finished"
    );
    Ok(())
}

#[cfg(test)]
mod recovery_filter_tests {
    use super::split_recovery_filter;
    use crate::requests::ReplayQueryParams;

    #[test]
    fn splits_rank_range_into_covering_halves() {
        let mut params = ReplayQueryParams::default();
        params.char_1 = 3;
        let children = split_recovery_filter(&params);
        assert_eq!(children.len(), 2);
        assert_eq!(children[0].min_rank, params.min_rank);
        assert_eq!(children[0].max_rank + 1, children[1].min_rank);
        assert_eq!(children[1].max_rank, params.max_rank);
    }

    #[test]
    fn splits_winner_after_rank_is_fixed() {
        let mut params = ReplayQueryParams::default();
        params.char_1 = 0;
        params.min_rank = 5;
        params.max_rank = 5;
        let children = split_recovery_filter(&params);
        assert_eq!(children.len(), 2);
        assert_eq!(
            children.iter().map(|child| child.winner).collect::<Vec<_>>(),
            vec![1, 2]
        );
    }

    #[test]
    fn splits_second_character_after_rank_and_winner_are_fixed() {
        let mut params = ReplayQueryParams::default();
        params.char_1 = 0;
        params.min_rank = 0;
        params.max_rank = 0;
        params.winner = 1;
        let children = split_recovery_filter(&params);
        assert_eq!(children.len(), crate::CHAR_NAMES.len());
        assert!(children.iter().all(|child| child.char_2 >= 0));
    }

    #[test]
    fn returns_no_children_when_filter_is_fully_specified() {
        let mut params = ReplayQueryParams::default();
        params.char_1 = 0;
        params.char_2 = 1;
        params.min_rank = 0;
        params.max_rank = 0;
        params.winner = 1;
        assert!(split_recovery_filter(&params).is_empty());
    }
}

#[cfg(test)]
mod control_type_tests {
    use super::control_type_for_replay;
    use chrono::NaiveDate;

    fn timestamp(year: i32, month: u32, day: u32) -> chrono::NaiveDateTime {
        NaiveDate::from_ymd_opt(year, month, day)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap()
    }

    #[test]
    fn replays_before_nexus_release_are_classic() {
        assert_eq!(control_type_for_replay(timestamp(2026, 12, 10), 1), Some(0));
    }

    #[test]
    fn release_day_uses_reported_known_type_and_nulls_unknown_values() {
        let release_day = timestamp(2026, 12, 11);
        assert_eq!(control_type_for_replay(release_day, 0), Some(0));
        assert_eq!(control_type_for_replay(release_day, 1), Some(1));
        assert_eq!(control_type_for_replay(release_day, 2), None);
        assert_eq!(control_type_for_replay(release_day, -1), None);
    }
}

#[cfg(test)]
mod control_storage_tests {
    use super::update_player_info;
    use crate::models::Game;
    use crate::schema::{player_ratings, players};
    use diesel::prelude::*;
    use diesel_async::{
        pooled_connection::AsyncDieselConnectionManager, AsyncPgConnection, RunQueryDsl,
    };
    use std::collections::HashSet;

    const PLAYER_A: i64 = 9_000_000_000_001;
    const PLAYER_B: i64 = 9_000_000_000_002;

    fn game(control_a: i16, control_b: i16, value_a: i64, value_b: i64) -> Game {
        Game {
            timestamp: chrono::NaiveDate::from_ymd_opt(2026, 12, 16)
                .unwrap()
                .and_hms_opt(12, 0, 0)
                .unwrap(),
            id_a: PLAYER_A,
            name_a_id: 1,
            char_a: 0,
            platform_a: 3,
            control_a: Some(control_a),
            id_b: PLAYER_B,
            name_b_id: 2,
            char_b: 1,
            platform_b: 3,
            control_b: Some(control_b),
            winner: 1,
            game_floor: 10,
            value_a,
            value_b,
            real_timestamp: None,
        }
    }

    #[tokio::test]
    #[ignore = "requires migrated disposable TEST_DATABASE_URL"]
    async fn rating_control_follows_latest_game_and_is_read_back_per_character() {
        let pool = bb8::Pool::builder()
            .build(AsyncDieselConnectionManager::<AsyncPgConnection>::new(
                std::env::var("TEST_DATABASE_URL").unwrap(),
            ))
            .await
            .unwrap();
        let mut db = pool.get().await.unwrap();

        let cleanup = |ids: [i64; 2]| {
            (
                diesel::delete(player_ratings::table.filter(player_ratings::id.eq_any(ids))),
                diesel::delete(players::table.filter(players::id.eq_any(ids))),
            )
        };
        let (delete_ratings, delete_players) = cleanup([PLAYER_A, PLAYER_B]);
        delete_ratings.execute(&mut db).await.unwrap();
        delete_players.execute(&mut db).await.unwrap();

        // First game: A plays Classic, B plays Nexus.
        update_player_info(
            &mut db,
            &game(0, 1, 1000, 1010),
            "ControlTestA",
            "ControlTestB",
        )
        .await
        .unwrap();
        let ids: HashSet<i64> = [PLAYER_A, PLAYER_B].into_iter().collect();
        let controls = crate::db::get_latest_controls(ids.clone(), &mut db)
            .await
            .unwrap();
        assert_eq!(controls.get(&(PLAYER_A, 0)), Some(&Some(0)));
        assert_eq!(controls.get(&(PLAYER_B, 1)), Some(&Some(1)));

        // Second game: both switch control type, the stored value must follow.
        update_player_info(
            &mut db,
            &game(1, 0, 1020, 1030),
            "ControlTestA",
            "ControlTestB",
        )
        .await
        .unwrap();
        let controls = crate::db::get_latest_controls(ids, &mut db).await.unwrap();
        assert_eq!(controls.get(&(PLAYER_A, 0)), Some(&Some(1)));
        assert_eq!(controls.get(&(PLAYER_B, 1)), Some(&Some(0)));

        // Rating value is still updated alongside the control.
        let value: i64 = player_ratings::table
            .filter(
                player_ratings::id
                    .eq(PLAYER_A)
                    .and(player_ratings::char_id.eq(0)),
            )
            .select(player_ratings::value)
            .first(&mut db)
            .await
            .unwrap();
        assert_eq!(value, 1020);

        // A player we never stored has no entry.
        let none = crate::db::get_latest_controls([PLAYER_B + 100].into_iter().collect(), &mut db)
            .await
            .unwrap();
        assert!(none.is_empty());

        let (delete_ratings, delete_players) = cleanup([PLAYER_A, PLAYER_B]);
        delete_ratings.execute(&mut db).await.unwrap();
        delete_players.execute(&mut db).await.unwrap();
    }
}

#[cfg(test)]
mod leaderboard_tests {
    use super::*;
    use crate::responses::LeaderboardEntry;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FakeSource {
        calls: AtomicUsize,
        fail_character: Option<i64>,
    }
    impl FakeSource {
        fn new(fail_character: Option<i64>) -> Self {
            Self {
                calls: AtomicUsize::new(0),
                fail_character,
            }
        }
    }
    impl LeaderboardSource for FakeSource {
        async fn legend(&self) -> Result<Vec<LeaderboardEntry>, String> {
            Ok(vec![])
        }
        async fn mr(&self, page: i64, character: i64) -> Result<Vec<LeaderboardEntry>, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if page == 1 && self.fail_character == Some(character) {
                return Err("HTTP 503 Service Unavailable".into());
            }
            if page > 0 {
                return Ok(vec![]);
            }
            Ok((0..20)
                .map(|i| LeaderboardEntry {
                    rank: i + 1,
                    player_id: i.to_string(),
                    player_name: "Test".into(),
                    char_id: character.max(0),
                    rating: 1000,
                })
                .collect())
        }
        async fn lp(&self, _: i64, _: i64) -> Result<Vec<LeaderboardEntry>, String> {
            Ok(vec![])
        }
        async fn pause(&self) {}
    }

    #[tokio::test]
    async fn late_page_failure_produces_no_publishable_snapshot() {
        let source = FakeSource::new(Some(crate::CHAR_NAMES.len() as i64 - 1));
        let error = fetch_global_leaderboards(&source).await.unwrap_err();
        assert!(error.contains("503"));
        assert!(AtomicUsize::load(&source.calls, Ordering::SeqCst) > crate::CHAR_NAMES.len());
    }

    #[tokio::test]
    async fn global_leaderboard_can_be_fetched_before_character_boards() {
        let source = FakeSource::new(Some(0));
        let (key, data) = fetch_global_leaderboard(&source).await.unwrap();

        assert_eq!(key, "leaderboard_all");
        assert_eq!(serde_json::from_str::<Vec<LeaderboardEntry>>(&data).unwrap().len(), 20);
        assert_eq!(AtomicUsize::load(&source.calls, Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn successful_crawl_contains_every_leaderboard() {
        let snapshot = fetch_global_leaderboards(&FakeSource::new(None))
            .await
            .unwrap();
        assert_eq!(snapshot.len(), crate::CHAR_NAMES.len() + 1);
        assert_eq!(snapshot[0].0, "leaderboard_all");
        for (index, (key, data)) in snapshot.iter().skip(1).enumerate() {
            assert_eq!(key, &format!("leaderboard_char_{index}"));
            assert_eq!(
                serde_json::from_str::<Vec<LeaderboardEntry>>(data)
                    .unwrap()
                    .len(),
                20
            );
        }
    }

}
