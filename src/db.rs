use std::collections::{HashMap, HashSet};

use crate::models::{
    self, NewLeaderboardEntry, NewLeaderboardSnapshot, Player, PlayerRating,
};
use crate::stats::Matchup;
use crate::{schema, CHAR_NAMES};
use diesel::sql_types::{BigInt, Bool, Integer, Nullable, SmallInt, Text, Timestamp, Timestamptz};
use diesel::{prelude::*, update, OptionalExtension};
use diesel_async::scoped_futures::ScopedFutureExt;
use diesel_async::{AsyncConnection, RunQueryDsl};

struct PreparedLeaderboardSnapshot {
    snapshot: NewLeaderboardSnapshot,
    entries: Vec<NewLeaderboardEntry>,
}

fn leaderboard_scope(key: &str) -> Result<(&'static str, i16), String> {
    match key {
        "leaderboard_all" => Ok(("global", -1)),
        "leaderboard_legend" => Ok(("legend", -1)),
        _ => {
            let char_id = key
                .strip_prefix("leaderboard_char_")
                .ok_or_else(|| format!("Unexpected leaderboard key: {key}"))?
                .parse::<i16>()
                .map_err(|error| format!("Invalid leaderboard key {key}: {error}"))?;
            if !(0..CHAR_NAMES.len() as i16).contains(&char_id) {
                return Err(format!("Character id out of range in leaderboard key: {key}"));
            }
            Ok(("character", char_id))
        }
    }
}

fn prepare_leaderboard_snapshot(
    key: &str,
    json: &str,
    updated_at: chrono::DateTime<chrono::Utc>,
) -> Result<PreparedLeaderboardSnapshot, String> {
    let (board, scope_char_id) = leaderboard_scope(key)?;
    let raw_entries: Vec<crate::responses::LeaderboardEntry> =
        serde_json::from_str(json).map_err(|error| format!("Invalid {key} snapshot: {error}"))?;
    if raw_entries.is_empty() {
        return Err(format!("Refusing to replace {key} with an empty snapshot"));
    }
    let mut entries = Vec::with_capacity(raw_entries.len());

    for entry in raw_entries {
        let char_id = i16::try_from(entry.char_id)
            .map_err(|error| format!("Invalid character in {key} snapshot: {error}"))?;
        if !(0..CHAR_NAMES.len() as i16).contains(&char_id)
            || (board == "character" && char_id != scope_char_id)
        {
            return Err(format!("Unexpected character id in {key} snapshot"));
        }
        let rank = i32::try_from(entry.rank)
            .map_err(|error| format!("Invalid rank in {key} snapshot: {error}"))?;
        if rank <= 0 {
            return Err(format!("Non-positive rank in {key} snapshot"));
        }
        let player_id = entry
            .player_id
            .parse::<i64>()
            .map_err(|error| format!("Invalid player id in {key} snapshot: {error}"))?;

        entries.push(NewLeaderboardEntry {
            board: board.to_owned(),
            scope_char_id,
            rank,
            player_id,
            player_name: entry.player_name,
            char_id,
            rating: entry.rating,
        });
    }

    Ok(PreparedLeaderboardSnapshot {
        snapshot: NewLeaderboardSnapshot {
            board: board.to_owned(),
            scope_char_id,
            updated_at,
        },
        entries,
    })
}

pub async fn replace_leaderboard_snapshots(
    raw_snapshots: Vec<(String, String)>,
    db: &mut diesel_async::AsyncPgConnection,
) -> Result<(), String> {
    if raw_snapshots.is_empty() {
        return Err("Refusing to replace leaderboards with an empty snapshot".to_owned());
    }

    let updated_at = chrono::Utc::now();
    let mut snapshots = Vec::with_capacity(raw_snapshots.len());
    let mut keys = HashSet::new();
    for (key, json) in raw_snapshots {
        if !keys.insert(key.clone()) {
            return Err(format!("Duplicate leaderboard snapshot: {key}"));
        }
        snapshots.push(prepare_leaderboard_snapshot(&key, &json, updated_at)?);
    }

    db.transaction::<_, diesel::result::Error, _>(|connection| {
        async move {
            for prepared in snapshots {
                diesel::delete(
                    schema::leaderboard_snapshots::table
                        .filter(schema::leaderboard_snapshots::board.eq(&prepared.snapshot.board))
                        .filter(
                            schema::leaderboard_snapshots::scope_char_id
                                .eq(prepared.snapshot.scope_char_id),
                        ),
                )
                .execute(connection)
                .await?;

                diesel::insert_into(schema::leaderboard_snapshots::table)
                    .values(&prepared.snapshot)
                    .execute(connection)
                    .await?;

                for chunk in prepared.entries.chunks(500) {
                    diesel::insert_into(schema::leaderboard_entries::table)
                        .values(chunk)
                        .execute(connection)
                        .await?;
                }
            }
            Ok(())
        }
        .scope_boxed()
    })
    .await
    .map_err(|error| format!("Could not save leaderboard snapshots: {error}"))
}

