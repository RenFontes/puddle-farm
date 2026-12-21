use axum::extract::{Path, Query};
use axum::http::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, ORIGIN};
use axum::http::Method;
use axum::{extract::State, http::StatusCode, response::Json, routing::get, Router};
use bb8::PooledConnection;
use diesel_async::{pooled_connection::AsyncDieselConnectionManager, AsyncPgConnection};
use handlers::common::TagResponse;
use models::Player;
use serde::{Deserialize, Serialize, Serializer};

fn serialize_i64_as_string<S: Serializer>(v: &i64, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&v.to_string())
}
use std::collections::{HashMap, HashSet};
use std::vec;
use tower_http::cors::{Any, CorsLayer};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::layer::SubscriberExt;
//use diesel::query_dsl::positional_order_dsl::{OrderColumn, PositionalOrderDsl, IntoOrderColumn};

use crate::models::PlayerRating;

type Pool = bb8::Pool<AsyncDieselConnectionManager<AsyncPgConnection>>;

type Connection<'a> = PooledConnection<'a, AsyncDieselConnectionManager<AsyncPgConnection>>;

#[derive(Clone)]
struct AppState {
    db_pool: Pool,
}

mod alias_history;
mod alerts;
mod db;
mod ggst_api;
mod handlers;
mod hourly_players;
mod models;
mod pull;
mod requests;
mod responses;
mod schema;
mod stats;

pub const CHAR_NAMES: &[(&str, &str)] = &[
    ("SO", "Sol"),
    ("KY", "Ky"),
    ("MA", "May"),
    ("AX", "Axl"),
    ("CH", "Chipp"),
    ("PO", "Potemkin"),
    ("FA", "Faust"),
    ("MI", "Millia"),
    ("ZA", "Zato-1"),
    ("RA", "Ramlethal"),
    ("LE", "Leo"),
    ("NA", "Nagoriyuki"),
    ("GI", "Giovanna"),
    ("AN", "Anji"),
    ("IN", "I-No"),
    ("GO", "Goldlewis"),
    ("JC", "Jack-O'"),
    ("HA", "Happy Chaos"),
    ("BA", "Baiken"),
    ("TE", "Testament"),
    ("BI", "Bridget"),
    ("SI", "Sin"),
    ("BE", "Bedman?"),
    ("AS", "Asuka"),
    ("JN", "Johnny"),
    ("EL", "Elphelt"),
    ("AB", "A.B.A."),
    ("SL", "Slayer"),
    ("DI", "Dizzy"),
    ("VE", "Venom"),
    ("UN", "Unika"),
    ("LU", "Lucy"),
    ("JA", "Jam"),
    ("RK", "Robo-Ky"),
    ("RG", "Ragna"),
];

