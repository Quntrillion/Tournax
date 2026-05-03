use crate::auth_middleware::AuthUser;
use crate::error::{bad_request, forbidden, not_found, Result};
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    routing::{delete, get, post},
    Json, Router,
};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/groups", get(list_groups).post(create_group))
        .route("/groups/public", get(list_public_groups))
        .route("/groups/:id", get(get_group))
        .route("/groups/:id/messages", get(get_messages).post(send_message))
        .route("/groups/:id/join", post(join_group))
        .route("/groups/:id/leave", post(leave_group))
        .route("/groups/:id/members", get(list_members))
        .route("/groups/:id/request", post(request_join))
        .route("/groups/:id/requests/:req_id/approve", post(approve_join))
        .route("/groups/:id/requests/:req_id/reject", post(reject_join))
        .route("/groups/:id/messages/:msg_id/react", post(react_message))
}

fn retention_cutoff(days: i32) -> chrono::DateTime<Utc> {
    Utc::now() - chrono::Duration::days(days as i64)
}

async fn group_with_preview(state: &AppState, group_id: i32, user_id: i32) -> Result<Value> {
    let group = sqlx::query!(
        "SELECT id, name, avatar, type, created_by, max_members, message_retention_days, is_public FROM groups WHERE id = $1",
        group_id
    )
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| not_found("Group not found"))?;

    let retention = group.message_retention_days.unwrap_or(3);
    let cutoff = retention_cutoff(retention);
    let members = sqlx::query!("SELECT user_id FROM group_members WHERE group_id = $1", group_id)
        .fetch_all(&state.db).await?;
    let last_msg = sqlx::query!(
        "SELECT content, created_at FROM group_messages WHERE group_id = $1 AND created_at >= $2 ORDER BY created_at DESC LIMIT 1",
        group_id, cutoff
    )
    .fetch_optional(&state.db).await?;
    let unread_count = sqlx::query!(
        "SELECT COUNT(*) as cnt FROM group_messages WHERE group_id = $1 AND created_at >= $2",
        group_id, cutoff
    )
    .fetch_one(&state.db).await?.cnt.unwrap_or(0);

    Ok(json!({
        "id": group.id,
        "name": group.name,
        "avatar": group.avatar,
        "type": group.r#type,
        "createdBy": group.created_by,
        "maxMembers": group.max_members,
        "messageRetentionDays": retention,
        "isPublic": group.is_public.unwrap_or(false),
        "membersCount": members.len(),
        "lastMessage": last_msg.map(|m| json!({ "content": m.content, "createdAt": m.created_at.map(|d| d.to_rfc3339()) })),
        "unreadCount": unread_count,
    }))
}