#[derive(QueryableByName)]
#[diesel(check_for_backend(diesel::pg::Pg))]
struct LeaderboardQueryRow {
    #[diesel(sql_type = BigInt)]
    rank: i64,
    #[diesel(sql_type = BigInt)]
    player_id: i64,
    #[diesel(sql_type = Text)]
    player_name: String,
    #[diesel(sql_type = BigInt)]
    rating: i64,
    #[diesel(sql_type = SmallInt)]
    char_id: i16,
    #[diesel(sql_type = Bool)]
    is_legend: bool,
    #[diesel(sql_type = Nullable<SmallInt>)]
    control: Option<i16>,
    #[diesel(sql_type = Nullable<Timestamptz>)]
    updated_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(QueryableByName)]
#[diesel(check_for_backend(diesel::pg::Pg))]
struct LeaderboardUpdateRow {
    #[diesel(sql_type = Nullable<Timestamptz>)]
    updated_at: Option<chrono::DateTime<chrono::Utc>>,
}

async fn build_leaderboard_response(
    rows: Vec<LeaderboardQueryRow>,
    updated_at: Option<chrono::DateTime<chrono::Utc>>,
    db: &mut crate::Connection<'_>,
) -> Result<crate::handlers::top::RankResponse, String> {
    let updated_at =
        updated_at.map(|updated_at| updated_at.format("%Y-%m-%d %H:%M:%S").to_string());

    let player_ids: HashSet<i64> = rows.iter().map(|row| row.player_id).collect();
    let tags = if player_ids.is_empty() {
        HashMap::new()
    } else {
        get_tags_from_player_list(player_ids, db).await.unwrap_or_default()
    };

    let ranks = rows
        .into_iter()
        .map(|row| crate::handlers::top::PlayerRankResponse {
            rank: row.rank,
            id: row.player_id,
            name: row.player_name,
            rating: row.rating,
            char_short: CHAR_NAMES[row.char_id as usize].0.to_owned(),
            char_long: CHAR_NAMES[row.char_id as usize].1.to_owned(),
            is_legend: row.is_legend,
            control: crate::handlers::player::control_label(row.control).to_owned(),
            tags: tags
                .get(&row.player_id)
                .into_iter()
                .flatten()
                .map(|(tag, style)| crate::handlers::top::TagResponse {
                    tag: tag.clone(),
                    style: style.clone(),
                })
                .collect(),
        })
        .collect();

    Ok(crate::handlers::top::RankResponse { ranks, last_update: updated_at })
}

pub async fn get_leaderboard(
    board: &str,
    scope_char_id: i16,
    count: i64,
    offset: i64,
    control: Option<i16>,
    db: &mut crate::Connection<'_>,
) -> Result<crate::handlers::top::RankResponse, String> {
    let rows = diesel::sql_query(
        "SELECT entry.rank::BIGINT AS rank,
                entry.player_id,
                entry.player_name,
                entry.rating,
                entry.char_id,
                (entry.board = 'legend' OR EXISTS (
                    SELECT 1
                    FROM leaderboard_entries AS legend
                    WHERE legend.board = 'legend'
                      AND legend.scope_char_id = -1
                      AND legend.player_id = entry.player_id
                      AND legend.char_id = entry.char_id
                )) AS is_legend,
                rating.control,
                snapshot.updated_at
         FROM leaderboard_entries AS entry
         JOIN leaderboard_snapshots AS snapshot
           ON snapshot.board = entry.board
          AND snapshot.scope_char_id = entry.scope_char_id
         LEFT JOIN player_ratings AS rating
           ON rating.id = entry.player_id AND rating.char_id = entry.char_id
         WHERE entry.board = $1 AND entry.scope_char_id = $2
           AND ($5::SMALLINT IS NULL OR rating.control = $5)
         ORDER BY entry.rank ASC
         LIMIT $3 OFFSET $4",
    )
    .bind::<Text, _>(board)
    .bind::<SmallInt, _>(scope_char_id)
    .bind::<BigInt, _>(count)
    .bind::<BigInt, _>(offset)
    .bind::<Nullable<SmallInt>, _>(control)
    .get_results::<LeaderboardQueryRow>(db)
    .await
    .map_err(|error| format!("Could not read leaderboard: {error}"))?;

    let updated_at = match rows.get(0).and_then(|row| row.updated_at) {
        Some(updated_at) => Some(updated_at),
        None => diesel::sql_query(
            "SELECT updated_at
             FROM leaderboard_snapshots
             WHERE board = $1 AND scope_char_id = $2",
        )
        .bind::<Text, _>(board)
        .bind::<SmallInt, _>(scope_char_id)
        .get_result::<LeaderboardUpdateRow>(db)
        .await
        .optional()
        .map_err(|error| format!("Could not read leaderboard update time: {error}"))?
        .and_then(|row| row.updated_at),
    };

    build_leaderboard_response(rows, updated_at, db).await
}