async fn player(
    State(pools): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<crate::handlers::player::PlayerResponse>, (StatusCode, String)> {
    let mut db = pools.db_pool.get().await.unwrap();

    let (
        player_char,
        match_counts,
        top_chars,
        top_defeated,
        top_rating,
        top_global,
        tags,
        legend_keys,
    ) = match db::get_player_response_data(id, &mut db).await {
            Ok(response) => response,
            Err(e) => return Err((StatusCode::NOT_FOUND, e)),
        };

    match handlers::player::handle_get_player(
        player_char,
        match_counts,
        top_chars,
        top_defeated,
        top_rating,
        top_global,
        tags,
        legend_keys,
    )
    .await
    {
        Ok(response) => Ok(Json(response)),
        Err(e) => Err((StatusCode::NOT_FOUND, e)),
    }
}

async fn player_history(
    State(pools): State<AppState>,
    Path((player_id, char_id)): Path<(i64, String)>,
    Query(params): Query<handlers::player_history::PlayerHistoryQuery>,
) -> Result<Json<handlers::player_history::PlayerGamesResponse>, (StatusCode, String)> {
    let date_range = params.date_range().map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let char_id = match CHAR_NAMES.iter().position(|(c, _)| *c == char_id) {
        Some(id) => id as i16,
        None => {
            return Err((StatusCode::NOT_FOUND, "Character not found".to_string()));
        }
    };

    let mut db = pools.db_pool.get().await.unwrap();

    let count = params.count.unwrap_or(100) as i64;
    let offset = params.offset.unwrap_or(0) as i64;

    let games: Vec<models::GameWithNames> =
        match db::get_games(player_id, char_id, count, offset, date_range, &mut db).await {
            Ok(games) => games,
            Err(e) => return Err((StatusCode::NOT_FOUND, e)),
        };

    //Get tags
    let mut player_ids = HashSet::new();
    for game in &games {
        player_ids.insert(game.id_a);
        player_ids.insert(game.id_b);
    }
    let player_tags = match db::get_tags_from_player_list(player_ids, &mut db).await {
        Ok(tags) => tags,
        Err(_) => HashMap::new(),
    };
    let legend_keys = db::get_legend_keys(&mut db).await.unwrap_or_default();

    match handlers::player_history::handle_get_player_history(
        player_id,
        games,
        player_tags,
        legend_keys,
    )
    .await
    {
        Ok(response) => Ok(Json(response)),
        Err(e) => Err((StatusCode::NOT_FOUND, e)),
    }
}

#[derive(Deserialize, Default)]
struct RankingParams {
    count: Option<i64>,
    offset: Option<i64>,
    control: Option<String>,
}

fn ranking_pagination(params: &RankingParams) -> Result<(i64, i64), (StatusCode, String)> {
    let count = params.count.unwrap_or(100);
    let offset = params.offset.unwrap_or(0);
    if count <= 0 || offset < 0 {
        return Err((
            StatusCode::BAD_REQUEST,
            "count must be positive and offset must not be negative".to_owned(),
        ));
    }
    Ok((count.min(1000), offset))
}

fn ranking_control(params: &RankingParams) -> Result<Option<i16>, (StatusCode, String)> {
    match params.control.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(value) if value.eq_ignore_ascii_case("classic") => Ok(Some(0)),
        Some(value) if value.eq_ignore_ascii_case("nexus") => Ok(Some(1)),
        Some(value) => Err((
            StatusCode::BAD_REQUEST,
            format!("Unsupported control filter: {value}"),
        )),
    }
}

async fn top_legend(
    State(pools): State<AppState>,
    Query(params): Query<RankingParams>,
) -> Result<Json<handlers::top::RankResponse>, (StatusCode, String)> {
    let (count, offset) = ranking_pagination(&params)?;
    let control = ranking_control(&params)?;
    let mut db = pools
        .db_pool
        .get()
        .await
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
    db::get_leaderboard("legend", -1, count, offset, control, &mut db)
        .await
        .map(Json)
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error))
}

async fn top(
    State(pools): State<AppState>,
    Query(params): Query<RankingParams>,
) -> Result<Json<handlers::top::RankResponse>, (StatusCode, String)> {
    let (count, offset) = ranking_pagination(&params)?;
    let control = ranking_control(&params)?;
    let mut db = pools
        .db_pool
        .get()
        .await
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
    db::get_leaderboard("global", -1, count, offset, control, &mut db)
        .await
        .map(Json)
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error))
}

async fn top_char(
    State(pools): State<AppState>,
    Path(char_id): Path<String>,
    Query(params): Query<RankingParams>,
) -> Result<Json<handlers::top::RankResponse>, (StatusCode, String)> {
    let Some(char_id) = CHAR_NAMES
        .iter()
        .position(|(short, _)| *short == char_id)
    else {
        return Err((StatusCode::NOT_FOUND, "Character not found".to_string()));
    };
    let (count, offset) = ranking_pagination(&params)?;
    let control = ranking_control(&params)?;
    let mut db = pools
        .db_pool
        .get()
        .await
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
    db::get_leaderboard("character", char_id as i16, count, offset, control, &mut db)
        .await
        .map(Json)
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error))
}

async fn top_global_aggregated(
    State(pools): State<AppState>,
    Query(params): Query<RankingParams>,
) -> Result<Json<handlers::top::RankResponse>, (StatusCode, String)> {
    let (count, offset) = ranking_pagination(&params)?;
    let control = ranking_control(&params)?;
    let mut db = pools
        .db_pool
        .get()
        .await
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
    db::get_aggregated_leaderboard(count, offset, control, &mut db)
        .await
        .map(Json)
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error))
}

async fn characters() -> Result<Json<Vec<(&'static str, &'static str)>>, (StatusCode, String)> {
    Ok(Json(CHAR_NAMES.to_vec()))
}

