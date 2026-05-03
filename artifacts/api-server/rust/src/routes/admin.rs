use crate::auth_middleware::AdminUser;
use crate::error::{bad_request, not_found, Result};
use crate::models::{fetch_user_sql, get_host_badge, get_trust_tier, DbUser};
use crate::notify::notify;
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    routing::{delete, get, patch, post, put},
    Json, Router,
};
use bcrypt::{hash, DEFAULT_COST};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/admin/dashboard", get(dashboard))
        .route("/admin/players", get(list_players))
        .route("/admin/hosts", get(list_hosts))
        .route("/admin/matches", get(admin_list_matches))
        .route("/admin/players/:id/status", patch(update_player_status))
        .route("/admin/players/:id/balance", patch(update_player_balance))
        .route("/admin/hosts/:id/recommend", patch(toggle_recommend))
        .route("/admin/hosts/:id/status", patch(update_host_status))
        .route("/admin/withdrawals", get(list_withdrawals))
        .route("/admin/withdrawals/:id", patch(update_withdrawal))
        .route("/admin/add-balance-requests", get(list_add_balance))
        .route("/admin/add-balance-requests/:id", patch(update_add_balance))
        .route("/admin/complaints", get(list_complaints))
        .route("/admin/complaints/:id", patch(update_complaint))
        .route("/admin/create-host", post(create_host))
        .route("/admin/create-admin", post(create_admin_user))
        .route("/admin/settings", get(get_settings).put(save_settings))
        .route("/admin/host-applications", get(host_applications))
        .route("/admin/host-applications/:id", patch(update_host_application))
        .route("/admin/esports-applications", get(esports_applications))
        .route("/admin/esports-applications/:id", patch(update_esports_application))
        .route("/admin/platform-earnings", get(platform_earnings))
        .route("/admin/users/:id/trust", patch(adjust_trust))
        .route("/admin/matches/:id/escrow", get(match_escrow))
        .route("/admin/auctions/:id/status", patch(update_auction_status))
}

async fn dashboard(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
) -> Result<Json<Value>> {
    let players = sqlx::query!("SELECT id, status, trust_score, trust_tier FROM users WHERE role = 'player'")
        .fetch_all(&state.db).await?;
    let hosts = sqlx::query!("SELECT id, email, name, role, game, recommended, COALESCE(host_rating_avg, 0)::float8 as host_rating_avg, host_rating_count, host_badge FROM users WHERE role = 'host'")
        .fetch_all(&state.db).await?;
    let admins = sqlx::query!("SELECT id, email, name, role FROM users WHERE role = 'admin'")
        .fetch_all(&state.db).await?;
    let matches = sqlx::query!("SELECT id, status, COALESCE(entry_fee, 0)::float8 as entry_fee, filled_slots FROM matches")
        .fetch_all(&state.db).await?;
    let pending_withdrawals = sqlx::query!("SELECT id FROM withdrawal_requests WHERE status = 'pending'")
        .fetch_all(&state.db).await?;
    let complaints = sqlx::query!("SELECT id FROM complaints").fetch_all(&state.db).await?;

    let flagged_players: Vec<Value> = players.iter()
        .filter(|p| p.trust_score.unwrap_or(500) < 300 || p.status.as_deref() == Some("banned"))
        .map(|p| json!({ "id": p.id, "status": p.status, "trustScore": p.trust_score, "trustTier": p.trust_tier }))
        .collect();
    let flagged_hosts: Vec<Value> = hosts.iter()
        .filter(|h| h.host_badge.as_deref() == Some("Flagged Host"))
        .map(|h| json!({ "id": h.id, "email": h.email, "name": h.name, "hostBadge": h.host_badge, "hostRatingAvg": h.host_rating_avg, "hostRatingCount": h.host_rating_count }))
        .collect();

    let completed_matches: Vec<_> = matches.iter().filter(|m| m.status.as_deref() == Some("completed")).collect();
    let total_revenue: f64 = completed_matches.iter().map(|m| m.filled_slots as f64 * m.entry_fee.unwrap_or(0.0)).sum();
    let platform_fees = total_revenue * 0.05;

    Ok(Json(json!({
        "totalPlayers": players.len(),
        "activePlayers": players.iter().filter(|p| p.status.as_deref() == Some("active")).count(),
        "pendingKyc": players.iter().filter(|p| p.status.as_deref() == Some("pending")).count(),
        "hosts": hosts.len(),
        "totalMatches": matches.len(),
        "liveNow": matches.iter().filter(|m| m.status.as_deref() == Some("live")).count(),
        "pendingWithdrawals": pending_withdrawals.len(),
        "totalRevenue": total_revenue,
        "platformFees": platform_fees,
        "complaintsCount": complaints.len(),
        "adminList": admins.iter().map(|a| json!({ "id": a.id, "email": a.email, "name": a.name, "role": a.role })).collect::<Vec<_>>(),
        "flaggedPlayers": flagged_players,
        "flaggedHosts": flagged_hosts,
        "hostList": hosts.iter().map(|h| json!({
            "id": h.id, "email": h.email, "name": h.name, "role": h.role, "game": h.game,
            "recommended": h.recommended, "hostRatingAvg": h.host_rating_avg,
            "hostRatingCount": h.host_rating_count, "hostBadge": h.host_badge,
        })).collect::<Vec<_>>(),
    })))
}

