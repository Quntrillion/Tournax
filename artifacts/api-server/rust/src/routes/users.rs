use crate::auth_middleware::AuthUser;
use crate::error::{bad_request, forbidden, not_found, Result};
use crate::models::{fetch_user_sql, DbUser};
use crate::notify::notify;
use crate::state::AppState;
use axum::{
    extract::{Path, Query, State},
    routing::{delete, get, post, put},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/users/explore", get(explore))
        .route("/users/notifications", get(notifications))
        .route("/users/lft", get(list_lft))
        .route("/users/lft/apply", post(apply_lft))
        .route("/users/lft/leave", delete(leave_lft))
        .route("/users/:id", get(get_user))
        .route("/users/:id/follow", post(follow_user).delete(unfollow_user))
        .route("/users/:id/followers", get(followers))
        .route("/users/:id/following", get(following))
        .route("/users/:id/squad", get(user_squad))
        .route("/users/complaints", get(list_complaints).post(submit_complaint))
        .route("/users/profile", put(update_profile))
        .route("/users/esports", post(apply_esports))
        .route("/users/trust-history", get(trust_history))
}

async fn serialize_public_user(state: &AppState, u: &DbUser, current_user_id: i32) -> Value {
    let is_following = sqlx::query!(
        "SELECT id FROM follows WHERE follower_id = $1 AND following_id = $2",
        current_user_id, u.id
    )
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten()
    .is_some();

    json!({
        "id": u.id,
        "name": u.name,
        "handle": u.handle,
        "avatar": u.avatar.as_deref().unwrap_or("🔥"),
        "role": u.role,
        "game": u.game,
        "followersCount": u.followers_count.unwrap_or(0),
        "followingCount": u.following_count.unwrap_or(0),
        "hostRatingAvg": u.host_rating_avg.unwrap_or(0.0),
        "hostRatingCount": u.host_rating_count.unwrap_or(0),
        "hostBadge": u.host_badge.as_deref().unwrap_or("New Host"),
        "trustScore": u.trust_score.unwrap_or(500),
        "trustTier": u.trust_tier.as_deref().unwrap_or("Trusted"),
        "elo": u.elo.unwrap_or(1000),
        "eloTier": u.elo_tier.as_deref().unwrap_or("Silver"),
        "bio": u.bio,
        "state": u.state,
        "city": u.city,
        "isFollowing": is_following,
        "recommended": u.recommended.unwrap_or(false),
        "isEsportsPlayer": u.is_esports_player.unwrap_or(false),
        "profileAnimation": u.profile_animation,
        "profileColor": u.profile_color,
        "equippedFrame": u.equipped_frame,
        "equippedBadge": u.equipped_badge,
        "equippedHandleColor": u.equipped_handle_color,
        "tournamentWins": u.tournament_wins.unwrap_or(0),
        "paidMatchesPlayed": u.paid_matches_played.unwrap_or(0),
        "loginStreak": u.login_streak.unwrap_or(0),
        "maxStreak": u.max_streak.unwrap_or(0),
        "ingameRole": u.ingame_role,
        "instagram": u.instagram,
        "discord": u.discord,
        "x": u.x,
        "youtube": u.youtube,
        "twitch": u.twitch,
    })
}

#[derive(Deserialize)]
struct ExploreQuery {
    search: Option<String>,
    game: Option<String>,
}

