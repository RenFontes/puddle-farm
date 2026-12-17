#![allow(unused)]
#![allow(clippy::all)]

use std::io::Write;
use std::fmt::{Display, Formatter};

use diesel::{
    deserialize::{self, FromSql, FromSqlRow},
    expression::AsExpression,
    pg::{Pg, PgValue},
    serialize::{self, IsNull, Output, ToSql},
    sql_types::SqlType,
    prelude::*,
};
use crate::schema::{
    self, games, leaderboard_entries, leaderboard_snapshots, player_names, players, tags,
    player_ratings,
};

use chrono::NaiveDateTime;
#[derive(Selectable, Insertable, Queryable, Identifiable)]
#[diesel(primary_key(timestamp, id_a, id_b))]
pub struct Game {
    pub timestamp: NaiveDateTime,
    pub id_a: i64,
    pub name_a_id: i32,
    pub char_a: i16,
    pub platform_a: i16,
    pub control_a: Option<i16>,
    pub id_b: i64,
    pub name_b_id: i32,
    pub char_b: i16,
    pub platform_b: i16,
    pub control_b: Option<i16>,
    pub winner: i16,
    pub game_floor: i16,
    pub value_a: i64,
    pub value_b: i64,
    pub real_timestamp: Option<NaiveDateTime>,
}

#[derive(QueryableByName, Clone)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct GameWithNames {
    #[diesel(sql_type = diesel::sql_types::Timestamp)]
    pub timestamp: NaiveDateTime,
    #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Timestamp>)]
    pub real_timestamp: Option<NaiveDateTime>,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub id_a: i64,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub name_a: String,
    #[diesel(sql_type = diesel::sql_types::SmallInt)]
    pub char_a: i16,
    #[diesel(sql_type = diesel::sql_types::SmallInt)]
    pub platform_a: i16,
    #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::SmallInt>)]
    pub control_a: Option<i16>,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub id_b: i64,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub name_b: String,
    #[diesel(sql_type = diesel::sql_types::SmallInt)]
    pub char_b: i16,
    #[diesel(sql_type = diesel::sql_types::SmallInt)]
    pub platform_b: i16,
    #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::SmallInt>)]
    pub control_b: Option<i16>,
    #[diesel(sql_type = diesel::sql_types::SmallInt)]
    pub winner: i16,
    #[diesel(sql_type = diesel::sql_types::SmallInt)]
    pub game_floor: i16,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub value_a: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub value_b: i64,
}

#[derive(Selectable, Insertable, Queryable, Identifiable)]
#[diesel(primary_key(id, name))]
pub struct PlayerName {
    pub id: i64,
    pub name: String,
    pub last_seen_at: Option<NaiveDateTime>,
}

#[derive(Selectable, Insertable, Queryable, Identifiable, Clone)]
#[diesel(primary_key(id, char_id))]
pub struct PlayerRating {
    pub id: i64,
    pub char_id: i16,
    pub value: i64,
    pub control: Option<i16>,
}

#[derive(Insertable)]
#[diesel(table_name = leaderboard_snapshots)]
pub struct NewLeaderboardSnapshot {
    pub board: String,
    pub scope_char_id: i16,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Insertable)]
#[diesel(table_name = leaderboard_entries)]
pub struct NewLeaderboardEntry {
    pub board: String,
    pub scope_char_id: i16,
    pub rank: i32,
    pub player_id: i64,
    pub player_name: String,
    pub char_id: i16,
    pub rating: i64,
}

#[derive(Selectable, Insertable, Queryable, Clone)]
pub struct Player {
    pub id: i64,
    pub name: String,
    pub platform: i16,
    pub api_key: Option<String>,
    pub rcode_check_code: Option<String>,
}

#[derive(Selectable, Insertable, Queryable)]
pub struct Tag {
    pub id: i32,
    pub player_id: i64,
    pub tag: String,
    pub style: String,
}