async fn list_players(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
) -> Result<Json<Value>> {
    let players = sqlx::query_as::<_, DbUser>(&format!("{} WHERE role = 'player' ORDER BY id DESC", fetch_user_sql()))
        .fetch_all(&state.db).await?;
    Ok(Json(json!(players.iter().map(|p| p.serialize()).collect::<Vec<_>>())))
}

async fn list_hosts(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
) -> Result<Json<Value>> {
    let hosts = sqlx::query_as::<_, DbUser>(&format!("{} WHERE role = 'host' ORDER BY id DESC", fetch_user_sql()))
        .fetch_all(&state.db).await?;
    Ok(Json(json!(hosts.iter().map(|h| h.serialize()).collect::<Vec<_>>())))
}

async fn admin_list_matches(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
) -> Result<Json<Value>> {
    let matches = sqlx::query!(
        "SELECT id, code, game, mode, status, filled_slots, slots, COALESCE(entry_fee, 0)::float8 as entry_fee, start_time, host_id FROM matches ORDER BY created_at DESC LIMIT 200"
    )
    .fetch_all(&state.db).await?;
    Ok(Json(json!(matches.iter().map(|m| json!({
        "id": m.id,
        "code": m.code,
        "game": m.game,
        "mode": m.mode,
        "status": m.status,
        "filledSlots": m.filled_slots,
        "slots": m.slots,
        "entryFee": m.entry_fee,
        "startTime": m.start_time.map(|d| d.to_rfc3339()),
        "hostId": m.host_id,
    })).collect::<Vec<_>>())))
}

#[derive(Deserialize)]
struct StatusBody {
    status: Option<String>,
}

async fn update_player_status(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Path(id): Path<i32>,
    Json(body): Json<StatusBody>,
) -> Result<Json<Value>> {
    let status = body.status.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("status required"))?;
    sqlx::query!("UPDATE users SET status = $1 WHERE id = $2 AND role = 'player'", status, id)
        .execute(&state.db).await?;
    Ok(Json(json!({ "success": true })))
}

#[derive(Deserialize)]
struct BalanceBody {
    balance: Option<f64>,
    operation: Option<String>,
}

async fn update_player_balance(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Path(id): Path<i32>,
    Json(body): Json<BalanceBody>,
) -> Result<Json<Value>> {
    let amount = body.balance.ok_or_else(|| bad_request("balance required"))?;
    match body.operation.as_deref() {
        Some("add") => { sqlx::query!("UPDATE users SET balance = balance + $1 WHERE id = $2", amount, id).execute(&state.db).await?; }
        Some("subtract") => { sqlx::query!("UPDATE users SET balance = GREATEST(0, balance - $1) WHERE id = $2", amount, id).execute(&state.db).await?; }
        _ => { sqlx::query!("UPDATE users SET balance = $1 WHERE id = $2", amount, id).execute(&state.db).await?; }
    }
    Ok(Json(json!({ "success": true })))
}