pub async fn get_aggregated_leaderboard(
    count: i64,
    offset: i64,
    control: Option<i16>,
    db: &mut crate::Connection<'_>,
) -> Result<crate::handlers::top::RankResponse, String> {
    let rows = diesel::sql_query(
        "WITH character_entries AS (
             SELECT entry.player_id,
                    entry.player_name,
                    entry.rating,
                    entry.char_id,
                    rating.control,
                    EXISTS (
                        SELECT 1
                        FROM leaderboard_entries AS legend
                        WHERE legend.board = 'legend'
                          AND legend.scope_char_id = -1
                          AND legend.player_id = entry.player_id
                          AND legend.char_id = entry.char_id
                    ) AS is_legend
             FROM leaderboard_entries AS entry
             LEFT JOIN player_ratings AS rating
               ON rating.id = entry.player_id AND rating.char_id = entry.char_id
             WHERE entry.board = 'character'
         ),
         best_entries AS (
             SELECT DISTINCT ON (player_id)
                    player_id,
                    player_name,
                    rating,
                    char_id,
                    control,
                    is_legend
             FROM character_entries
             ORDER BY player_id, rating DESC, char_id ASC
         ),
         ranked_entries AS (
             SELECT ROW_NUMBER() OVER (
                        ORDER BY rating DESC, player_name ASC, player_id ASC
                    ) AS rank,
                    player_id,
                    player_name,
                    rating,
                    char_id,
                    is_legend,
                    control
             FROM best_entries
         )
         SELECT rank,
                player_id,
                player_name,
                rating,
                char_id,
                is_legend,
                control,
                (SELECT MAX(updated_at)
                 FROM leaderboard_snapshots
                 WHERE board = 'character') AS updated_at
         FROM ranked_entries
         WHERE ($3::SMALLINT IS NULL OR control = $3)
         ORDER BY rank ASC
         LIMIT $1 OFFSET $2",
    )
    .bind::<BigInt, _>(count)
    .bind::<BigInt, _>(offset)
    .bind::<Nullable<SmallInt>, _>(control)
    .get_results::<LeaderboardQueryRow>(db)
    .await
    .map_err(|error| format!("Could not read aggregated leaderboard: {error}"))?;

    let updated_at = diesel::sql_query(
        "SELECT MAX(updated_at) AS updated_at
         FROM leaderboard_snapshots
         WHERE board = 'character'",
    )
    .get_result::<LeaderboardUpdateRow>(db)
    .await
    .map_err(|error| format!("Could not read aggregated leaderboard update time: {error}"))?
    .updated_at;

    build_leaderboard_response(rows, updated_at, db).await
}

pub async fn set_player_rating(
    id: i64,
    char_id: i16,
    value: i64,
    db: &mut crate::Connection<'_>,
) -> Result<(), String> {
    match diesel::update(schema::player_ratings::table)
        .filter(schema::player_ratings::id.eq(id))
        .filter(schema::player_ratings::char_id.eq(char_id))
        .set(schema::player_ratings::value.eq(value))
        .execute(db)
        .await
    {
        Ok(_) => Ok(()),
        Err(e) => Err(format!("Error setting player rating: {}", e)),
    }
}

async fn get_player_char_and_rating(
    id: i64,
    db: &mut crate::Connection<'_>,
) -> Result<Vec<(Player, PlayerRating)>, String> {
    let player_char: Vec<(Player, PlayerRating)> = schema::players::table
        .inner_join(schema::player_ratings::table)
        .filter(schema::players::id.eq(id))
        .select((Player::as_select(), PlayerRating::as_select()))
        .order(schema::player_ratings::value.desc())
        .load(db)
        .await
        .expect("Error loading player");

    if player_char.len() == 0 {
        return Err("Player not found".to_string());
    }

    Ok(player_char.clone())
}


#[derive(QueryableByName)]
#[diesel(check_for_backend(diesel::pg::Pg))]
struct PlayerMatchCountRow {
    #[diesel(sql_type = SmallInt)]
    char_id: i16,
    #[diesel(sql_type = BigInt)]
    count: i64,
}

#[derive(QueryableByName)]
#[diesel(check_for_backend(diesel::pg::Pg))]
struct PlayerTopDefeatedRow {
    #[diesel(sql_type = SmallInt)]
    char_id: i16,
    #[diesel(sql_type = Timestamp)]
    timestamp: chrono::NaiveDateTime,
    #[diesel(sql_type = BigInt)]
    opponent_id: i64,
    #[diesel(sql_type = Text)]
    opponent_name: String,
    #[diesel(sql_type = SmallInt)]
    opponent_char: i16,
    #[diesel(sql_type = BigInt)]
    opponent_value: i64,
    #[diesel(sql_type = Nullable<SmallInt>)]
    opponent_control: Option<i16>,
}

#[derive(QueryableByName)]
#[diesel(check_for_backend(diesel::pg::Pg))]
struct PlayerTopRatingRow {
    #[diesel(sql_type = SmallInt)]
    char_id: i16,
    #[diesel(sql_type = Timestamp)]
    timestamp: chrono::NaiveDateTime,
    #[diesel(sql_type = BigInt)]
    value: i64,
    #[diesel(sql_type = Nullable<SmallInt>)]
    control: Option<i16>,
}