async fn explore(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Query(q): Query<ExploreQuery>,
) -> Result<Json<Value>> {
    let search = q.search.as_deref().map(|s| format!("%{}%", s));
    let game = q.game.as_deref().unwrap_or("").to_string();

    let mut host_sql = format!("{} WHERE role = 'host'", fetch_user_sql());
    if !game.is_empty() {
        host_sql.push_str(&format!(" AND LOWER(game) = LOWER('{}')", game.replace('\'', "''")));
    }
    if let Some(ref s) = search {
        host_sql.push_str(&format!(" AND (LOWER(handle) LIKE LOWER('{}') OR LOWER(name) LIKE LOWER('{}'))", s.replace('\'', "''"), s.replace('\'', "''")));
    }

    let hosts = sqlx::query_as::<_, DbUser>(&host_sql).fetch_all(&state.db).await?;
    let admins = sqlx::query_as::<_, DbUser>(&format!("{} WHERE role = 'admin'", fetch_user_sql()))
        .fetch_all(&state.db).await?;

    let mut player_sql = format!("{} WHERE role = 'player'", fetch_user_sql());
    if !game.is_empty() {
        player_sql.push_str(&format!(" AND LOWER(game) = LOWER('{}')", game.replace('\'', "''")));
    }
    if let Some(ref s) = search {
        player_sql.push_str(&format!(" AND (LOWER(handle) LIKE LOWER('{}') OR LOWER(name) LIKE LOWER('{}'))", s.replace('\'', "''"), s.replace('\'', "''")));
    }
    let players = sqlx::query_as::<_, DbUser>(&player_sql).fetch_all(&state.db).await?;

    let mut recommended_hosts = Vec::new();
    for u in admins.iter().chain(hosts.iter().take(5)) {
        recommended_hosts.push(serialize_public_user(&state, u, user.id).await);
    }

    let mut most_active_players: Vec<(i32, &DbUser)> = Vec::new();
    for p in &players {
        let cnt = sqlx::query!("SELECT COUNT(*) as cnt FROM match_participants WHERE user_id = $1", p.id)
            .fetch_one(&state.db).await?.cnt.unwrap_or(0) as i32;
        most_active_players.push((cnt, p));
    }
    most_active_players.sort_by(|a, b| b.0.cmp(&a.0));
    most_active_players.truncate(10);
    let mut active_player_list = Vec::new();
    for (_, p) in &most_active_players {
        active_player_list.push(serialize_public_user(&state, p, user.id).await);
    }

    Ok(Json(json!({ "recommendedHosts": recommended_hosts, "mostActivePlayers": active_player_list })))
}

async fn get_user(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let target = sqlx::query_as::<_, DbUser>(&format!("{} WHERE id = $1", fetch_user_sql()))
        .bind(id).fetch_optional(&state.db).await?
        .ok_or_else(|| not_found("User not found"))?;
    Ok(Json(serialize_public_user(&state, &target, user.id).await))
}

async fn follow_user(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    if user.id == id { return Err(bad_request("Cannot follow yourself")); }
    let target = sqlx::query!("SELECT id FROM users WHERE id = $1", id)
        .fetch_optional(&state.db).await?.ok_or_else(|| not_found("User not found"))?;
    let already = sqlx::query!("SELECT id FROM follows WHERE follower_id = $1 AND following_id = $2", user.id, id)
        .fetch_optional(&state.db).await?.is_some();
    if already { return Ok(Json(json!({ "success": true }))); }
    sqlx::query!("INSERT INTO follows (follower_id, following_id) VALUES ($1, $2)", user.id, id)
        .execute(&state.db).await?;
    sqlx::query!("UPDATE users SET following_count = following_count + 1 WHERE id = $1", user.id)
        .execute(&state.db).await?;
    sqlx::query!("UPDATE users SET followers_count = followers_count + 1 WHERE id = $1", id)
        .execute(&state.db).await?;
    let follower_name = user.name.as_deref().unwrap_or(user.handle.as_deref().unwrap_or("Someone"));
    let msg = format!("{} started following you! 👀", follower_name);
    let state_clone = state.clone();
    tokio::spawn(async move {
        notify(&state_clone, id, "follow", &msg, Some(&format!("/users/{}", user.id))).await;
    });
    Ok(Json(json!({ "success": true })))
}

async fn unfollow_user(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let deleted = sqlx::query!("DELETE FROM follows WHERE follower_id = $1 AND following_id = $2 RETURNING id", user.id, id)
        .fetch_optional(&state.db).await?;
    if deleted.is_some() {
        let _ = sqlx::query!("UPDATE users SET following_count = GREATEST(0, following_count - 1) WHERE id = $1", user.id).execute(&state.db).await;
        let _ = sqlx::query!("UPDATE users SET followers_count = GREATEST(0, followers_count - 1) WHERE id = $1", id).execute(&state.db).await;
    }
    Ok(Json(json!({ "success": true })))
}