#[derive(Deserialize)]
struct RecommendBody {
    recommended: Option<bool>,
}

async fn toggle_recommend(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Path(id): Path<i32>,
    Json(body): Json<RecommendBody>,
) -> Result<Json<Value>> {
    let val = body.recommended.unwrap_or(false);
    sqlx::query!("UPDATE users SET recommended = $1 WHERE id = $2 AND role = 'host'", val, id)
        .execute(&state.db).await?;
    Ok(Json(json!({ "success": true })))
}

async fn update_host_status(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Path(id): Path<i32>,
    Json(body): Json<StatusBody>,
) -> Result<Json<Value>> {
    let status = body.status.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("status required"))?;
    sqlx::query!("UPDATE users SET status = $1 WHERE id = $2 AND role = 'host'", status, id)
        .execute(&state.db).await?;
    Ok(Json(json!({ "success": true })))
}

async fn list_withdrawals(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
) -> Result<Json<Value>> {
    let rows = sqlx::query!(
        "SELECT w.id, w.user_id, COALESCE(w.amount, 0)::float8 as amount, w.upi_id, w.status, w.created_at, u.name, u.email FROM withdrawal_requests w LEFT JOIN users u ON u.id = w.user_id ORDER BY w.created_at DESC"
    )
    .fetch_all(&state.db).await?;
    Ok(Json(json!(rows.iter().map(|r| json!({
        "id": r.id,
        "userId": r.user_id,
        "amount": r.amount,
        "upiId": r.upi_id,
        "status": r.status,
        "createdAt": r.created_at.map(|d| d.to_rfc3339()),
        "userName": r.name,
        "userEmail": r.email,
    })).collect::<Vec<_>>())))
}

#[derive(Deserialize)]
struct WithdrawalUpdateBody {
    status: Option<String>,
    note: Option<String>,
}

async fn update_withdrawal(
    State(state): State<Arc<AppState>>,
    AdminUser(admin): AdminUser,
    Path(id): Path<i32>,
    Json(body): Json<WithdrawalUpdateBody>,
) -> Result<Json<Value>> {
    let status = body.status.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("status required"))?;
    let row = sqlx::query!("UPDATE withdrawal_requests SET status = $1 WHERE id = $2 RETURNING user_id, COALESCE(amount, 0)::float8 as amount", status, id)
        .fetch_optional(&state.db).await?.ok_or_else(|| not_found("Request not found"))?;
    if status == "rejected" {
        let _ = sqlx::query!("UPDATE users SET balance = balance + $1 WHERE id = $2", row.amount.unwrap_or(0.0), row.user_id)
            .execute(&state.db).await;
    }
    let msg = format!("Your withdrawal request of {} GC has been {}.", row.amount.unwrap_or(0.0).floor(), status);
    let state_clone = state.clone();
    let user_id = row.user_id;
    tokio::spawn(async move {
        notify(&state_clone, user_id, "withdrawal_update", &msg, Some("/wallet")).await;
    });
    Ok(Json(json!({ "success": true })))
}

async fn list_add_balance(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
) -> Result<Json<Value>> {
    let rows = sqlx::query!(
        "SELECT r.id, r.user_id, COALESCE(r.amount, 0)::float8 as amount, r.utr_number, r.receipt_url, r.status, r.created_at, u.name, u.email FROM add_balance_requests r LEFT JOIN users u ON u.id = r.user_id ORDER BY r.created_at DESC"
    )
    .fetch_all(&state.db).await?;
    Ok(Json(json!(rows.iter().map(|r| json!({
        "id": r.id,
        "userId": r.user_id,
        "amount": r.amount,
        "utrNumber": r.utr_number,
        "receiptUrl": r.receipt_url,
        "status": r.status,
        "createdAt": r.created_at.map(|d| d.to_rfc3339()),
        "userName": r.name,
        "userEmail": r.email,
    })).collect::<Vec<_>>())))
}