async fn player_search(
    State(pools): State<AppState>,
    Query(search_params): Query<crate::handlers::search::SearchParams>,
) -> Result<Json<crate::handlers::search::SearchResponse>, (StatusCode, String)> {
    let mut db = pools.db_pool.get().await.unwrap();

    let data: Vec<(Player, PlayerRating)> = match db::find_player(search_params, &mut db).await {
        Ok(data) => data,
        Err(e) => return Err((StatusCode::NOT_FOUND, e)),
    };

    //TODO tags

    match handlers::search::player_search(data).await {
        Ok(response) => Ok(Json(response)),
        Err(e) => Err((StatusCode::NOT_FOUND, e)),
    }
}

fn claim_rating_sync(player_id: i64) -> bool {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    static LAST_SYNC: OnceLock<Mutex<HashMap<i64, Instant>>> = OnceLock::new();
    let mut requests = LAST_SYNC
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap();
    let now = Instant::now();
    let allowed = requests
        .get(&player_id)
        .is_none_or(|last| now.duration_since(*last) >= Duration::from_secs(60));
    if allowed {
        if requests.len() >= 1024 {
            requests.retain(|_, last| now.duration_since(*last) < Duration::from_secs(60));
        }
        requests.insert(player_id, now);
    }
    allowed
}

async fn rating_sync (
    State(pools): State<AppState>,
    Path(player_id): Path<i64>,
) -> Result<Json<String>, (StatusCode, String)> {
    if !std::fs::exists("token.txt").unwrap_or(false) {
        return Err((
            StatusCode::NOT_FOUND,
            "GGST is not connected, patch?".to_string(),
        ));
    }

    if !claim_rating_sync(player_id) {
        return Err((
            StatusCode::TOO_MANY_REQUESTS,
            "Rating sync is limited to once per minute".to_string(),
        ));
    }

    let mut db = pools.db_pool.get().await.unwrap();

    let json_response = match ggst_api::get_player_stats(player_id.to_string()).await {
        Ok(json) => json,
        Err(e) => {
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Failed to get player stats: {}", e),
            ));
        }
    };

    match handlers::rating_sync::parse_player_stats_and_update_ratings(player_id, &json_response, &mut db).await {
        Ok(updated_ratings) => {
            if updated_ratings.is_empty() {
                Ok(Json("No ratings to update".to_string()))
            } else {
                let count = updated_ratings.len();
                Ok(Json(format!("Updated {} character ratings", count)))
            }
        },
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to update ratings: {}", e),
        )),
    }
}

#[derive(Serialize)]
struct SettingsResponse {
    #[serde(serialize_with = "serialize_i64_as_string")]
    id: i64,
    name: String,
}
async fn settings(
    State(pools): State<AppState>,
    Path(key): Path<String>,
) -> Result<Json<SettingsResponse>, (StatusCode, String)> {
    let mut db = pools.db_pool.get().await.unwrap();

    let player_rating = match db::get_player_id_and_name_using_key(key, &mut db).await {
        Ok(player_rating) => player_rating,
        Err(_) => {
            return Err((StatusCode::NOT_FOUND, "Player not found".to_string()));
        }
    };

    Ok(Json(SettingsResponse {
        id: player_rating.0,
        name: player_rating.1,
    }))
}

async fn alias(
    State(pools): State<AppState>,
    Path(player_id): Path<i64>,
) -> Result<Json<Vec<String>>, (StatusCode, String)> {
    let mut db = pools.db_pool.get().await.unwrap();

    let alias: Vec<String> = match db::get_aliases(player_id, &mut db).await {
        Ok(alias) => alias,
        Err(_) => {
            return Err((StatusCode::NOT_FOUND, "Player not found".to_string()));
        }
    };

    Ok(Json(alias))
}

#[derive(Serialize)]
struct RatingsResponse {
    timestamp: String,
    rating: i64,
}
#[derive(Deserialize, Default)]
struct RatingsParams {
    pre_vanquisher: Option<bool>,
}

async fn ratings(
    State(pools): State<AppState>,
    Path((player_id, char_id, duration)): Path<(i64, String, i32)>,
    Query(params): Query<RatingsParams>,
) -> Result<Json<Vec<RatingsResponse>>, (StatusCode, String)> {
    let char_id = match CHAR_NAMES.iter().position(|(c, _)| *c == char_id) {
        Some(id) => id as i16,
        None => {
            return Err((StatusCode::NOT_FOUND, "Character not found".to_string()));
        }
    };

    let mut db = pools.db_pool.get().await.unwrap();

    let results = match db::get_ratings(player_id, char_id, duration, params.pre_vanquisher.unwrap_or(false), &mut db).await {
        Ok(results) => results,
        Err(e) => {
            return Err((StatusCode::NOT_FOUND, e));
        }
    };

    let ratings = results
        .iter()
        .map(|p| RatingsResponse {
            timestamp: p.timestamp.to_string(),
            rating: p.value,
        })
        .collect();

    Ok(Json(ratings))
}