async fn get_player_match_counts(
    id: i64,
    db: &mut crate::Connection<'_>,
) -> Result<HashMap<i16, i32>, String> {
    let rows = diesel::sql_query(
        "SELECT char_id, COUNT(*)::BIGINT AS count
         FROM (
             SELECT char_a AS char_id FROM games WHERE id_a = $1
             UNION ALL
             SELECT char_b AS char_id FROM games WHERE id_b = $1
         ) AS matches
         GROUP BY char_id",
    )
    .bind::<BigInt, _>(id)
    .get_results::<PlayerMatchCountRow>(db)
    .await
    .map_err(|error| format!("Could not read player match counts: {error}"))?;

    Ok(rows
        .into_iter()
        .map(|row| (row.char_id, row.count as i32))
        .collect())
}

async fn get_player_top_defeated(
    id: i64,
    db: &mut crate::Connection<'_>,
) -> Result<HashMap<i16, crate::handlers::player::TopDefeated>, String> {
    let rows = diesel::sql_query(
        "SELECT DISTINCT ON (char_id)
                char_id, timestamp, opponent_id, opponent_name,
                opponent_char, opponent_value, opponent_control
         FROM (
             SELECT game.char_a AS char_id, game.timestamp, game.id_b AS opponent_id,
                    opponent_name.name AS opponent_name, game.char_b AS opponent_char,
                    game.value_b AS opponent_value, game.control_b AS opponent_control
             FROM games AS game
             JOIN name_catalog AS opponent_name ON opponent_name.id = game.name_b_id
             WHERE game.id_a = $1 AND game.winner = 1
             UNION ALL
             SELECT game.char_b, game.timestamp, game.id_a, opponent_name.name,
                    game.char_a, game.value_a, game.control_a
             FROM games AS game
             JOIN name_catalog AS opponent_name ON opponent_name.id = game.name_a_id
             WHERE game.id_b = $1 AND game.winner = 2
         ) AS wins
         ORDER BY char_id, opponent_value DESC, timestamp DESC",
    )
    .bind::<BigInt, _>(id)
    .get_results::<PlayerTopDefeatedRow>(db)
    .await
    .map_err(|error| format!("Could not read player top defeated: {error}"))?;

    Ok(rows
        .into_iter()
        .map(|row| {
            (
                row.char_id,
                crate::handlers::player::TopDefeated {
                    timestamp: row.timestamp.to_string(),
                    id: row.opponent_id,
                    name: row.opponent_name,
                    char_short: CHAR_NAMES[row.opponent_char as usize].0.to_string(),
                    value: row.opponent_value,
                    control: crate::handlers::player::control_label(row.opponent_control)
                        .to_string(),
                },
            )
        })
        .collect())
}

async fn get_player_top_ratings(
    id: i64,
    db: &mut crate::Connection<'_>,
) -> Result<HashMap<i16, crate::handlers::player::TopRating>, String> {
    let rows = diesel::sql_query(
        "SELECT DISTINCT ON (char_id) char_id, timestamp, value, control
         FROM (
             SELECT char_a AS char_id, timestamp, value_a AS value, control_a AS control
             FROM games
             WHERE id_a = $1
             UNION ALL
             SELECT char_b, timestamp, value_b, control_b
             FROM games
             WHERE id_b = $1
         ) AS ratings
         ORDER BY char_id, value DESC, timestamp DESC",
    )
    .bind::<BigInt, _>(id)
    .get_results::<PlayerTopRatingRow>(db)
    .await
    .map_err(|error| format!("Could not read player top ratings: {error}"))?;

    Ok(rows
        .into_iter()
        .map(|row| {
            (
                row.char_id,
                crate::handlers::player::TopRating {
                    timestamp: row.timestamp.to_string(),
                    value: row.value,
                    control: crate::handlers::player::control_label(row.control).to_string(),
                },
            )
        })
        .collect())
}

#[derive(QueryableByName)]
#[diesel(check_for_backend(diesel::pg::Pg))]
struct PlayerLeaderboardRankRow {
    #[diesel(sql_type = Text)]
    board: String,
    #[diesel(sql_type = Nullable<SmallInt>)]
    char_id: Option<i16>,
    #[diesel(sql_type = Nullable<Integer>)]
    rank: Option<i32>,
}

pub struct PlayerLeaderboardData {
    pub top_global: i32,
    pub top_chars: HashMap<i16, i32>,
    pub legend_keys: HashSet<(i64, i64)>,
}