#[derive(Deserialize)]
struct AddBalanceUpdateBody {
    status: Option<String>,
}

async fn update_add_balance(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Path(id): Path<i32>,
    Json(body): Json<AddBalanceUpdateBody>,
) -> Result<Json<Value>> {
    let status = body.status.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("status required"))?;
    let row = sqlx::query!("UPDATE add_balance_requests SET status = $1 WHERE id = $2 RETURNING user_id, COALESCE(amount, 0)::float8 as amount", status, id)
        .fetch_optional(&state.db).await?.ok_or_else(|| not_found("Request not found"))?;
    if status == "approved" {
        let _ = sqlx::query!("UPDATE users SET balance = balance + $1 WHERE id = $2", row.amount.unwrap_or(0.0), row.user_id)
            .execute(&state.db).await;
    }
    let msg = format!("Your add balance request of {} GC has been {}.", row.amount.unwrap_or(0.0).floor(), status);
    let state_clone = state.clone();
    let user_id = row.user_id;
    tokio::spawn(async move {
        notify(&state_clone, user_id, "balance_update", &msg, Some("/wallet")).await;
    });
    Ok(Json(json!({ "success": true })))
}

async fn list_complaints(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
) -> Result<Json<Value>> {
    let rows = sqlx::query!(
        "SELECT c.id, c.complainant_id, c.against_user_id, c.type, c.description, c.status, c.created_at, u1.name as complainant_name, u2.name as against_name FROM complaints c LEFT JOIN users u1 ON u1.id = c.complainant_id LEFT JOIN users u2 ON u2.id = c.against_user_id ORDER BY c.created_at DESC"
    )
    .fetch_all(&state.db).await?;
    Ok(Json(json!(rows.iter().map(|r| json!({
        "id": r.id,
        "complainantId": r.complainant_id,
        "againstUserId": r.against_user_id,
        "type": r.r#type,
        "description": r.description,
        "status": r.status,
        "createdAt": r.created_at.map(|d| d.to_rfc3339()),
        "complainantName": r.complainant_name,
        "againstName": r.against_name,
    })).collect::<Vec<_>>())))
}

async fn update_complaint(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Path(id): Path<i32>,
    Json(body): Json<StatusBody>,
) -> Result<Json<Value>> {
    let status = body.status.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("status required"))?;
    sqlx::query!("UPDATE complaints SET status = $1 WHERE id = $2", status, id)
        .execute(&state.db).await?;
    Ok(Json(json!({ "success": true })))
}

#[derive(Deserialize)]
struct CreateHostBody {
    email: Option<String>,
    password: Option<String>,
    name: Option<String>,
    game: Option<String>,
}

async fn create_host(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Json(body): Json<CreateHostBody>,
) -> Result<Json<Value>> {
    let email = body.email.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Email required"))?;
    let password = body.password.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Password required"))?;
    let existing = sqlx::query!("SELECT id FROM users WHERE LOWER(email) = LOWER($1)", email)
        .fetch_optional(&state.db).await?;
    if existing.is_some() { return Err(bad_request("Email already registered")); }
    let pw_hash = hash(&password, DEFAULT_COST).map_err(|e| crate::error::AppError::Internal(anyhow::anyhow!(e)))?;
    let row = sqlx::query!(
        "INSERT INTO users (email, password, name, game, role, status, profile_setup, balance) VALUES ($1, $2, $3, $4, 'host', 'active', true, 0) RETURNING id",
        email, pw_hash, body.name.as_deref(), body.game.as_deref()
    )
    .fetch_one(&state.db).await?;
    let rc = format!("Tx-host{:0>3}", row.id);
    let _ = sqlx::query!("UPDATE users SET referral_code = $1 WHERE id = $2", rc, row.id).execute(&state.db).await;
    Ok(Json(json!({ "success": true, "id": row.id })))
}