async fn list_groups(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>> {
    let memberships = sqlx::query!("SELECT group_id FROM group_members WHERE user_id = $1", user.id)
        .fetch_all(&state.db).await?;
    let mut groups = Vec::new();
    for m in &memberships {
        let group_type = sqlx::query!("SELECT type FROM groups WHERE id = $1", m.group_id)
            .fetch_optional(&state.db).await?;
        if let Some(g) = group_type {
            if g.r#type.as_deref() == Some("match") { continue; }
        }
        if let Ok(g) = group_with_preview(&state, m.group_id, user.id).await {
            groups.push(g);
        }
    }
    Ok(Json(json!(groups)))
}

async fn list_public_groups(
    State(state): State<Arc<AppState>>,
    _auth: AuthUser,
) -> Result<Json<Value>> {
    let rows = sqlx::query!(
        "SELECT id FROM groups WHERE is_public = true AND type != 'match' ORDER BY created_at DESC LIMIT 50"
    )
    .fetch_all(&state.db).await?;
    let mut result = Vec::new();
    for r in &rows {
        if let Ok(g) = group_with_preview(&state, r.id, 0).await { result.push(g); }
    }
    Ok(Json(json!(result)))
}

#[derive(Deserialize)]
struct CreateGroupBody {
    name: Option<String>,
    avatar: Option<String>,
    #[serde(rename = "isPublic")]
    is_public: Option<bool>,
}

async fn create_group(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Json(body): Json<CreateGroupBody>,
) -> Result<Json<Value>> {
    let name = body.name.as_deref().map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad_request("Group name required"))?;

    let group_id = if user.role == "host" {
        let existing = sqlx::query!("SELECT id FROM groups WHERE created_by = $1 AND type = 'host'", user.id)
            .fetch_optional(&state.db).await?;
        if existing.is_some() { return Err(bad_request("You already have a group. Hosts can only create one group.")); }
        let avatar = body.avatar.as_deref().unwrap_or("🎮").to_string();
        let g = sqlx::query!(
            "INSERT INTO groups (name, avatar, type, created_by, message_retention_days, is_public) VALUES ($1, $2, 'host', $3, 1, $4) RETURNING id",
            name, avatar, user.id, body.is_public.unwrap_or(false)
        ).fetch_one(&state.db).await?;
        g.id
    } else if user.role == "player" {
        let cnt = sqlx::query!("SELECT COUNT(*) as cnt FROM groups WHERE created_by = $1 AND type = 'player'", user.id)
            .fetch_one(&state.db).await?.cnt.unwrap_or(0);
        if cnt >= 5 { return Err(bad_request("You have reached the maximum limit of 5 groups.")); }
        let avatar = body.avatar.as_deref().unwrap_or("⚔️").to_string();
        let g = sqlx::query!(
            "INSERT INTO groups (name, avatar, type, created_by, max_members, message_retention_days, is_public) VALUES ($1, $2, 'player', $3, 10, 3, $4) RETURNING id",
            name, avatar, user.id, body.is_public.unwrap_or(false)
        ).fetch_one(&state.db).await?;
        g.id
    } else {
        return Err(forbidden("Only players and hosts can create groups"));
    };

    sqlx::query!("INSERT INTO group_members (group_id, user_id) VALUES ($1, $2)", group_id, user.id)
        .execute(&state.db).await?;
    let g = group_with_preview(&state, group_id, user.id).await?;
    Ok(Json(g))
}

async fn get_group(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    Ok(Json(group_with_preview(&state, id, user.id).await?))
}

async fn get_messages(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let group = sqlx::query!("SELECT message_retention_days, type FROM groups WHERE id = $1", id)
        .fetch_optional(&state.db).await?
        .ok_or_else(|| not_found("Group not found"))?;
    let is_member = sqlx::query!("SELECT id FROM group_members WHERE group_id = $1 AND user_id = $2", id, user.id)
        .fetch_optional(&state.db).await?.is_some();
    if !is_member && group.r#type.as_deref() != Some("match") {
        return Err(forbidden("You are not a member of this group"));
    }
    let retention = group.message_retention_days.unwrap_or(3);
    let cutoff = retention_cutoff(retention);
    let msgs = sqlx::query!(
        "SELECT m.id, m.content, m.created_at, m.user_id, u.name, u.handle, u.avatar FROM group_messages m LEFT JOIN users u ON u.id = m.user_id WHERE m.group_id = $1 AND m.created_at >= $2 ORDER BY m.created_at ASC",
        id, cutoff
    )
    .fetch_all(&state.db).await?;
    let result: Vec<Value> = msgs.iter().map(|m| json!({
        "id": m.id,
        "content": m.content,
        "createdAt": m.created_at.map(|d| d.to_rfc3339()),
        "userId": m.user_id,
        "userName": m.name,
        "userHandle": m.handle,
        "userAvatar": m.avatar,
    })).collect();
    Ok(Json(json!(result)))
}

#[derive(Deserialize)]
struct SendMessageBody {
    content: Option<String>,
}

async fn send_message(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
    Json(body): Json<SendMessageBody>,
) -> Result<Json<Value>> {
    let content = body.content.as_deref().map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad_request("Message content required"))?;
    let is_member = sqlx::query!("SELECT id FROM group_members WHERE group_id = $1 AND user_id = $2", id, user.id)
        .fetch_optional(&state.db).await?.is_some();
    if !is_member { return Err(forbidden("You are not a member of this group")); }
    let msg = sqlx::query!(
        "INSERT INTO group_messages (group_id, user_id, content) VALUES ($1, $2, $3) RETURNING id, created_at",
        id, user.id, content
    )
    .fetch_one(&state.db).await?;
    let result = json!({
        "id": msg.id,
        "content": content,
        "createdAt": msg.created_at.map(|d| d.to_rfc3339()),
        "userId": user.id,
        "userName": user.name,
        "userHandle": user.handle,
        "userAvatar": user.avatar,
    });
    state.emit_to_user(0, &format!("group:{}:message", id), result.clone());
    Ok(Json(result))
}