pub async fn get_player_leaderboard_data(
    player_id: i64,
    db: &mut crate::Connection<'_>,
) -> Result<PlayerLeaderboardData, String> {
    let rows = diesel::sql_query(
        "SELECT 'global'::TEXT AS board,
                NULL::SMALLINT AS char_id,
                (SELECT MIN(rank)::INTEGER
                 FROM leaderboard_entries
                 WHERE board = 'global'
                   AND scope_char_id = -1
                   AND player_id = $1) AS rank
         UNION ALL
         SELECT 'character'::TEXT,
                char_id,
                rank::INTEGER
         FROM leaderboard_entries
         WHERE board = 'character'
           AND scope_char_id = char_id
           AND player_id = $1
         UNION ALL
         SELECT 'legend'::TEXT,
                char_id,
                rank::INTEGER
         FROM leaderboard_entries
         WHERE board = 'legend'
           AND scope_char_id = -1
           AND player_id = $1",
    )
    .bind::<BigInt, _>(player_id)
    .get_results::<PlayerLeaderboardRankRow>(db)
    .await
    .map_err(|error| format!("Could not read player leaderboard ranks: {error}"))?;

    let mut top_global = 0;
    let mut top_chars = HashMap::new();
    let mut legend_keys = HashSet::new();
    for row in rows {
        match row.board.as_str() {
            "global" => top_global = row.rank.unwrap_or(0).max(0),
            "character" => {
                if let (Some(char_id), Some(rank)) = (row.char_id, row.rank) {
                    top_chars.insert(char_id, rank);
                }
            }
            "legend" => {
                if let Some(char_id) = row.char_id {
                    legend_keys.insert((player_id, char_id as i64));
                }
            }
            _ => {}
        }
    }

    Ok(PlayerLeaderboardData {
        top_global,
        top_chars,
        legend_keys,
    })
}

#[derive(QueryableByName)]
#[diesel(check_for_backend(diesel::pg::Pg))]
struct LegendKeyRow {
    #[diesel(sql_type = BigInt)]
    player_id: i64,
    #[diesel(sql_type = SmallInt)]
    char_id: i16,
}

pub async fn get_legend_keys(
    db: &mut crate::Connection<'_>,
) -> Result<HashSet<(i64, i64)>, String> {
    let rows = diesel::sql_query(
        "SELECT player_id, char_id
         FROM leaderboard_entries
         WHERE board = 'legend' AND scope_char_id = -1",
    )
    .get_results::<LegendKeyRow>(db)
    .await
    .map_err(|error| format!("Could not read legend entries: {error}"))?;

    Ok(rows
        .into_iter()
        .map(|row| (row.player_id, row.char_id as i64))
        .collect())
}

/// Latest control type per (player id, character id) for a batch of players,
/// as stored on their rating rows (updated by the puller on every game).
pub async fn get_latest_controls(
    ids: HashSet<i64>,
    db: &mut crate::Connection<'_>,
) -> Result<HashMap<(i64, i16), Option<i16>>, String> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }

    let rows = schema::player_ratings::table
        .filter(schema::player_ratings::id.eq_any(ids.into_iter().collect::<Vec<_>>()))
        .select((
            schema::player_ratings::id,
            schema::player_ratings::char_id,
            schema::player_ratings::control,
        ))
        .load::<(i64, i16, Option<i16>)>(db)
        .await
        .map_err(|_| "Control types not found".to_string())?;

    Ok(rows
        .into_iter()
        .map(|(id, char_id, control)| ((id, char_id), control))
        .collect())
}

async fn get_tags(
    id: i64,
    db: &mut crate::Connection<'_>,
) -> Result<Vec<(String, String)>, String> {
    match schema::tags::table
        .select((schema::tags::tag, schema::tags::style))
        .filter(schema::tags::player_id.eq(id))
        .load::<(String, String)>(db)
        .await
    {
        Ok(tags) => Ok(tags),
        Err(_) => Err("Tags not found".to_string()),
    }
}

pub async fn get_tags_from_player_list(
    ids: HashSet<i64>,
    db: &mut crate::Connection<'_>,
) -> Result<HashMap<i64, Vec<(String, String)>>, String> {
    let tags = match schema::tags::table
        .select((
            schema::tags::player_id,
            schema::tags::tag,
            schema::tags::style,
        ))
        .filter(schema::tags::player_id.eq_any(ids))
        .load::<(i64, String, String)>(db)
        .await
    {
        Ok(tags) => tags,
        Err(_) => return Err("Tags not found".to_string()),
    };

    let mut result = HashMap::new();
    for (id, tag, style) in tags {
        if !result.contains_key(&id) {
            result.insert(id, Vec::new());
        }
        result.get_mut(&id).unwrap().push((tag, style));
    }

    Ok(result)
}

pub async fn get_player_response_data(
    id: i64,
    db: &mut crate::Connection<'_>,
) -> Result<
    (
        Vec<(Player, PlayerRating)>,
        HashMap<i16, i32>,
        HashMap<i16, i32>,
        HashMap<i16, crate::handlers::player::TopDefeated>,
        HashMap<i16, crate::handlers::player::TopRating>,
        i32,
        Vec<(String, String)>,
        HashSet<(i64, i64)>,
    ),
    String,