#[derive(Deserialize)]
struct CreateAdminBody {
    email: Option<String>,
    password: Option<String>,
    name: Option<String>,
}

async fn create_admin_user(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Json(body): Json<CreateAdminBody>,
) -> Result<Json<Value>> {
    let email = body.email.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Email required"))?;
    let password = body.password.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Password required"))?;
    let existing = sqlx::query!("SELECT id FROM users WHERE LOWER(email) = LOWER($1)", email)
        .fetch_optional(&state.db).await?;
    if existing.is_some() { return Err(bad_request("Email already registered")); }
    let pw_hash = hash(&password, DEFAULT_COST).map_err(|e| crate::error::AppError::Internal(anyhow::anyhow!(e)))?;
    let row = sqlx::query!(
        "INSERT INTO users (email, password, name, role, status, profile_setup, balance) VALUES ($1, $2, $3, 'admin', 'active', true, 0) RETURNING id",
        email, pw_hash, body.name.as_deref()
    )
    .fetch_one(&state.db).await?;
    Ok(Json(json!({ "success": true, "id": row.id })))
}

async fn get_settings(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
) -> Result<Json<Value>> {
    let rows = sqlx::query!("SELECT key, value FROM settings")
        .fetch_all(&state.db).await?;
    let settings: serde_json::Map<String, Value> = rows.into_iter()
        .map(|r| (r.key, serde_json::from_str(&r.value).unwrap_or(json!(r.value))))
        .collect();
    Ok(Json(json!(settings)))
}

async fn save_settings(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>> {
    if let Some(obj) = body.as_object() {
        for (key, val) in obj {
            let val_str = val.to_string();
            let _ = sqlx::query!("INSERT INTO settings (key, value) VALUES ($1, $2) ON CONFLICT (key) DO UPDATE SET value = $2", key, val_str)
                .execute(&state.db).await;
        }
    }
    Ok(Json(json!({ "success": true })))
}

async fn host_applications(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
) -> Result<Json<Value>> {
    let rows = sqlx::query!(
        "SELECT ha.id, ha.user_id, ha.status, ha.created_at, u.name, u.email, u.game FROM host_applications ha LEFT JOIN users u ON u.id = ha.user_id ORDER BY ha.created_at DESC"
    )
    .fetch_all(&state.db).await.unwrap_or_default();
    Ok(Json(json!(rows.iter().map(|r| json!({
        "id": r.id,
        "userId": r.user_id,
        "status": r.status,
        "createdAt": r.created_at.map(|d| d.to_rfc3339()),
        "userName": r.name,
        "userEmail": r.email,
        "userGame": r.game,
    })).collect::<Vec<_>>())))
}

async fn update_host_application(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Path(id): Path<i32>,
    Json(body): Json<StatusBody>,
) -> Result<Json<Value>> {
    let status = body.status.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("status required"))?;
    let row = sqlx::query!("UPDATE host_applications SET status = $1 WHERE id = $2 RETURNING user_id", status, id)
        .fetch_optional(&state.db).await?.ok_or_else(|| not_found("Application not found"))?;
    if status == "approved" {
        let _ = sqlx::query!("UPDATE users SET role = 'host', status = 'active', profile_setup = true WHERE id = $1", row.user_id)
            .execute(&state.db).await;
    }
    Ok(Json(json!({ "success": true })))
}

async fn esports_applications(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
) -> Result<Json<Value>> {
    let rows = sqlx::query!(
        "SELECT es.id, es.user_id, es.game_ign, es.verification_screenshot, es.status, es.created_at, u.name, u.email FROM esports_stats es LEFT JOIN users u ON u.id = es.user_id WHERE es.status = 'pending' ORDER BY es.created_at DESC"
    )
    .fetch_all(&state.db).await.unwrap_or_default();
    Ok(Json(json!(rows.iter().map(|r| json!({
        "id": r.id,
        "userId": r.user_id,
        "gameIgn": r.game_ign,
        "screenshotUrl": r.verification_screenshot,
        "status": r.status,
        "createdAt": r.created_at.map(|d| d.to_rfc3339()),
        "userName": r.name,
        "userEmail": r.email,
    })).collect::<Vec<_>>())))
}