async fn followers(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let follows = sqlx::query!("SELECT follower_id FROM follows WHERE following_id = $1", id)
        .fetch_all(&state.db).await?;
    let mut result = Vec::new();
    for f in &follows {
        if let Ok(Some(u)) = sqlx::query_as::<_, DbUser>(&format!("{} WHERE id = $1", fetch_user_sql()))
            .bind(f.follower_id).fetch_optional(&state.db).await
        {
            result.push(serialize_public_user(&state, &u, user.id).await);
        }
    }
    Ok(Json(json!(result)))
}

async fn following(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let follows = sqlx::query!("SELECT following_id FROM follows WHERE follower_id = $1", id)
        .fetch_all(&state.db).await?;
    let mut result = Vec::new();
    for f in &follows {
        if let Ok(Some(u)) = sqlx::query_as::<_, DbUser>(&format!("{} WHERE id = $1", fetch_user_sql()))
            .bind(f.following_id).fetch_optional(&state.db).await
        {
            result.push(serialize_public_user(&state, &u, user.id).await);
        }
    }
    Ok(Json(json!(result)))
}

async fn notifications(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>> {
    let notifs = sqlx::query!(
        "SELECT id, type, message, read, created_at FROM notifications WHERE user_id = $1 ORDER BY created_at DESC LIMIT 50",
        user.id
    )
    .fetch_all(&state.db).await?;
    let result: Vec<Value> = notifs.iter().map(|n| json!({
        "id": n.id,
        "type": n.r#type,
        "message": n.message,
        "read": n.read.unwrap_or(false),
        "createdAt": n.created_at.map(|d| d.to_rfc3339()),
    })).collect();
    Ok(Json(json!(result)))
}

async fn list_lft(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>> {
    let rows = sqlx::query_as::<_, DbUser>(&format!("{} WHERE is_esports_player = true AND ingame_role IS NOT NULL ORDER BY elo DESC NULLS LAST LIMIT 50", fetch_user_sql()))
        .fetch_all(&state.db).await?;
    let mut result = Vec::new();
    for u in &rows {
        result.push(serialize_public_user(&state, u, user.id).await);
    }
    Ok(Json(json!(result)))
}

#[derive(Deserialize)]
struct ApplyLftBody {
    #[serde(rename = "ingameRole")]
    ingame_role: Option<String>,
}

async fn apply_lft(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Json(body): Json<ApplyLftBody>,
) -> Result<Json<Value>> {
    if !user.is_esports_player.unwrap_or(false) {
        return Err(forbidden("Only esports-verified players can apply for LFT"));
    }
    let role = body.ingame_role.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("ingameRole required"))?;
    sqlx::query!("UPDATE users SET ingame_role = $1 WHERE id = $2", role, user.id)
        .execute(&state.db).await?;
    Ok(Json(json!({ "success": true })))
}

async fn leave_lft(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>> {
    sqlx::query!("UPDATE users SET ingame_role = NULL WHERE id = $1", user.id)
        .execute(&state.db).await?;
    Ok(Json(json!({ "success": true })))
}

async fn user_squad(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let squads = sqlx::query!("SELECT squad_id FROM squad_members WHERE user_id = $1", id)
        .fetch_all(&state.db).await?;
    Ok(Json(json!(squads.iter().map(|s| json!({ "squadId": s.squad_id })).collect::<Vec<_>>())))
}

async fn list_complaints(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>> {
    let complaints = sqlx::query!(
        "SELECT id, against_user_id, type, description, status, created_at FROM complaints WHERE complainant_id = $1 ORDER BY created_at DESC",
        user.id
    )
    .fetch_all(&state.db).await?;
    let result: Vec<Value> = complaints.iter().map(|c| json!({
        "id": c.id,
        "againstUserId": c.against_user_id,
        "type": c.r#type,
        "description": c.description,
        "status": c.status,
        "createdAt": c.created_at.map(|d| d.to_rfc3339()),
    })).collect();
    Ok(Json(json!(result)))
}

#[derive(Deserialize)]
struct ComplaintBody {
    #[serde(rename = "againstUserId")]
    against_user_id: Option<i32>,
    #[serde(rename = "type")]
    complaint_type: Option<String>,
    description: Option<String>,
    #[serde(rename = "matchId")]
    match_id: Option<i32>,
}

async fn submit_complaint(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Json(body): Json<ComplaintBody>,
) -> Result<Json<Value>> {
    let against = body.against_user_id.ok_or_else(|| bad_request("againstUserId required"))?;
    let ctype = body.complaint_type.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("type required"))?;
    let desc = body.description.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("description required"))?;
    if user.id == against { return Err(bad_request("Cannot complain against yourself")); }
    sqlx::query!(
        "INSERT INTO complaints (complainant_id, against_user_id, type, description, match_id, status) VALUES ($1, $2, $3, $4, $5, 'pending')",
        user.id, against, ctype, desc, body.match_id
    )
    .execute(&state.db).await?;
    Ok(Json(json!({ "success": true, "message": "Complaint submitted" })))
}

#[derive(Deserialize)]
struct UpdateProfileBody {
    bio: Option<String>,
    state: Option<String>,
    city: Option<String>,
    instagram: Option<String>,
    discord: Option<String>,
    x: Option<String>,
    youtube: Option<String>,
    twitch: Option<String>,
    #[serde(rename = "profileColor")]
    profile_color: Option<String>,
    #[serde(rename = "gameIgn")]
    game_ign: Option<String>,
}

async fn update_profile(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Json(body): Json<UpdateProfileBody>,
) -> Result<Json<Value>> {
    sqlx::query!(
        "UPDATE users SET bio = $1, state = $2, city = $3, instagram = $4, discord = $5, x = $6, youtube = $7, twitch = $8, profile_color = $9, game_ign = $10 WHERE id = $11",
        body.bio.as_deref(), body.state.as_deref(), body.city.as_deref(),
        body.instagram.as_deref(), body.discord.as_deref(), body.x.as_deref(),
        body.youtube.as_deref(), body.twitch.as_deref(),
        body.profile_color.as_deref(), body.game_ign.as_deref(), user.id
    )
    .execute(&state.db).await?;
    let updated = sqlx::query_as::<_, DbUser>(&format!("{} WHERE id = $1", fetch_user_sql()))
        .bind(user.id).fetch_one(&state.db).await?;
    Ok(Json(updated.serialize()))
}

#[derive(Deserialize)]
struct EsportsApplyBody {
    #[serde(rename = "gameIgn")]
    game_ign: Option<String>,
    #[serde(rename = "screenshotUrl")]
    screenshot_url: Option<String>,
}

async fn apply_esports(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Json(body): Json<EsportsApplyBody>,
) -> Result<Json<Value>> {
    let game_ign = body.game_ign.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("gameIgn required"))?;
    let screenshot_url = body.screenshot_url.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("screenshotUrl required"))?;
    sqlx::query!(
        "INSERT INTO esports_stats (user_id, game_ign, verification_screenshot, status) VALUES ($1, $2, $3, 'pending') ON CONFLICT (user_id) DO UPDATE SET game_ign = $2, verification_screenshot = $3, status = 'pending'",
        user.id, game_ign, screenshot_url
    )
    .execute(&state.db).await?;
    Ok(Json(json!({ "success": true, "message": "Application submitted for review" })))
}

async fn trust_history(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>> {
    let events = sqlx::query!(
        "SELECT id, event_type, point_change, reason, created_at FROM trust_score_events WHERE user_id = $1 ORDER BY created_at DESC LIMIT 50",
        user.id
    )
    .fetch_all(&state.db).await?;
    let result: Vec<Value> = events.iter().map(|e| json!({
        "id": e.id,
        "eventType": e.event_type,
        "pointChange": e.point_change,
        "reason": e.reason,
        "createdAt": e.created_at.map(|d| d.to_rfc3339()),
    })).collect();
    Ok(Json(json!(result)))
}
