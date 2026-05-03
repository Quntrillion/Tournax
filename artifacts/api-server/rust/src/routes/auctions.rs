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
        .route("/auctions", get(list_auctions).post(create_auction))
        .route("/auctions/my-history", get(my_auction_history))
        .route("/auctions/:id", get(get_auction))
        .route("/auctions/:id/bid", post(place_bid))
        .route("/auctions/:id/bids", delete(clear_bids))
        .route("/auctions/:id/result", post(set_result))
        .route("/auctions/:id", delete(delete_auction))
}

async fn list_auctions(
    State(state): State<Arc<AppState>>,
    _auth: AuthUser,
) -> Result<Json<Value>> {
    let auctions = sqlx::query!(
        "SELECT id, title, status, budget_per_team, created_at FROM auctions ORDER BY created_at DESC"
    )
    .fetch_all(&state.db)
    .await?;

    let mut result = Vec::new();
    for a in &auctions {
        let teams_count = sqlx::query!("SELECT COUNT(*) as cnt FROM auction_teams WHERE auction_id = $1", a.id)
            .fetch_one(&state.db).await?.cnt.unwrap_or(0);
        let total_pool: f64 = sqlx::query!(
            "SELECT COALESCE(SUM(amount::float8), 0) as total FROM auction_bids WHERE auction_id = $1",
            a.id
        )
        .fetch_one(&state.db).await?.total.unwrap_or(0.0);
        result.push(json!({
            "id": a.id,
            "title": a.title,
            "status": a.status,
            "budgetPerTeam": a.budget_per_team,
            "createdAt": a.created_at.map(|d| d.to_rfc3339()),
            "teamsCount": teams_count,
            "totalPool": total_pool,
        }));
    }
    Ok(Json(json!(result)))
}