async fn update_esports_application(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Path(id): Path<i32>,
    Json(body): Json<StatusBody>,
) -> Result<Json<Value>> {
    let status = body.status.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("status required"))?;
    let row = sqlx::query!("UPDATE esports_stats SET status = $1 WHERE id = $2 RETURNING user_id", status, id)
        .fetch_optional(&state.db).await?.ok_or_else(|| not_found("Application not found"))?;
    if status == "approved" {
        let _ = sqlx::query!("UPDATE users SET is_esports_player = true WHERE id = $1", row.user_id).execute(&state.db).await;
    }
    Ok(Json(json!({ "success": true })))
}

async fn platform_earnings(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
) -> Result<Json<Value>> {
    let rows = sqlx::query!("SELECT id, match_code, COALESCE(amount, 0)::float8 as amount, created_at FROM platform_earnings ORDER BY created_at DESC LIMIT 200")
        .fetch_all(&state.db).await?;
    let total: f64 = rows.iter().map(|r| r.amount.unwrap_or(0.0)).sum();
    Ok(Json(json!({ "total": total, "records": rows.iter().map(|r| json!({ "id": r.id, "matchCode": r.match_code, "amount": r.amount, "createdAt": r.created_at.map(|d| d.to_rfc3339()) })).collect::<Vec<_>>() })))
}

#[derive(Deserialize)]
struct TrustAdjustBody {
    delta: Option<i32>,
    reason: Option<String>,
}

async fn adjust_trust(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Path(id): Path<i32>,
    Json(body): Json<TrustAdjustBody>,
) -> Result<Json<Value>> {
    let delta = body.delta.ok_or_else(|| bad_request("delta required"))?;
    let reason = body.reason.as_deref().unwrap_or("Admin adjustment").to_string();
    let row = sqlx::query!("UPDATE users SET trust_score = GREATEST(0, LEAST(1000, trust_score + $1)) WHERE id = $2 RETURNING trust_score", delta, id)
        .fetch_optional(&state.db).await?.ok_or_else(|| not_found("User not found"))?;
    let new_score = row.trust_score.unwrap_or(500);
    let tier = get_trust_tier(new_score);
    let _ = sqlx::query!("UPDATE users SET trust_tier = $1 WHERE id = $2", tier, id).execute(&state.db).await;
    let _ = sqlx::query!("INSERT INTO trust_score_events (user_id, event_type, point_change, reason) VALUES ($1, 'admin_adjustment', $2, $3)", id, delta, reason).execute(&state.db).await;
    Ok(Json(json!({ "success": true, "newTrustScore": new_score, "trustTier": tier })))
}

async fn match_escrow(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let txs = sqlx::query!(
        "SELECT id, user_id, type, COALESCE(amount, 0)::float8 as amount, created_at FROM match_escrow_transactions WHERE match_id = $1 ORDER BY created_at ASC",
        id
    )
    .fetch_all(&state.db).await?;
    Ok(Json(json!(txs.iter().map(|t| json!({
        "id": t.id,
        "userId": t.user_id,
        "type": t.r#type,
        "amount": t.amount,
        "createdAt": t.created_at.map(|d| d.to_rfc3339()),
    })).collect::<Vec<_>>())))
}

async fn update_auction_status(
    State(state): State<Arc<AppState>>,
    _admin: AdminUser,
    Path(id): Path<i32>,
    Json(body): Json<StatusBody>,
) -> Result<Json<Value>> {
    let status = body.status.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("status required"))?;
    sqlx::query!("UPDATE auctions SET status = $1 WHERE id = $2", status, id)
        .execute(&state.db).await?;
    Ok(Json(json!({ "success": true })))
}