async fn join_group(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let group = sqlx::query!("SELECT id, max_members, is_public, type FROM groups WHERE id = $1", id)
        .fetch_optional(&state.db).await?
        .ok_or_else(|| not_found("Group not found"))?;
    if !group.is_public.unwrap_or(false) { return Err(forbidden("This group is private")); }
    let cnt = sqlx::query!("SELECT COUNT(*) as cnt FROM group_members WHERE group_id = $1", id)
        .fetch_one(&state.db).await?.cnt.unwrap_or(0);
    if let Some(max) = group.max_members {
        if cnt >= max as i64 { return Err(bad_request("Group is full")); }
    }
    let _ = sqlx::query!("INSERT INTO group_members (group_id, user_id) VALUES ($1, $2) ON CONFLICT DO NOTHING", id, user.id)
        .execute(&state.db).await;
    Ok(Json(json!({ "success": true })))
}

async fn leave_group(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    sqlx::query!("DELETE FROM group_members WHERE group_id = $1 AND user_id = $2", id, user.id)
        .execute(&state.db).await?;
    Ok(Json(json!({ "success": true })))
}

async fn list_members(
    State(state): State<Arc<AppState>>,
    AuthUser(_user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let members = sqlx::query!(
        "SELECT u.id, u.name, u.handle, u.avatar, u.role FROM group_members gm LEFT JOIN users u ON u.id = gm.user_id WHERE gm.group_id = $1",
        id
    )
    .fetch_all(&state.db).await?;
    let result: Vec<Value> = members.iter().map(|m| json!({
        "id": m.id,
        "name": m.name,
        "handle": m.handle,
        "avatar": m.avatar.as_deref().unwrap_or("🔥"),
        "role": m.role,
    })).collect();
    Ok(Json(json!(result)))
}

async fn request_join(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let _ = sqlx::query!("INSERT INTO group_join_requests (group_id, user_id, status) VALUES ($1, $2, 'pending') ON CONFLICT DO NOTHING", id, user.id)
        .execute(&state.db).await;
    Ok(Json(json!({ "success": true })))
}

async fn approve_join(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path((group_id, req_id)): Path<(i32, i32)>,
) -> Result<Json<Value>> {
    let group = sqlx::query!("SELECT created_by FROM groups WHERE id = $1", group_id)
        .fetch_optional(&state.db).await?
        .ok_or_else(|| not_found("Group not found"))?;
    if group.created_by != Some(user.id) { return Err(forbidden("Only group creator can approve")); }
    let req = sqlx::query!("UPDATE group_join_requests SET status = 'approved' WHERE id = $1 AND group_id = $2 RETURNING user_id", req_id, group_id)
        .fetch_optional(&state.db).await?
        .ok_or_else(|| not_found("Request not found"))?;
    let _ = sqlx::query!("INSERT INTO group_members (group_id, user_id) VALUES ($1, $2) ON CONFLICT DO NOTHING", group_id, req.user_id)
        .execute(&state.db).await;
    Ok(Json(json!({ "success": true })))
}

async fn reject_join(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path((group_id, req_id)): Path<(i32, i32)>,
) -> Result<Json<Value>> {
    let group = sqlx::query!("SELECT created_by FROM groups WHERE id = $1", group_id)
        .fetch_optional(&state.db).await?
        .ok_or_else(|| not_found("Group not found"))?;
    if group.created_by != Some(user.id) { return Err(forbidden("Only group creator can reject")); }
    sqlx::query!("UPDATE group_join_requests SET status = 'rejected' WHERE id = $1 AND group_id = $2", req_id, group_id)
        .execute(&state.db).await?;
    Ok(Json(json!({ "success": true })))
}

#[derive(Deserialize)]
struct ReactBody {
    emoji: Option<String>,
}

async fn react_message(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path((group_id, msg_id)): Path<(i32, i32)>,
    Json(body): Json<ReactBody>,
) -> Result<Json<Value>> {
    let emoji = body.emoji.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Emoji required"))?;
    let _ = sqlx::query!(
        "INSERT INTO message_reactions (message_id, user_id, emoji) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
        msg_id, user.id, emoji
    )
    .execute(&state.db).await;
    Ok(Json(json!({ "success": true })))
}