> {
    let player_char = match get_player_char_and_rating(id, db).await {
        Ok(player_char) => player_char,
        Err(_) => {
            return Err("Player not found".to_string());
        }
    };

    let match_counts = get_player_match_counts(id, db).await?;
    let top_defeated = get_player_top_defeated(id, db).await?;
    let top_rating = get_player_top_ratings(id, db).await?;
    let leaderboard = get_player_leaderboard_data(id, db).await?;

    let mut top_chars = leaderboard.top_chars;
    for (_, rating) in player_char.iter() {
        top_chars.entry(rating.char_id).or_insert(0);
    }
    let match_counts = player_char
        .iter()
        .map(|(_, rating)| {
            (
                rating.char_id,
                match_counts.get(&rating.char_id).copied().unwrap_or(0),
            )
        })
        .collect();

    let tags = match get_tags(id, db).await {
        Ok(tags) => tags,
        Err(e) => return Err(e),
    };

    Ok((
        player_char,
        match_counts,
        top_chars,
        top_defeated,
        top_rating,
        leaderboard.top_global,
        tags,
        leaderboard.legend_keys,
    ))
}

#[derive(QueryableByName)]
struct HeartbeatRow {
    #[diesel(sql_type = Nullable<Timestamptz>)]
    last_successful_pull: Option<chrono::DateTime<chrono::Utc>>,
}

pub async fn record_successful_pull(
    db: &mut crate::Connection<'_>,
) -> Result<(), diesel::result::Error> {
    diesel::sql_query(
        "INSERT INTO ingestion_heartbeat (id, last_successful_pull)
         VALUES (1, NOW())
         ON CONFLICT (id) DO UPDATE
         SET last_successful_pull = EXCLUDED.last_successful_pull",
    )
    .execute(db)
    .await?;
    Ok(())
}

pub async fn get_last_successful_pull(
    db: &mut crate::Connection<'_>,
) -> Result<Option<chrono::DateTime<chrono::Utc>>, diesel::result::Error> {
    Ok(diesel::sql_query(
        "SELECT last_successful_pull
         FROM ingestion_heartbeat
         WHERE id = 1",
    )
    .get_result::<HeartbeatRow>(db)
    .await
    .optional()?
    .and_then(|row| row.last_successful_pull))
}

pub async fn get_games(
    id: i64,
    char_id: i16,
    count: i64,
    offset: i64,
    date_range: crate::handlers::player_history::MatchDateRange,
    db: &mut crate::Connection<'_>,
) -> Result<Vec<models::GameWithNames>, String> {
    diesel::sql_query(
        "SELECT game.timestamp, game.real_timestamp,
                game.id_a, name_a.name AS name_a,
                game.char_a, game.platform_a, game.control_a,
                game.id_b, name_b.name AS name_b,
                game.char_b, game.platform_b, game.control_b,
                game.winner, game.game_floor, game.value_a, game.value_b
         FROM games AS game
         JOIN name_catalog AS name_a ON name_a.id = game.name_a_id
         JOIN name_catalog AS name_b ON name_b.id = game.name_b_id
         WHERE ((game.id_a = $1 AND game.char_a = $2)
                OR (game.id_b = $1 AND game.char_b = $2))
           AND ($3::TIMESTAMP IS NULL
                OR COALESCE(game.real_timestamp, game.timestamp) >= $3)
           AND ($4::TIMESTAMP IS NULL
                OR COALESCE(game.real_timestamp, game.timestamp) < $4)
         ORDER BY COALESCE(game.real_timestamp, game.timestamp) DESC
         LIMIT $5 OFFSET $6",
    )
    .bind::<BigInt, _>(id)
    .bind::<SmallInt, _>(char_id)
    .bind::<Nullable<Timestamp>, _>(date_range.from)
    .bind::<Nullable<Timestamp>, _>(date_range.to_exclusive)
    .bind::<BigInt, _>(count)
    .bind::<BigInt, _>(offset)
    .get_results::<models::GameWithNames>(db)
    .await
    .map_err(|_| "Games not found".to_string())
}

pub async fn find_player(
    search_params: crate::handlers::search::SearchParams,
    db: &mut crate::Connection<'_>,
) -> Result<Vec<(Player, PlayerRating)>, String> {
    let count = 100;
    let offset = 0;

    let exact_like = if search_params.exact.unwrap_or(false) {
        format!("{}", search_params.search_string)
    } else {
        format!("%{}%", search_params.search_string)
    };

    match schema::players::table
        .inner_join(
            schema::player_ratings::table.on(schema::player_ratings::id.eq(schema::players::id)),
        )
        .select((Player::as_select(), PlayerRating::as_select()))
        .filter(schema::players::name.ilike(exact_like))
        .order(schema::player_ratings::value.desc())
        .limit(count)
        .offset(offset)
        .load(db)
        .await
    {
        Ok(player) => Ok(player),
        Err(_) => Err("Player not found".to_string()),
    }
}

pub async fn set_claim_code(
    id: i64,
    code: &str,
    db: &mut crate::Connection<'_>,
) -> Result<bool, String> {
    match update(schema::players::table.filter(schema::players::id.eq(id)))
        .set(schema::players::rcode_check_code.eq(code))
        .execute(db)
        .await
    {
        Ok(updated) => {
            if updated > 0 {
                Ok(true)
            } else {
                Ok(false)
            }
        }
        Err(_) => Err("Error setting claim code".to_string()),
    }
}

