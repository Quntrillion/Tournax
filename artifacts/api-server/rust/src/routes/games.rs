use crate::auth_middleware::{AdminUser, AuthUser};
use crate::error::{bad_request, not_found, Result};
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    routing::{delete, get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/games", get(list_games))
        .route("/admin/games", post(create_game))
        .route("/admin/games/:id", delete(delete_game))
        .route("/admin/games/:id/modes", post(add_mode))
        .route("/admin/games/:id/modes/:mode_id", delete(delete_mode))
}

async fn list_games(
    State(state): State<Arc<AppState>>,
    _auth: AuthUser,
) -> Result<Json<Value>> {
    let games = sqlx::query!("SELECT id, name FROM games ORDER BY name")
        .fetch_all(&state.db)
        .await?;

    let mut result = Vec::new();
    for g in &games {
        let modes = sqlx::query!(
            "SELECT id, name, team_size FROM game_modes WHERE game_id = $1",
            g.id
        )
        .fetch_all(&state.db)
        .await?;
        result.push(json!({
            "id": g.id,
            "name": g.name,
            "modes": modes.iter().map(|m| json!({ "id": m.id, "name": m.name, "teamSize": m.team_size })).collect::<Vec<_>>(),
        }));
    }
    Ok(Json(json!(result)))
}

#[derive(Deserialize)]
struct CreateGameBody {
    name: Option<String>,
}

async fn create_game(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Json(body): Json<CreateGameBody>,
) -> Result<Json<Value>> {
    let name = body.name.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Game name required"))?;
    let existing = sqlx::query!("SELECT id FROM games WHERE name = $1", name)
        .fetch_optional(&state.db)
        .await?;
    if existing.is_some() {
        return Err(bad_request("Game already exists"));
    }
    let row = sqlx::query!("INSERT INTO games (name) VALUES ($1) RETURNING id, name", name)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(json!({ "id": row.id, "name": row.name, "modes": [] })))
}

async fn delete_game(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    sqlx::query!("DELETE FROM game_modes WHERE game_id = $1", id).execute(&state.db).await?;
    sqlx::query!("DELETE FROM games WHERE id = $1", id).execute(&state.db).await?;
    Ok(Json(json!({ "success": true })))
}

#[derive(Deserialize)]
struct AddModeBody {
    name: Option<String>,
    #[serde(rename = "teamSize")]
    team_size: Option<i32>,
}

async fn add_mode(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Path(id): Path<i32>,
    Json(body): Json<AddModeBody>,
) -> Result<Json<Value>> {
    let name = body.name.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Mode name required"))?;
    let team_size = body.team_size.unwrap_or(1);
    let row = sqlx::query!(
        "INSERT INTO game_modes (game_id, name, team_size) VALUES ($1, $2, $3) RETURNING id, name, team_size",
        id, name, team_size
    )
    .fetch_one(&state.db)
    .await?;
    Ok(Json(json!({ "id": row.id, "name": row.name, "teamSize": row.team_size })))
}

async fn delete_mode(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Path((game_id, mode_id)): Path<(i32, i32)>,
) -> Result<Json<Value>> {
    sqlx::query!("DELETE FROM game_modes WHERE id = $1 AND game_id = $2", mode_id, game_id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "success": true })))
}