#[derive(Serialize)]
struct MatchupCharResponse {
    char_name: String,
    char_short: String,
    matchups: Vec<MatchupEntry>,
}

#[derive(Serialize)]
struct MatchupEntry {
    char_name: String,
    char_short: String,
    wins: i64,
    total_games: i64,
}

async fn player_matchups(
    State(pools): State<AppState>,
    Path((player_id, char_id, duration)): Path<(i64, String, i32)>,
) -> Result<Json<MatchupCharResponse>, (StatusCode, String)> {
    let char_id = match CHAR_NAMES.iter().position(|(c, _)| *c == char_id) {
        Some(id) => id as i16,
        None => {
            return Err((StatusCode::NOT_FOUND, "Character not found".to_string()));
        }
    };

    let mut db = pools.db_pool.get().await.unwrap();

    let char_matchup = match db::get_matchups(player_id, char_id, duration, &mut db).await {
        Ok(char_matchup) => char_matchup,
        Err(e) => {
            return Err((StatusCode::NOT_FOUND, e));
        }
    };

    Ok(Json(MatchupCharResponse {
        char_short: CHAR_NAMES[char_id as usize].1.to_string(),
        char_name: CHAR_NAMES[char_id as usize].0.to_string(),
        matchups: char_matchup
            .iter()
            .map(|m| MatchupEntry {
                char_name: CHAR_NAMES[m.opponent_char as usize].1.to_string(),
                char_short: CHAR_NAMES[m.opponent_char as usize].0.to_string(),
                wins: m.wins,
                total_games: m.total_games,
            })
            .collect(),
    }))
}

#[derive(Serialize)]
struct StatsResponse {
    timestamp: String,
    total_games: i64,
    one_month_games: i64,
    one_week_games: i64,
    one_day_games: i64,
    one_hour_games: i64,
    total_players: i64,
    one_month_players: i64,
    one_week_players: i64,
    one_day_players: i64,
    one_hour_players: i64,
}

#[derive(Deserialize)]
struct HourlyPlayersQuery {
    range: Option<String>,
}

#[derive(Serialize)]
struct HourlyPlayersResponse {
    points: Vec<hourly_players::HourlyPlayerPoint>,
}

async fn hourly_players(
    State(pools): State<AppState>,
    Query(query): Query<HourlyPlayersQuery>,
) -> Result<Json<HourlyPlayersResponse>, (StatusCode, String)> {
    let range = hourly_players::HourlyRange::parse(query.range.as_deref())
        .map_err(|error| (StatusCode::BAD_REQUEST, error))?;
    let mut db = pools
        .db_pool
        .get()
        .await
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
    let points = hourly_players::points(&mut db, range)
        .await
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
    Ok(Json(HourlyPlayersResponse { points }))
}