pub async fn get_claim_code(id: i64, db: &mut crate::Connection<'_>) -> Result<String, String> {
    match schema::players::table
        .select(schema::players::rcode_check_code)
        .filter(schema::players::id.eq(id))
        .first::<Option<String>>(db)
        .await
    {
        Ok(code) => {
            if let Some(code) = code {
                Ok(code)
            } else {
                Err("Claim code not found".to_string())
            }
        }
        Err(_) => Err("Error getting claim code".to_string()),
    }
}

pub async fn get_player_api_key(id: i64, db: &mut crate::Connection<'_>) -> Result<String, String> {
    Ok(match schema::players::table
        .select(schema::players::api_key)
        .filter(schema::players::id.eq(id))
        .first::<Option<String>>(db)
        .await
    {
        Ok(key) => match key {
            Some(key) => Some(key),
            None => {
                let key = uuid::Uuid::new_v4().to_string();
                let updated_row_count =
                    match update(schema::players::table.filter(schema::players::id.eq(id)))
                        .set(schema::players::api_key.eq(key.clone()))
                        .execute(db)
                        .await
                    {
                        Ok(updated_row_count) => updated_row_count,
                        Err(_) => panic!("Error updating player"),
                    };

                if updated_row_count == 0 {
                    return Err("Player not found".to_string());
                }
                Some(key)
            }
        },
        Err(_) => panic!("Error updating player"),
    }
    .unwrap())
}

pub async fn get_player_id_and_name_using_key(
    key: String,
    db: &mut crate::Connection<'_>,
) -> Result<(i64, String), String> {
    Ok(
        match schema::players::table
            .select((schema::players::id, schema::players::name))
            .filter(schema::players::api_key.eq(key.clone()))
            .first::<(i64, String)>(db)
            .await
        {
            Ok(id_name) => id_name,
            Err(_) => return Err("Player not found".to_string()),
        },
    )
}

pub async fn get_aliases(id: i64, db: &mut crate::Connection<'_>) -> Result<Vec<String>, String> {
    match schema::player_names::table
        .select(schema::player_names::name)
        .filter(schema::player_names::id.eq(id))
        .order((
            schema::player_names::last_seen_at.desc().nulls_last(),
            schema::player_names::name.asc(),
        ))
        .load::<String>(db)
        .await
    {
        Ok(aliases) => Ok(aliases),
        Err(_) => Err("Aliases not found".to_string()),
    }
}

