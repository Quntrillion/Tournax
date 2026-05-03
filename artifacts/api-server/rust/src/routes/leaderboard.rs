use crate::auth_middleware::AuthUser;
use crate::error::Result;
use crate::state::AppState;
use axum::{
    extract::{Query, State},
    routing::get,
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub fn router() -> Router<Arc<AppState>> {
    Router::new().route("/leaderboard", get(leaderboard))
}

#[derive(Deserialize)]
struct LeaderboardQuery {
    game: Option<String>,
    #[serde(rename = "type", default = "default_type")]
    lb_type: String,
    #[serde(default = "default_timeframe")]
    timeframe: String,
    #[serde(default = "default_scope")]
    scope: String,
    state: Option<String>,
}

fn default_type() -> String { "wins".into() }
fn default_timeframe() -> String { "all".into() }
fn default_scope() -> String { "national".into() }

async fn leaderboard(
    State(state): State<Arc<AppState>>,
    AuthUser(_user): AuthUser,
    Query(q): Query<LeaderboardQuery>,
) -> Result<Json<Value>> {
    if q.lb_type == "trust" || q.lb_type == "elo" {
        let order_col = if q.lb_type == "elo" { "elo" } else { "trust_score" };
        let mut sql = format!(
            "SELECT id, name, handle, avatar, game, state, city, trust_score, trust_tier, elo, elo_tier, paid_matches_played, tournament_wins FROM users WHERE role = 'player'"
        );
        if let (Some(st), true) = (&q.state, q.scope == "state") {
            sql.push_str(&format!(" AND state = '{}'", st.replace('\'', "''")));
        }
        sql.push_str(&format!(" ORDER BY {} DESC NULLS LAST LIMIT 50", order_col));

        let rows = sqlx::query(&sql).fetch_all(&state.db).await?;
        let result: Vec<Value> = rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                use sqlx::Row;
                json!({
                    "id": row.get::<i32, _>("id"),
                    "name": row.get::<Option<String>, _>("name"),
                    "handle": row.get::<Option<String>, _>("handle"),
                    "avatar": row.get::<Option<String>, _>("avatar").unwrap_or_else(|| "🔥".into()),
                    "game": row.get::<Option<String>, _>("game"),
                    "state": row.get::<Option<String>, _>("state"),
                    "city": row.get::<Option<String>, _>("city"),
                    "trustScore": row.get::<Option<i32>, _>("trust_score").unwrap_or(500),
                    "trustTier": row.get::<Option<String>, _>("trust_tier").unwrap_or_else(|| "Trusted".into()),
                    "elo": row.get::<Option<i32>, _>("elo").unwrap_or(1000),
                    "eloTier": row.get::<Option<String>, _>("elo_tier").unwrap_or_else(|| "Silver".into()),
                    "totalMatches": row.get::<Option<i32>, _>("paid_matches_played").unwrap_or(0),
                    "wins": row.get::<Option<i32>, _>("tournament_wins").unwrap_or(0),
                    "totalEarnings": 0,
                    "rank": i + 1,
                })
            })
            .collect();
        return Ok(Json(json!(result)));
    }

    let week_ago = (chrono::Utc::now() - chrono::Duration::days(7)).to_rfc3339();
    let mut match_ids: Option<Vec<i32>> = None;

    if q.game.as_deref().map(|g| g != "all").unwrap_or(false) || q.timeframe == "week" {
        let mut match_sql = "SELECT id FROM matches WHERE 1=1".to_string();
        if let Some(game) = &q.game {
            if game != "all" {
                match_sql.push_str(&format!(" AND game = '{}'", game.replace('\'', "''")));
            }
        }
        if q.timeframe == "week" {
            match_sql.push_str(&format!(" AND created_at >= '{}'", week_ago));
        }
        let rows = sqlx::query(&match_sql).fetch_all(&state.db).await?;
        let ids: Vec<i32> = rows.iter().map(|r| { use sqlx::Row; r.get("id") }).collect();
        if ids.is_empty() {
            return Ok(Json(json!([])));
        }
        match_ids = Some(ids);
    }

    let order_col = match q.lb_type.as_str() {
        "earnings" => "COALESCE(SUM(mp.reward::float8), 0) DESC",
        "kills" => "COALESCE(SUM(mp.kills), 0) DESC",
        _ => "COUNT(CASE WHEN mp.reward::float8 > 0 THEN 1 END) DESC",
    };

    let select_col = match q.lb_type.as_str() {
        "earnings" => "COALESCE(SUM(mp.reward::float8), 0) AS stat_val",
        "kills" => "CAST(COALESCE(SUM(mp.kills), 0) AS float8) AS stat_val",
        _ => "CAST(COUNT(CASE WHEN mp.reward::float8 > 0 THEN 1 END) AS float8) AS stat_val",
    };

    let match_filter = if let Some(ids) = &match_ids {
        let id_list: Vec<String> = ids.iter().map(|i| i.to_string()).collect();
        format!(" AND mp.match_id IN ({})", id_list.join(","))
    } else {
        String::new()
    };

    let state_filter = if q.scope == "state" {
        if let Some(st) = &q.state {
            format!(" AND u.state = '{}'", st.replace('\'', "''"))
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let sql = format!(
        r#"SELECT u.id, u.name, u.handle, u.avatar, u.game, u.state, u.city,
               u.trust_score, u.trust_tier, u.elo, u.elo_tier, u.paid_matches_played, u.tournament_wins,
               {}
           FROM users u
           LEFT JOIN match_participants mp ON mp.user_id = u.id {}
           WHERE u.role = 'player' {}
           GROUP BY u.id
           ORDER BY {} NULLS LAST
           LIMIT 50"#,
        select_col, match_filter, state_filter, order_col
    );

    let rows = sqlx::query(&sql).fetch_all(&state.db).await?;
    let result: Vec<Value> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            use sqlx::Row;
            let stat_val: f64 = row.try_get("stat_val").unwrap_or(0.0);
            let lb_type = q.lb_type.as_str();
            json!({
                "id": row.get::<i32, _>("id"),
                "name": row.get::<Option<String>, _>("name"),
                "handle": row.get::<Option<String>, _>("handle"),
                "avatar": row.get::<Option<String>, _>("avatar").unwrap_or_else(|| "🔥".into()),
                "game": row.get::<Option<String>, _>("game"),
                "state": row.get::<Option<String>, _>("state"),
                "city": row.get::<Option<String>, _>("city"),
                "trustScore": row.get::<Option<i32>, _>("trust_score").unwrap_or(500),
                "trustTier": row.get::<Option<String>, _>("trust_tier").unwrap_or_else(|| "Trusted".into()),
                "elo": row.get::<Option<i32>, _>("elo").unwrap_or(1000),
                "eloTier": row.get::<Option<String>, _>("elo_tier").unwrap_or_else(|| "Silver".into()),
                "totalMatches": row.get::<Option<i32>, _>("paid_matches_played").unwrap_or(0),
                "wins": if lb_type == "wins" { stat_val as i64 } else { row.get::<Option<i32>, _>("tournament_wins").unwrap_or(0) as i64 },
                "kills": if lb_type == "kills" { stat_val as i64 } else { 0 },
                "totalEarnings": if lb_type == "earnings" { stat_val } else { 0.0 },
                "rank": i + 1,
            })
        })
        .collect();

    Ok(Json(json!(result)))
}