async fn stats(State(pools): State<AppState>) -> Result<Json<StatsResponse>, (StatusCode, String)> {
    let mut db = pools.db_pool.get().await.map_err(|error| {
        (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
    })?;
    let stats = crate::stats::get_stats(&mut db)
        .await
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;

    let crate::stats::Stats {
        timestamp,
        total_games,
        one_month_games,
        one_week_games,
        one_day_games,
        one_hour_games,
        total_players,
        one_month_players,
        one_week_players,
        one_day_players,
        one_hour_players,
    } = stats;

    Ok(Json(StatsResponse {
        timestamp,
        total_games,
        one_month_games,
        one_week_games,
        one_day_games,
        one_hour_games,
        total_players,
        one_month_players,
        one_week_players,
        one_day_players,
        one_hour_players,
    }))
}

#[derive(Serialize)]
struct PopularityResultChar {
    name: String,
    value: i64,
}
#[derive(Serialize)]
struct PopularityResult {
    per_player: Vec<PopularityResultChar>,
    per_character: Vec<PopularityResultChar>,
    per_player_total: i64,
    per_character_total: i64,
    last_update: String,
}
async fn popularity(
    State(pools): State<AppState>,
) -> Result<Json<PopularityResult>, (StatusCode, String)> {
    let mut db = pools.db_pool.get().await.map_err(|error| {
        (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
    })?;
    let results = crate::stats::get_popularity_cached(&mut db)
        .await
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;

    Ok(Json(PopularityResult {
        per_player: results
            .per_player
            .iter()
            .map(|p| PopularityResultChar {
                name: p.0.clone(),
                value: p.1,
            })
            .collect(),
        per_character: results
            .per_character
            .iter()
            .map(|p| PopularityResultChar {
                name: p.0.clone(),
                value: p.1,
            })
            .collect(),
        per_player_total: results.per_player_total,
        per_character_total: results.per_character_total,
        last_update: results.last_update,
    }))
}

async fn matchups(
    State(pools): State<AppState>,
) -> Result<Json<crate::stats::MatchupsResponse>, (StatusCode, String)> {
    let mut db = pools.db_pool.get().await.map_err(|error| {
        (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
    })?;
    let results = crate::stats::get_matchups(&mut db)
        .await
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
    Ok(Json(results))
}

#[derive(Serialize)]
struct Supporter {
    #[serde(serialize_with = "serialize_i64_as_string")]
    id: i64,
    name: String,
    tags: Vec<TagResponse>,
}
async fn supporters(
    State(pools): State<AppState>,
) -> Result<Json<Vec<Supporter>>, (StatusCode, String)> {
    let mut db = pools.db_pool.get().await.unwrap();

    let supporters: Vec<(i64, String)> = match db::get_supporters(&mut db).await {
        Ok(supporters) => supporters,
        Err(e) => {
            return Err((StatusCode::NOT_FOUND, e));
        }
    };

    //Get tags
    let mut player_ids = HashSet::new();
    for suppoter in &supporters {
        player_ids.insert(suppoter.0);
    }
    let player_tags = match db::get_tags_from_player_list(player_ids, &mut db).await {
        Ok(tags) => tags,
        Err(_) => HashMap::new(),
    };

    Ok(Json(
        supporters
            .iter()
            .map(|(id, name)| Supporter {
                id: *id,
                name: name.clone(),
                tags: player_tags
                    .get(id)
                    .unwrap_or(&vec![])
                    .iter()
                    .map(|(tag, style)| TagResponse {
                        tag: tag.clone(),
                        style: style.clone(),
                    })
                    .collect(),
            })
            .collect(),
    ))
}

#[derive(Serialize)]
struct DistributionResponse {
    timestamp: String,
    data: crate::stats::DistributionEntry,
}
async fn distribution(
    State(pools): State<AppState>,
) -> Result<Json<DistributionResponse>, (StatusCode, String)> {
    let mut db = pools.db_pool.get().await.map_err(|error| {
        (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
    })?;
    let data = crate::stats::get_distribution(&mut db)
        .await
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;

    Ok(Json(DistributionResponse {
        timestamp: chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        data,
    }))
}

async fn controls(
    State(pools): State<AppState>,
) -> Result<Json<crate::stats::ControlsSnapshot>, (StatusCode, String)> {
    let mut db = pools.db_pool.get().await.map_err(|error| {
        (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
    })?;
    let data = crate::stats::get_controls(&mut db)
        .await
        .map_err(|error| (StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
    Ok(Json(data))
}

const REPLAY_PULL_HEALTH_TIMEOUT_SECONDS: i64 = 5 * 60;
const INGESTION_UNHEALTHY_MESSAGE: &str = "No new matches. Maintenance?";

fn replay_pull_is_stale(now: i64, last_successful_pull: i64) -> bool {
    now.saturating_sub(last_successful_pull) > REPLAY_PULL_HEALTH_TIMEOUT_SECONDS
}

#[cfg(test)]
mod ranking_filter_tests {
    use super::{ranking_control, RankingParams};

    #[test]
    fn parses_supported_control_filters_case_insensitively() {
        let classic = RankingParams { control: Some("classic".to_owned()), ..Default::default() };
        let nexus = RankingParams { control: Some("Nexus".to_owned()), ..Default::default() };
        assert_eq!(ranking_control(&classic).unwrap(), Some(0));
        assert_eq!(ranking_control(&nexus).unwrap(), Some(1));
        assert_eq!(ranking_control(&RankingParams::default()).unwrap(), None);
        assert_eq!(
            ranking_control(&RankingParams { control: Some(String::new()), ..Default::default() })
                .unwrap(),
            None
        );
    }

    #[test]
    fn rejects_unknown_control_filters() {
        let invalid = RankingParams { control: Some("Unknown".to_owned()), ..Default::default() };
        assert!(ranking_control(&invalid).is_err());
    }
}

#[cfg(test)]
mod ingestion_health_tests {
    use super::{replay_pull_is_stale, REPLAY_PULL_HEALTH_TIMEOUT_SECONDS};

    #[test]
    fn replay_pull_is_healthy_at_the_timeout_boundary() {
        assert!(!replay_pull_is_stale(REPLAY_PULL_HEALTH_TIMEOUT_SECONDS, 0));
    }

    #[test]
    fn replay_pull_is_stale_after_the_timeout() {
        assert!(replay_pull_is_stale(
            REPLAY_PULL_HEALTH_TIMEOUT_SECONDS + 1,
            0
        ));
    }

    #[test]
    fn replay_pull_from_the_future_is_not_stale() {
        assert!(!replay_pull_is_stale(0, 1));
    }
}

async fn ingestion_health(State(pools): State<AppState>) -> Result<String, (StatusCode, String)> {
    let mut db = pools.db_pool.get().await.map_err(|error| {
        tracing::warn!(error = %error, "could not check GGST ingestion health");
        (StatusCode::SERVICE_UNAVAILABLE, INGESTION_UNHEALTHY_MESSAGE.to_string())
    })?;
    let now = chrono::Utc::now().timestamp();

    let last_successful_pull = db::get_last_successful_pull(&mut db)
        .await
        .map_err(|error| {
            tracing::warn!(error = %error, "could not read GGST ingestion heartbeat");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                INGESTION_UNHEALTHY_MESSAGE.to_string(),
            )
        })?
        .map(|timestamp| timestamp.timestamp())
        .unwrap_or(0);

    if replay_pull_is_stale(now, last_successful_pull) {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            INGESTION_UNHEALTHY_MESSAGE.to_string(),
        ));
    }

    Ok("OK".to_string())
}

fn init_tracing(prefix: &str) -> WorkerGuard {
    // Create a rolling file appender
    let file_appender = tracing_appender::rolling::RollingFileAppender::new(
        tracing_appender::rolling::Rotation::DAILY,
        "./logs",
        prefix,
    );
    let (file_writer, guard) = tracing_appender::non_blocking(file_appender);

    // Create a stdout layer
    let stdout_layer = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stdout)
        .with_ansi(true)
        .with_span_events(tracing_subscriber::fmt::format::FmtSpan::CLOSE);

    // Create a file layer
    let file_layer = tracing_subscriber::fmt::layer()
        .with_writer(file_writer)
        .with_ansi(false)
        .with_span_events(tracing_subscriber::fmt::format::FmtSpan::CLOSE);

    let env_filter;

    if cfg!(debug_assertions) {
        env_filter = tracing_subscriber::EnvFilter::new("debug");
    } else {
        env_filter = tracing_subscriber::EnvFilter::new("info");
    }

    // Combine the layers
    let subscriber = tracing_subscriber::registry()
        .with(env_filter)
        .with(stdout_layer)
        .with(file_layer);

    // Set the subscriber as the global default
    tracing::subscriber::set_global_default(subscriber).expect("Unable to set global subscriber");

    guard
}

#[tokio::main(flavor = "multi_thread", worker_threads = 5)]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    dotenv::dotenv().expect("Failed to read .env file");

    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let command = args.as_slice().first().map(String::as_str);
    if command == Some("player-rating-fields") {
        let [_, player_id] = args.as_slice() else {
            return Err("usage: puddle-farm player-rating-fields <player_id>".into());
        };
        let player_id = player_id.parse::<i64>()?;
        let response = ggst_api::get_player_stats(player_id.to_string()).await?;
        let stats: serde_json::Value = serde_json::from_str(&response)?;
        let fields = stats.as_object().ok_or("Expected a player stats JSON object")?;
        let mut rating_fields = fields
            .keys()
            .filter(|key| key.ends_with("_MasterRatingPt") || key.ends_with("_RankMatchRatingPt"))
            .peekable();
        if rating_fields.peek().is_none() {
            return Err("Player stats contained no rating fields".into());
        }
        for field in rating_fields {
            println!("{field}");
        }
        return Ok(());
    }

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(vec![
            Method::GET,
            Method::POST,
            Method::PATCH,
            Method::PUT,
            Method::DELETE,
            Method::HEAD,
            Method::OPTIONS,
        ])
        .allow_headers(vec![ACCEPT, AUTHORIZATION, CONTENT_TYPE, ORIGIN]);

    // set up connection pool
    let config = AsyncDieselConnectionManager::<diesel_async::AsyncPgConnection>::new(
        std::env::var("DATABASE_URL").expect("DATABASE_URL"),
    );

    let pool_builder = match command {
        Some("pull" | "hourly" | "daily" | "backfill-hourly-players") => bb8::Pool::builder(),
        _ => bb8::Pool::builder().max_size(20),
    };
    let pool = pool_builder.build(config).await?;

    let state = AppState { db_pool: pool };

    match command {
        //This runs the timed jobs: grab replay, update ratings, update ranking, etc.
        Some("pull") => {
            let _guard = init_tracing("pull");

            // We have these declared here too so that we can change the connection pool settings

            // set up connection pool
            let config = AsyncDieselConnectionManager::<diesel_async::AsyncPgConnection>::new(
                std::env::var("DATABASE_URL").expect("DATABASE_URL"),
            );

            //Postgres - reduce max size to 4
            let pool = bb8::Pool::builder().max_size(4).build(config).await?;

            let state = AppState { db_pool: pool };

            pull::pull_and_update_continuous(state).await;
        }
        Some("hourly") => {
            tracing_subscriber::fmt()
                .with_max_level(tracing::Level::INFO)
                .init();
            let mut connection = state.db_pool.get().await?;
            hourly_players::update_recent(&mut connection).await?;
        }
        Some("daily") => {
            return Err("Daily statistics are calculated directly from PostgreSQL; no job is needed".into());
        }
        Some("backfill-hourly-players") => {
            tracing_subscriber::fmt()
                .with_max_level(tracing::Level::INFO)
                .init();
            let days = args
                .get(1)
                .ok_or("usage: puddle-farm backfill-hourly-players <days>")?
                .parse::<i64>()?;
            let mut connection = state.db_pool.get().await?;
            hourly_players::backfill(&mut connection, days).await?;
        }
        Some("refresh-token") => {
            tracing_subscriber::fmt()
                .with_max_level(tracing::Level::INFO)
                .init();
            let token = ggst_api::refresh_token()
                .await
                .map_err(std::io::Error::other)?;
            println!("GGST API token refreshed ({} chars)", token.len());
        }
        Some("recover-replays") => {
            let _guard = init_tracing("pull");
            let minutes = args
                .get(1)
                .ok_or("usage: puddle-farm recover-replays <minutes>")?
                .parse::<i64>()?;
            pull::recover_replays_back_minutes(state, minutes)
                .await
                .map_err(std::io::Error::other)?;
        }
        Some("replay-probe") => {
            tracing_subscriber::fmt()
                .with_max_level(tracing::Level::INFO)
                .init();
            let page = args.get(1).map(|value| value.parse::<usize>()).transpose()?.unwrap_or(0);
            let mut params = requests::ReplayQueryParams::default();
            if let Some(value) = args.get(2) {
                params.char_1 = value.parse()?;
            }
            if let Some(value) = args.get(3) {
                params.char_2 = value.parse()?;
            }
            if let Some(value) = args.get(4) {
                params.min_rank = value.parse()?;
            }
            if let Some(value) = args.get(5) {
                params.max_rank = value.parse()?;
            }
            if let Some(value) = args.get(6) {
                params.min_floor = value.parse()?;
            }
            if let Some(value) = args.get(7) {
                params.max_floor = value.parse()?;
            }
            if let Some(value) = args.get(8) {
                params.platforms = value.parse()?;
            }
            if let Some(value) = args.get(9) {
                params.winner = value.parse()?;
            }
            let token = ggst_api::get_token(true)
                .await
                .map_err(std::io::Error::other)?;
            match ggst_api::get_replay_page_with_query(&token, page, params.clone()).await {
                Ok(replays) => {
                    let oldest = replays
                        .iter()
                        .filter_map(|replay| {
                            chrono::NaiveDateTime::parse_from_str(
                                &replay.timestamp,
                                "%Y-%m-%d %H:%M:%S",
                            )
                            .ok()
                        })
                        .min();
                    let newest = replays
                        .iter()
                        .filter_map(|replay| {
                            chrono::NaiveDateTime::parse_from_str(
                                &replay.timestamp,
                                "%Y-%m-%d %H:%M:%S",
                            )
                            .ok()
                        })
                        .max();
                    println!(
                        "page={page} entries={} oldest={oldest:?} newest={newest:?} params={params:?}",
                        replays.len()
                    );
                }
                Err(error) => {
                    println!("page={page} error={error} params={params:?}");
                }
            }
        }
        Some("backfill-replays") => {
            let _guard = init_tracing("backfill");
            let start_page = args
                .get(1)
                .ok_or("usage: puddle-farm backfill-replays <start_page> <pages>")?
                .parse::<usize>()?;
            let pages = args
                .get(2)
                .ok_or("usage: puddle-farm backfill-replays <start_page> <pages>")?
                .parse::<usize>()?;
            if pages == 0 {
                return Err("pages must be greater than 0".into());
            }
            let token = ggst_api::get_token(true)
                .await
                .map_err(std::io::Error::other)?;
            if ggst_api::session_is_blocked(&token).await {
                return Err(
                    "GGST API session is blocked; remove or touch token.txt with Steam open and retry"
                        .into(),
                );
            }
            let mut connection = state.db_pool.get().await?;
            pull::backfill_replays(&mut connection, &token, start_page, pages)
                .await
                .map_err(std::io::Error::other)?;
        }
        Some("rankings-global") => {
            let _guard = init_tracing("rankings");
            ggst_api::get_token(true)
                .await
                .map_err(std::io::Error::other)?;
            pull::sync_global_leaderboard_once(state)
                .await
                .map_err(std::io::Error::other)?;
        }
        Some("rankings-legend") => {
            let _guard = init_tracing("rankings");
            ggst_api::get_token(true)
                .await
                .map_err(std::io::Error::other)?;
            pull::sync_legend_leaderboard_once(state)
                .await
                .map_err(std::io::Error::other)?;
        }
        Some("rankings") => {
            let _guard = init_tracing("rankings");
            ggst_api::get_token(true)
                .await
                .map_err(std::io::Error::other)?;
            pull::sync_leaderboards_once(state)
                .await
                .map_err(std::io::Error::other)?;
        }
        _ => {
            // No args, run the web server
            let _guard = init_tracing("web");

            let popularity_pool = state.db_pool.clone();
            tokio::spawn(async move {
                let mut interval = tokio::time::interval(stats::POPULARITY_CACHE_TTL);
                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    interval.tick().await;
                    let mut connection = match popularity_pool.get().await {
                        Ok(connection) => connection,
                        Err(error) => {
                            tracing::error!(
                                %error,
                                "Could not get database connection to refresh popularity cache"
                            );
                            continue;
                        }
                    };
                    if let Err(error) = stats::refresh_popularity_cache(&mut connection).await {
                        tracing::error!(
                            %error,
                            "Popularity cache refresh failed; keeping previous cache"
                        );
                    }
                }
            });

            let app = Router::new()
                .route("/api/player/:id", get(player))
                .route(
                    "/api/player/:player_id/:char_id/history",
                    get(player_history),
                )
                .route("/api/top_legend", get(top_legend))
                .route("/api/top", get(top))
                .route("/api/top_char/:char_id", get(top_char))
                .route("/api/top_global_aggregated", get(top_global_aggregated))
                .route("/api/characters", get(characters))
                .route("/api/player/search", get(player_search))
                .route("/api/rating_sync/:player_id", get(rating_sync))
                .route("/api/settings/:key", get(settings))
                .route("/api/alias/:player_id", get(alias))
                .route("/api/ratings/:player_id/:char_id/:duration", get(ratings))
                .route("/api/stats", get(stats))
                .route("/api/stats/hourly-players", get(hourly_players))
                .route("/api/popularity", get(popularity))
                .route("/api/matchups", get(matchups))
                .route(
                    "/api/matchups/:player_id/:char_id/:duration",
                    get(player_matchups),
                )
                .route("/api/supporters", get(supporters))
                .route("/api/distribution", get(distribution))
                .route("/api/controls", get(controls))
                .route("/api/ingestion/health", get(ingestion_health))
                .merge(handlers::profile::router())
                .with_state(state);

            let app = if cfg!(debug_assertions) {
                app.layer(cors)
            } else {
                app
            };

            let listener = tokio::net::TcpListener::bind(std::env::var("LISTEN_ADDR").expect("LISTEN_ADDR")).await?;
            axum::serve(listener, app).await?;
        }
    }

    Ok(())
}