#[derive(QueryableByName, Queryable)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct RatingResult {
    #[diesel(sql_type = Timestamp)]
    pub timestamp: chrono::NaiveDateTime,
    #[diesel(sql_type = BigInt)]
    pub value: i64,
}
pub async fn get_ratings(
    id: i64,
    char_id: i16,
    duration: i32,
    pre_vanquisher: bool,
    db: &mut crate::Connection<'_>,
) -> Result<Vec<RatingResult>, String> {
    //TODO when positional_order_by + limit is released, change this to ORM query.

    // Check if they're Vanq, if they are, only return DR
    let is_vanq = if pre_vanquisher {
        false
    } else {
        match schema::player_ratings::table
            .select(schema::player_ratings::value)
            .filter(schema::player_ratings::id.eq(id))
            .filter(schema::player_ratings::char_id.eq(char_id))
            .first::<i64>(db)
            .await
        {
            Ok(latest_rating) => latest_rating > 10000000,
            _ => false,
        }
    };

    
    let results = if !is_vanq { 
      diesel::sql_query(
        "
        (SELECT timestamp, value_a value
        FROM games
        WHERE id_a = $1
        AND char_a = $2
        AND value_a != 0
        AND value_a IS NOT NULL
        AND game_floor = 0
        UNION
        SELECT timestamp, value_b value
        FROM games
        WHERE id_b = $1
        AND char_b = $2
        AND value_b != 0
        AND value_b IS NOT NULL
        AND game_floor = 0)
        ORDER BY timestamp desc
        LIMIT $3;
    ",) } else {
      diesel::sql_query(
        "
        (SELECT timestamp, value_a value
        FROM games
        WHERE id_a = $1
        AND char_a = $2
        AND value_a != 0
        AND value_a IS NOT NULL
        AND game_floor = 0
        AND value_a > 10000000
        UNION
        SELECT timestamp, value_b value
        FROM games
        WHERE id_b = $1
        AND char_b = $2
        AND value_b != 0
        AND value_b IS NOT NULL
        AND value_b > 10000000
        AND game_floor = 0)
        ORDER BY timestamp desc
        LIMIT $3;
      ")
    };
    match results
        .bind::<diesel::sql_types::BigInt, _>(i64::try_from(id).unwrap())
        .bind::<diesel::sql_types::Integer, _>(i32::try_from(char_id).unwrap())
        .bind::<diesel::sql_types::Integer, _>(i32::try_from(duration).unwrap())
        .get_results::<RatingResult>(db)
        .await
    {
        Ok(results) => Ok(results),
        Err(_) => return Err("Ratings not found".to_string()),
    }
}

pub async fn get_matchups(
    id: i64,
    char_id: i16,
    duration: i32,
    db: &mut crate::Connection<'_>,
) -> Result<Vec<Matchup>, String> {
    let results = diesel::sql_query(
        "
    SELECT 
        opponent_char,
        SUM(CASE 
            WHEN (position = 'a' AND winner = 1) OR (position = 'b' AND winner = 2)
            THEN 1 
            ELSE 0 
        END) as wins,
        COUNT(*) as total_games
    FROM (
        SELECT 
            char_b as opponent_char, 
            winner,
            'a' as position
        FROM games
        WHERE char_a = $1
        AND id_a = $2
        AND timestamp > now() - ($3 || ' week')::interval
        UNION ALL
        SELECT 
            char_a as opponent_char, 
            winner,
            'b' as position
        FROM games
        WHERE char_b = $1
        AND id_b = $2
        AND timestamp > now() - ($3 || ' week')::interval
    ) as combined_results
    GROUP BY opponent_char
    ORDER BY opponent_char;
    ",
    );
    match results
        .bind::<Integer, _>(i32::try_from(char_id).unwrap())
        .bind::<BigInt, _>(i64::try_from(id).unwrap())
        .bind::<Integer, _>(i32::try_from(duration).unwrap())
        .get_results::<crate::stats::Matchup>(db)
        .await
    {
        Ok(results) => Ok(results),
        Err(_) => return Err("Matchups not found".to_string()),
    }
}

pub async fn get_supporters(db: &mut crate::Connection<'_>) -> Result<Vec<(i64, String)>, String> {
    match schema::tags::table
        .inner_join(schema::players::table.on(schema::tags::player_id.eq(schema::players::id)))
        .select((schema::tags::player_id, schema::players::name))
        .filter(schema::tags::tag.eq("VIP"))
        .load::<(i64, String)>(db)
        .await
    {
        Ok(supporters) => Ok(supporters),
        Err(_) => Err("Supporters not found".to_string()),
    }
}

pub async fn player_exists(db: &mut crate::Connection<'_>, player_id: i64) -> Result<bool, String> {
    let exists = match schema::players::table
        .filter(schema::players::id.eq(player_id))
        .count()
        .get_result::<i64>(db)
        .await
    {
        Ok(count) => Ok(count > 0),
        Err(_) => Err("Player not found".to_string()),
    };

    exists
}

#[cfg(test)]
mod leaderboard_snapshot_tests {
    use super::{leaderboard_scope, prepare_leaderboard_snapshot};
    use crate::responses::LeaderboardEntry;

    #[test]
    fn leaderboard_keys_map_to_the_expected_snapshot_scope() {
        assert_eq!(leaderboard_scope("leaderboard_all").unwrap(), ("global", -1));
        assert_eq!(leaderboard_scope("leaderboard_legend").unwrap(), ("legend", -1));
        assert_eq!(
            leaderboard_scope("leaderboard_char_3").unwrap(),
            ("character", 3)
        );
        assert!(leaderboard_scope("leaderboard_char_99").is_err());
        assert!(leaderboard_scope("unexpected").is_err());
    }

    #[test]
    fn official_entries_are_prepared_with_player_and_character_data() {
        let json = serde_json::to_string(&[LeaderboardEntry {
            rank: 7,
            player_id: "123456789".to_owned(),
            player_name: "Player".to_owned(),
            char_id: 3,
            rating: 10_000_123,
        }])
        .unwrap();
        let prepared = prepare_leaderboard_snapshot(
            "leaderboard_char_3",
            &json,
            chrono::Utc::now(),
        )
        .unwrap();

        assert_eq!(prepared.snapshot.board, "character");
        assert_eq!(prepared.snapshot.scope_char_id, 3);
        assert_eq!(prepared.entries.len(), 1);
        assert_eq!(prepared.entries[0].rank, 7);
        assert_eq!(prepared.entries[0].player_id, 123456789);
        assert_eq!(prepared.entries[0].char_id, 3);
        assert_eq!(prepared.entries[0].rating, 10_000_123);
    }

    #[test]
    fn malformed_or_mismatched_leaderboard_entries_are_rejected() {
        let invalid_id = r#"[{"rank":1,"player_id":"not-an-id","player_name":"Player","char_id":3,"rating":1000}]"#;
        assert!(prepare_leaderboard_snapshot(
            "leaderboard_char_3",
            invalid_id,
            chrono::Utc::now(),
        )
        .is_err());

        let mismatched_character = r#"[{"rank":1,"player_id":"123","player_name":"Player","char_id":4,"rating":1000}]"#;
        assert!(prepare_leaderboard_snapshot(
            "leaderboard_char_3",
            mismatched_character,
            chrono::Utc::now(),
        )
        .is_err());
    }

    #[test]
    fn empty_leaderboard_snapshots_are_rejected() {
        assert!(prepare_leaderboard_snapshot(
            "leaderboard_all",
            "[]",
            chrono::Utc::now(),
        )
        .is_err());
    }
}