async fn my_auction_history(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>> {
    let my_bids = sqlx::query!(
        "SELECT DISTINCT auction_id FROM auction_bids WHERE user_id = $1",
        user.id
    )
    .fetch_all(&state.db)
    .await?;
    if my_bids.is_empty() { return Ok(Json(json!([]))); }
    let ids: Vec<i32> = my_bids.iter().map(|r| r.auction_id).collect();
    let placeholders = ids.iter().enumerate().map(|(i, _)| format!("${}", i + 1)).collect::<Vec<_>>().join(",");
    let sql = format!("SELECT id, title, status, budget_per_team, created_at FROM auctions WHERE id IN ({}) AND status = 'completed' ORDER BY created_at DESC", placeholders);
    let mut q = sqlx::query(&sql);
    for id in &ids { q = q.bind(id); }
    let rows = q.fetch_all(&state.db).await?;

    let mut result = Vec::new();
    for row in &rows {
        use sqlx::Row;
        let auction_id: i32 = row.get("id");
        let bids = sqlx::query!(
            "SELECT COALESCE(amount::float8, 0) as amount, user_id, team_id FROM auction_bids WHERE auction_id = $1",
            auction_id
        ).fetch_all(&state.db).await?;
        let total_pool: f64 = bids.iter().map(|b| b.amount.unwrap_or(0.0)).sum();
        let my_total: f64 = bids.iter().filter(|b| b.user_id == user.id).map(|b| b.amount.unwrap_or(0.0)).sum();
        let result_row = sqlx::query!("SELECT winning_team_id FROM auction_results WHERE auction_id = $1", auction_id)
            .fetch_optional(&state.db).await?;
        result.push(json!({
            "id": auction_id,
            "title": row.get::<Option<String>, _>("title"),
            "status": row.get::<Option<String>, _>("status"),
            "budgetPerTeam": row.get::<Option<f64>, _>("budget_per_team"),
            "totalPool": total_pool,
            "myTotalBid": my_total,
            "result": result_row.map(|r| json!({ "winningTeamId": r.winning_team_id })),
        }));
    }
    Ok(Json(json!(result)))
}

async fn get_auction(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let auction = sqlx::query!("SELECT id, title, status, budget_per_team, created_at FROM auctions WHERE id = $1", id)
        .fetch_optional(&state.db).await?
        .ok_or_else(|| not_found("Auction not found"))?;
    let teams = sqlx::query!("SELECT id, name, logo, display_order FROM auction_teams WHERE auction_id = $1 ORDER BY display_order", id)
        .fetch_all(&state.db).await?;
    let players = sqlx::query!("SELECT id, name, role, team_id, position FROM auction_players WHERE auction_id = $1 ORDER BY position", id)
        .fetch_all(&state.db).await?;
    let bids = sqlx::query!("SELECT team_id, user_id, COALESCE(amount::float8, 0) as amount FROM auction_bids WHERE auction_id = $1", id)
        .fetch_all(&state.db).await?;
    let mut team_bid_totals: std::collections::HashMap<i32, f64> = std::collections::HashMap::new();
    let mut user_bids: std::collections::HashMap<i32, f64> = std::collections::HashMap::new();
    let mut total_pool = 0.0f64;
    for bid in &bids {
        let amt = bid.amount.unwrap_or(0.0);
        *team_bid_totals.entry(bid.team_id).or_insert(0.0) += amt;
        total_pool += amt;
        if bid.user_id == user.id {
            *user_bids.entry(bid.team_id).or_insert(0.0) += amt;
        }
    }
    let teams_with_details: Vec<Value> = teams.iter().map(|t| {
        let team_players: Vec<Value> = players.iter()
            .filter(|p| p.team_id == Some(t.id))
            .map(|p| json!({ "id": p.id, "name": p.name, "role": p.role, "position": p.position }))
            .collect();
        json!({
            "id": t.id,
            "name": t.name,
            "logo": t.logo,
            "displayOrder": t.display_order,
            "players": team_players,
            "totalBidAmount": team_bid_totals.get(&t.id).copied().unwrap_or(0.0),
            "myBidAmount": user_bids.get(&t.id).copied().unwrap_or(0.0),
        })
    }).collect();
    let result = sqlx::query!("SELECT winning_team_id FROM auction_results WHERE auction_id = $1", id)
        .fetch_optional(&state.db).await?;
    Ok(Json(json!({
        "id": auction.id,
        "title": auction.title,
        "status": auction.status,
        "budgetPerTeam": auction.budget_per_team,
        "createdAt": auction.created_at.map(|d| d.to_rfc3339()),
        "teams": teams_with_details,
        "totalPool": total_pool,
        "result": result.map(|r| json!({ "winningTeamId": r.winning_team_id })),
    })))
}

#[derive(Deserialize)]
struct CreateAuctionBody {
    title: Option<String>,
    #[serde(rename = "budgetPerTeam")]
    budget_per_team: Option<f64>,
    teams: Option<Vec<Value>>,
    players: Option<Vec<Value>>,
}

async fn create_auction(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Json(body): Json<CreateAuctionBody>,
) -> Result<Json<Value>> {
    let title = body.title.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Title required"))?;
    let budget = body.budget_per_team.unwrap_or(0.0);
    let auction = sqlx::query!(
        "INSERT INTO auctions (title, status, budget_per_team) VALUES ($1, 'upcoming', $2) RETURNING id",
        title, budget
    )
    .fetch_one(&state.db)
    .await?;
    if let Some(teams) = body.teams {
        for (i, team) in teams.iter().enumerate() {
            let name = team["name"].as_str().unwrap_or("Team");
            let logo = team["logo"].as_str();
            sqlx::query!("INSERT INTO auction_teams (auction_id, name, logo, display_order) VALUES ($1, $2, $3, $4)", auction.id, name, logo, i as i32)
                .execute(&state.db).await?;
        }
    }
    if let Some(players) = body.players {
        for (i, player) in players.iter().enumerate() {
            let name = player["name"].as_str().unwrap_or("Player");
            let role = player["role"].as_str();
            let team_id: Option<i32> = player["teamId"].as_i64().map(|v| v as i32);
            sqlx::query!("INSERT INTO auction_players (auction_id, name, role, team_id, position) VALUES ($1, $2, $3, $4, $5)", auction.id, name, role, team_id, i as i32)
                .execute(&state.db).await?;
        }
    }
    Ok(Json(json!({ "id": auction.id, "title": title, "status": "upcoming" })))
}

#[derive(Deserialize)]
struct PlaceBidBody {
    #[serde(rename = "teamId")]
    team_id: Option<i32>,
    amount: Option<f64>,
}

async fn place_bid(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
    Json(body): Json<PlaceBidBody>,
) -> Result<Json<Value>> {
    let team_id = body.team_id.ok_or_else(|| bad_request("teamId required"))?;
    let amount = body.amount.ok_or_else(|| bad_request("amount required"))?;
    if amount <= 0.0 { return Err(bad_request("Amount must be positive")); }
    let auction = sqlx::query!("SELECT id, status, budget_per_team FROM auctions WHERE id = $1", id)
        .fetch_optional(&state.db).await?
        .ok_or_else(|| not_found("Auction not found"))?;
    if auction.status.as_deref() != Some("live") { return Err(bad_request("Auction is not live")); }
    let team_total: f64 = sqlx::query!(
        "SELECT COALESCE(SUM(amount::float8), 0) as total FROM auction_bids WHERE auction_id = $1 AND user_id = $2 AND team_id = $3",
        id, user.id, team_id
    )
    .fetch_one(&state.db).await?.total.unwrap_or(0.0);
    let budget = auction.budget_per_team.unwrap_or(f64::MAX);
    if team_total + amount > budget { return Err(bad_request(format!("Exceeds team budget of {}", budget))); }
    sqlx::query!(
        "INSERT INTO auction_bids (auction_id, team_id, user_id, amount) VALUES ($1, $2, $3, $4)",
        id, team_id, user.id, amount.to_string()
    )
    .execute(&state.db).await?;
    Ok(Json(json!({ "success": true })))
}

async fn clear_bids(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    sqlx::query!("DELETE FROM auction_bids WHERE auction_id = $1", id).execute(&state.db).await?;
    Ok(Json(json!({ "success": true })))
}

#[derive(Deserialize)]
struct SetResultBody {
    #[serde(rename = "winningTeamId")]
    winning_team_id: Option<i32>,
}

async fn set_result(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Path(id): Path<i32>,
    Json(body): Json<SetResultBody>,
) -> Result<Json<Value>> {
    let winning_team_id = body.winning_team_id.ok_or_else(|| bad_request("winningTeamId required"))?;
    sqlx::query!("UPDATE auctions SET status = 'completed' WHERE id = $1", id).execute(&state.db).await?;
    sqlx::query!(
        "INSERT INTO auction_results (auction_id, winning_team_id) VALUES ($1, $2) ON CONFLICT (auction_id) DO UPDATE SET winning_team_id = $2",
        id, winning_team_id
    )
    .execute(&state.db).await?;
    Ok(Json(json!({ "success": true })))
}

async fn delete_auction(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    sqlx::query!("DELETE FROM auction_bids WHERE auction_id = $1", id).execute(&state.db).await?;
    sqlx::query!("DELETE FROM auction_results WHERE auction_id = $1", id).execute(&state.db).await?;
    sqlx::query!("DELETE FROM auction_players WHERE auction_id = $1", id).execute(&state.db).await?;
    sqlx::query!("DELETE FROM auction_teams WHERE auction_id = $1", id).execute(&state.db).await?;
    sqlx::query!("DELETE FROM auctions WHERE id = $1", id).execute(&state.db).await?;
    Ok(Json(json!({ "success": true })))
}
