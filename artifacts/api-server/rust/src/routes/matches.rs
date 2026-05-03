use crate::auth_middleware::AuthUser;
use crate::error::{bad_request, forbidden, not_found, AppError, Result};
use crate::models::{calc_elo_change, fetch_match_sql, fetch_user_sql, get_trust_tier, today_str, DbMatch, DbUser};
use crate::notify::notify;
use crate::state::AppState;
use axum::{
    extract::{Path, Query, State},
    routing::{delete, get, post, put},
    Json, Router,
};
use rand::Rng;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/matches", get(list_matches).post(create_match))
        .route("/matches/:id", get(get_match).delete(delete_match))
        .route("/matches/:id/join", post(join_match))
        .route("/matches/:id/room", put(update_room))
        .route("/matches/:id/go-live", post(go_live))
        .route("/matches/:id/submit-result", post(submit_result))
        .route("/matches/:id/players", get(list_players))
        .route("/matches/:id/leaderboard", put(update_leaderboard))
        .route("/matches/:id/participants/:pid", delete(kick_participant))
        .route("/matches/:id/review", post(review_match))
        .route("/matches/:id/bracket", get(get_bracket).post(create_bracket))
        .route("/players/:uid/matches", get(player_matches))
        .route("/my-matches", get(my_matches))
}

fn generate_code() -> String {
    let chars: Vec<char> = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789".chars().collect();
    let mut rng = rand::thread_rng();
    let mut code = String::from("TX");
    for _ in 0..6 {
        code.push(chars[rng.gen_range(0..chars.len())]);
    }
    code
}

async fn serialize_match(state: &AppState, m: &DbMatch, user_id: Option<i32>) -> Value {
    let host = sqlx::query_as::<_, DbUser>(&format!("{} WHERE id = $1", fetch_user_sql()))
        .bind(m.host_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();

    let mut is_following_host = false;
    let mut is_joined = false;
    let mut has_reviewed = false;

    if let Some(uid) = user_id {
        is_following_host = sqlx::query!(
            "SELECT id FROM follows WHERE follower_id = $1 AND following_id = $2",
            uid, m.host_id
        )
        .fetch_optional(&state.db).await.ok().flatten().is_some();

        is_joined = sqlx::query!(
            "SELECT id FROM match_participants WHERE match_id = $1 AND user_id = $2",
            m.id, uid
        )
        .fetch_optional(&state.db).await.ok().flatten().is_some();

        if m.status == "completed" && is_joined {
            has_reviewed = sqlx::query!(
                "SELECT id FROM host_ratings WHERE match_id = $1 AND rater_id = $2",
                m.id, uid
            )
            .fetch_optional(&state.db).await.ok().flatten().is_some();
        }
    }

    let entry_fee = m.entry_fee.unwrap_or(0.0);
    let showcase_prize_pool = m.showcase_prize_pool.unwrap_or(0.0);
    let host_contribution = m.host_contribution.unwrap_or(0.0);
    let host_stake = m.host_stake.unwrap_or(0.0);
    let host_commission_percent = m.host_commission_percent.unwrap_or(10.0);
    let escrow_balance = m.escrow_balance.unwrap_or(0.0);

    let entry_fee_pool = m.filled_slots as f64 * entry_fee;
    let host_percent = host_commission_percent / 100.0;
    let platform_percent = 0.05;
    let winners_percent = (1.0 - host_percent - platform_percent).max(0.0);
    let live_prize_pool = entry_fee_pool * winners_percent + host_contribution;
    let host_cut = entry_fee_pool * host_percent;
    let platform_cut = entry_fee_pool * platform_percent;

    let host_rating = if let Some(ref h) = host {
        if h.host_rating_count.unwrap_or(0) > 0 { h.host_rating_avg } else { None }
    } else { None };

    let reward_distribution: Option<Value> = m.reward_distribution.as_deref()
        .and_then(|s| serde_json::from_str(s).ok());
    let result_screenshot_urls: Vec<String> = m.result_screenshot_urls.as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    let custom_rules: Vec<Value> = m.custom_rules.as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();

    let mut result = json!({
        "id": m.id,
        "code": m.code,
        "game": m.game,
        "mode": m.mode,
        "category": m.category,
        "map": m.map,
        "isEsportsOnly": m.is_esports_only.unwrap_or(false),
        "teamSize": m.team_size,
        "entryFee": entry_fee,
        "showcasePrizePool": showcase_prize_pool,
        "hostContribution": host_contribution,
        "hostStake": host_stake,
        "hostCommissionPercent": host_commission_percent,
        "escrowBalance": escrow_balance,
        "escrowStatus": m.escrow_status.as_deref().unwrap_or("pending"),
        "prizeDistributedAt": m.prize_distributed_at.map(|d| d.to_rfc3339()),
        "minTrustScore": m.min_trust_score.unwrap_or(0),
        "livePrizePool": live_prize_pool,
        "hostCut": host_cut,
        "platformCut": platform_cut,
        "totalPool": entry_fee_pool + host_contribution,
        "winnersPercent": (winners_percent * 100.0).round() as i64,
        "hostPercent": (host_percent * 100.0).round() as i64,
        "startTime": m.start_time.map(|d| d.to_rfc3339()),
        "status": m.status,
        "slots": m.slots,
        "filledSlots": m.filled_slots,
        "hostId": m.host_id,
        "hostHandle": host.as_ref().and_then(|h| h.handle.as_deref()).unwrap_or("@host"),
        "hostName": host.as_ref().and_then(|h| h.name.as_deref()).unwrap_or("Host"),
        "hostAvatar": host.as_ref().and_then(|h| h.avatar.as_deref()).unwrap_or("🛡️"),
        "hostFollowers": host.as_ref().and_then(|h| h.followers_count).unwrap_or(0),
        "hostRating": host.as_ref().and_then(|h| if h.host_rating_count.unwrap_or(0) > 0 { h.host_rating_avg } else { None }).or(host_rating),
        "hostReviewCount": host.as_ref().and_then(|h| h.host_rating_count).unwrap_or(0),
        "hostBadge": host.as_ref().and_then(|h| h.host_badge.as_deref()).unwrap_or("New Host"),
        "isFollowingHost": is_following_host,
        "isRecommended": !is_following_host && host.as_ref().and_then(|h| h.recommended).unwrap_or(false),
        "isJoined": is_joined,
        "roomReleased": m.room_released.unwrap_or(false),
        "description": m.description,
        "thumbnailImage": m.thumbnail_image,
        "hasReviewed": has_reviewed,
        "rewardDistribution": reward_distribution,
        "resultScreenshotUrls": result_screenshot_urls,
        "screenshotUploadedAt": m.screenshot_uploaded_at.map(|d| d.to_rfc3339()),
        "streamLink": m.stream_link,
        "customRules": custom_rules,
        "groupId": m.group_id,
    });

    if is_joined && m.room_released.unwrap_or(false) {
        result["roomId"] = json!(m.room_id);
        result["roomPassword"] = json!(m.room_password);
    }

    result
}

#[derive(Deserialize)]
struct MatchesQuery {
    search: Option<String>,
    status: Option<String>,
    game: Option<String>,
    category: Option<String>,
    #[serde(rename = "teamSize")]
    team_size: Option<i32>,
    map: Option<String>,
    paid: Option<String>,
}

async fn list_matches(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Query(q): Query<MatchesQuery>,
) -> Result<Json<Value>> {
    let mut conditions = Vec::new();
    let mut params: Vec<String> = Vec::new();
    let mut param_idx = 1usize;

    if let Some(status) = &q.status {
        if status != "all" {
            conditions.push(format!("status = ${}", param_idx));
            params.push(status.clone());
            param_idx += 1;
        }
    }

    if let Some(game) = &q.game {
        conditions.push(format!("LOWER(game) = LOWER(${})", param_idx));
        params.push(game.clone());
        param_idx += 1;
    } else if !user.game.as_deref().unwrap_or("").is_empty() && user.role == "player" {
        conditions.push(format!("LOWER(game) = LOWER(${})", param_idx));
        params.push(user.game.clone().unwrap_or_default());
        param_idx += 1;
    }

    if let Some(cat) = &q.category {
        conditions.push(format!("LOWER(category) = LOWER(${})", param_idx));
        params.push(cat.clone());
        param_idx += 1;
    }

    if let Some(ts) = q.team_size {
        conditions.push(format!("team_size = ${}", param_idx));
        params.push(ts.to_string());
        param_idx += 1;
    }

    if let Some(map) = &q.map {
        conditions.push(format!("LOWER(map) = LOWER(${})", param_idx));
        params.push(map.clone());
        param_idx += 1;
    }

    if q.paid.as_deref() == Some("free") {
        conditions.push("entry_fee::numeric = 0".to_string());
    } else if q.paid.as_deref() == Some("paid") {
        conditions.push("entry_fee::numeric > 0".to_string());
    }

    if let Some(search) = &q.search {
        let s = format!("%{}%", search);
        conditions.push(format!("(LOWER(code) LIKE LOWER(${}) OR LOWER(game) LIKE LOWER(${}) OR LOWER(mode) LIKE LOWER(${}))", param_idx, param_idx, param_idx));
        params.push(s);
        param_idx += 1;
    }

    // Player visibility filter
    if user.role == "player" {
        let follows = sqlx::query!("SELECT following_id FROM follows WHERE follower_id = $1", user.id)
            .fetch_all(&state.db).await?;
        let reco = sqlx::query!("SELECT id FROM users WHERE role = 'host' AND recommended = true")
            .fetch_all(&state.db).await?;
        let allowed_ids: Vec<i32> = follows.iter().map(|f| f.following_id)
            .chain(reco.iter().map(|r| r.id))
            .collect::<std::collections::HashSet<_>>()
            .into_iter().collect();
        if !allowed_ids.is_empty() {
            let id_list = allowed_ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
            conditions.push(format!("host_id IN ({})", id_list));
        }
        if !user.is_esports_player.unwrap_or(false) {
            conditions.push("is_esports_only = false".to_string());
        }
    }

    let where_clause = if conditions.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", conditions.join(" AND "))
    };

    let base_sql = format!("{} {} ORDER BY created_at ASC", fetch_match_sql(), where_clause);
    let mut query = sqlx::query_as::<_, DbMatch>(&base_sql);
    for p in &params {
        query = query.bind(p);
    }
    let matches = query.fetch_all(&state.db).await?;
    let serialized = futures::future::join_all(
        matches.iter().map(|m| serialize_match(&state, m, Some(user.id)))
    ).await;
    Ok(Json(json!(serialized)))
}

#[derive(Deserialize)]
struct CreateMatchBody {
    game: Option<String>,
    mode: Option<String>,
    #[serde(rename = "teamSize")]
    team_size: Option<serde_json::Value>,
    #[serde(rename = "entryFee")]
    entry_fee: Option<serde_json::Value>,
    slots: Option<serde_json::Value>,
    #[serde(rename = "startTime")]
    start_time: Option<String>,
    #[serde(rename = "showcasePrizePool")]
    showcase_prize_pool: Option<f64>,
    description: Option<String>,
    #[serde(rename = "thumbnailImage")]
    thumbnail_image: Option<String>,
    #[serde(rename = "hostContribution")]
    host_contribution: Option<f64>,
    #[serde(rename = "hostStake")]
    host_stake: Option<f64>,
    #[serde(rename = "minTrustScore")]
    min_trust_score: Option<i32>,
    category: Option<String>,
    map: Option<String>,
    #[serde(rename = "rewardDistribution")]
    reward_distribution: Option<Value>,
    #[serde(rename = "isEsportsOnly")]
    is_esports_only: Option<bool>,
    #[serde(rename = "streamLink")]
    stream_link: Option<String>,
    #[serde(rename = "customRules")]
    custom_rules: Option<Vec<Value>>,
}

async fn create_match(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Json(body): Json<CreateMatchBody>,
) -> Result<Json<Value>> {
    if user.role != "host" && user.role != "admin" {
        return Err(forbidden("Only hosts can create matches"));
    }
    let game = body.game.filter(|s| !s.is_empty()).or(user.game.clone())
        .ok_or_else(|| bad_request("game, mode, and startTime are required"))?;
    let mode = body.mode.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("game, mode, and startTime are required"))?;
    let start_time_str = body.start_time.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("game, mode, and startTime are required"))?;

    let team_size = body.team_size.as_ref().and_then(|v| v.as_i64()).unwrap_or(1) as i32;
    let slots = body.slots.as_ref().and_then(|v| v.as_i64()).unwrap_or(10) as i32;
    let entry_fee = body.entry_fee.as_ref().and_then(|v| v.as_f64()).unwrap_or(0.0);

    if team_size < 1 || team_size > 100 { return Err(bad_request("teamSize must be a positive integer")); }
    if slots < 2 || slots > 10000 { return Err(bad_request("slots must be between 2 and 10000")); }
    if entry_fee < 0.0 { return Err(bad_request("entryFee must be a non-negative number")); }

    let start_time: chrono::DateTime<chrono::Utc> = start_time_str.parse()
        .map_err(|_| bad_request("Invalid startTime"))?;
    if start_time <= chrono::Utc::now() { return Err(bad_request("startTime must be in the future")); }

    let host_contribution = body.host_contribution.unwrap_or(0.0);
    let host_stake = body.host_stake.unwrap_or(host_contribution);
    let min_trust_score = body.min_trust_score.unwrap_or(0);

    if host_stake > 0.0 {
        let balance: f64 = sqlx::query!("SELECT COALESCE(balance, 0)::float8 AS b FROM users WHERE id = $1", user.id)
            .fetch_one(&state.db).await?.b.unwrap_or(0.0);
        if balance < host_stake {
            return Err(bad_request(format!("Insufficient balance. You have {} GC but tried to stake {} GC.", balance.floor(), host_stake)));
        }
    }

    if host_stake > 0.0 {
        sqlx::query!("UPDATE users SET balance = balance - $1 WHERE id = $2", host_stake, user.id)
            .execute(&state.db).await?;
    }

    let code = generate_code();
    let reward_dist_json = body.reward_distribution.as_ref().map(|v| v.to_string());
    let custom_rules_json = body.custom_rules.as_ref().filter(|v| !v.is_empty()).map(|v| serde_json::to_string(v).unwrap_or_default());

    let match_row = sqlx::query!(
        r#"INSERT INTO matches (code, game, mode, team_size, entry_fee, slots, host_id, start_time, status, filled_slots,
            showcase_prize_pool, host_contribution, host_stake, escrow_balance, host_commission_percent, escrow_status,
            min_trust_score, room_released, description, thumbnail_image, category, map, reward_distribution,
            is_esports_only, stream_link, custom_rules)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'upcoming', 0, $9, $10, $11, $12, '10', $13, $14, false,
            $15, $16, $17, $18, $19, $20, $21, $22)
        RETURNING id"#,
        code, game, mode, team_size, entry_fee.to_string(), slots, user.id, start_time,
        body.showcase_prize_pool.unwrap_or(0.0).to_string(),
        host_contribution.to_string(), host_stake.to_string(), host_stake.to_string(),
        if host_stake > 0.0 { "locked" } else { "pending" },
        min_trust_score, false,
        body.description.as_deref(),
        body.thumbnail_image.as_deref(),
        body.category.as_deref(),
        body.map.as_deref(),
        reward_dist_json.as_deref(),
        body.is_esports_only.unwrap_or(false),
        body.stream_link.as_deref(),
        custom_rules_json.as_deref(),
    )
    .fetch_one(&state.db)
    .await?;

    if host_stake > 0.0 {
        let _ = sqlx::query!(
            "INSERT INTO match_escrow_transactions (match_id, user_id, type, amount) VALUES ($1, $2, 'host_stake', $3)",
            match_row.id, user.id, host_stake.to_string()
        ).execute(&state.db).await;
    }

    // Create match group
    if let Ok(group) = sqlx::query!(
        "INSERT INTO groups (name, avatar, type, created_by, max_members, message_retention_days, is_public) VALUES ($1, '🎮', 'match', $2, $3, 3, false) RETURNING id",
        format!("Match {}", code), user.id, slots + 1
    ).fetch_one(&state.db).await {
        let _ = sqlx::query!("INSERT INTO group_members (group_id, user_id) VALUES ($1, $2)", group.id, user.id).execute(&state.db).await;
        let _ = sqlx::query!("UPDATE matches SET group_id = $1 WHERE id = $2", group.id, match_row.id).execute(&state.db).await;
    }

    let m = sqlx::query_as::<_, DbMatch>(&format!("{} WHERE id = $1", fetch_match_sql()))
        .bind(match_row.id).fetch_one(&state.db).await?;
    let serialized = serialize_match(&state, &m, Some(user.id)).await;
    state.emit("match:new", json!({ "id": match_row.id }));

    // Notify followers
    let followers = sqlx::query!("SELECT follower_id FROM follows WHERE following_id = $1", user.id)
        .fetch_all(&state.db).await.unwrap_or_default();
    let host_name = user.name.as_deref().unwrap_or(&format!("@{}", user.handle.as_deref().unwrap_or("")));
    let fee_text = if entry_fee > 0.0 { format!("Entry: {} GC", entry_fee) } else { "Free Entry".into() };
    let msg = format!("🎮 {} ne ek naya match banaya! {} · {} · Prize: {} GC", host_name, game, fee_text, serialized["showcasePrizePool"].as_f64().unwrap_or(0.0).floor());
    for f in followers {
        let state_clone = state.clone();
        let msg_clone = msg.clone();
        let match_id = match_row.id;
        tokio::spawn(async move {
            notify(&state_clone, f.follower_id, "host_match_new", &msg_clone, Some(&format!("/matches/{}", match_id))).await;
        });
    }

    Ok(Json(serialized))
}

async fn get_match(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let m = sqlx::query_as::<_, DbMatch>(&format!("{} WHERE id = $1", fetch_match_sql()))
        .bind(id).fetch_optional(&state.db).await?
        .ok_or_else(|| not_found("Match not found"))?;
    let mut serialized = serialize_match(&state, &m, Some(user.id)).await;
    if m.host_id == user.id || user.role == "admin" {
        serialized["roomId"] = json!(m.room_id);
        serialized["roomPassword"] = json!(m.room_password);
    }
    Ok(Json(serialized))
}

async fn delete_match(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let m = sqlx::query_as::<_, DbMatch>(&format!("{} WHERE id = $1", fetch_match_sql()))
        .bind(id).fetch_optional(&state.db).await?
        .ok_or_else(|| not_found("Match not found"))?;
    if m.host_id != user.id && user.role != "admin" { return Err(forbidden("Unauthorized")); }
    if m.status == "completed" { return Err(bad_request("Cannot delete a completed match. Rewards have already been distributed.")); }

    let participants = sqlx::query!("SELECT id, user_id FROM match_participants WHERE match_id = $1", id)
        .fetch_all(&state.db).await?;
    let fee = m.entry_fee.unwrap_or(0.0) * m.team_size as f64;
    for p in &participants {
        let _ = sqlx::query!("UPDATE users SET balance = balance + $1 WHERE id = $2", fee, p.user_id).execute(&state.db).await;
        if fee > 0.0 {
            let _ = sqlx::query!("INSERT INTO match_escrow_transactions (match_id, user_id, type, amount) VALUES ($1, $2, 'refund', $3)", id, p.user_id, fee.to_string()).execute(&state.db).await;
        }
    }
    let host_stake = m.host_stake.unwrap_or(0.0);
    if host_stake > 0.0 {
        let _ = sqlx::query!("UPDATE users SET balance = balance + $1 WHERE id = $2", host_stake, m.host_id).execute(&state.db).await;
    }
    sqlx::query!("DELETE FROM match_players WHERE match_id = $1", id).execute(&state.db).await?;
    sqlx::query!("DELETE FROM match_participants WHERE match_id = $1", id).execute(&state.db).await?;
    sqlx::query!("DELETE FROM matches WHERE id = $1", id).execute(&state.db).await?;
    state.emit("match:deleted", json!({ "id": id }));
    Ok(Json(json!({ "success": true, "message": "Match deleted and refunds processed" })))
}

#[derive(Deserialize)]
struct JoinMatchBody {
    #[serde(rename = "teamName")]
    team_name: Option<String>,
    players: Option<Vec<Value>>,
    uid: Option<String>,
}

async fn join_match(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
    Json(body): Json<JoinMatchBody>,
) -> Result<Json<Value>> {
    let m = sqlx::query_as::<_, DbMatch>(&format!("{} WHERE id = $1", fetch_match_sql()))
        .bind(id).fetch_optional(&state.db).await?
        .ok_or_else(|| not_found("Match not found"))?;
    if m.status != "upcoming" { return Err(bad_request("Match is not joinable")); }
    if m.min_trust_score.unwrap_or(0) > user.trust_score.unwrap_or(500) {
        return Err(forbidden(format!("This match requires {}+ Trust Score. Your score is {}.", m.min_trust_score.unwrap_or(0), user.trust_score.unwrap_or(500))));
    }
    let already_joined = sqlx::query!("SELECT id FROM match_participants WHERE match_id = $1 AND user_id = $2", id, user.id)
        .fetch_optional(&state.db).await?.is_some();
    if already_joined { return Err(bad_request("Already joined")); }

    if m.team_size > 1 {
        match &body.players {
            None => return Err(bad_request(format!("Provide exactly {} players to join.", m.team_size))),
            Some(players) if players.len() != m.team_size as usize => return Err(bad_request(format!("Provide exactly {} players to join.", m.team_size))),
            Some(players) if players.iter().any(|p| p["ign"].as_str().map(|s| s.is_empty()).unwrap_or(true) || p["uid"].as_str().map(|s| s.is_empty()).unwrap_or(true)) => {
                return Err(bad_request("All players must have an IGN and UID."));
            }
            _ => {}
        }
    }

    let submitted_uids: Vec<String> = if let Some(players) = &body.players {
        players.iter().map(|p| p["uid"].as_str().unwrap_or("").trim().to_string()).collect()
    } else {
        let uid = body.uid.as_deref().unwrap_or(user.game_uid.as_deref().unwrap_or("")).trim().to_string();
        if uid.is_empty() { vec![] } else { vec![uid] }
    };

    let entry_fee = m.entry_fee.unwrap_or(0.0);
    let total_fee = entry_fee * m.team_size as f64;

    // Check duplicate UIDs
    if !submitted_uids.is_empty() {
        let existing_uids = sqlx::query!("SELECT uid FROM match_players WHERE match_id = $1", id)
            .fetch_all(&state.db).await?;
        let taken: std::collections::HashSet<String> = existing_uids.iter().map(|r| r.uid.trim().to_string()).collect();
        for uid in &submitted_uids {
            if taken.contains(uid) {
                return Err(bad_request(format!("UID \"{}\" is already registered in this match.", uid)));
            }
        }
    }

    // Deduct balance and claim slot atomically
    let deduct = sqlx::query!(
        "UPDATE users SET balance = balance - $1 WHERE id = $2 AND balance >= $1 RETURNING balance",
        total_fee, user.id
    ).fetch_optional(&state.db).await?;
    if deduct.is_none() { return Err(bad_request("Insufficient balance")); }

    let slot_res = sqlx::query!(
        "UPDATE matches SET filled_slots = filled_slots + $1, escrow_balance = escrow_balance + $2 WHERE id = $3 AND filled_slots + $1 <= slots RETURNING filled_slots",
        m.team_size, total_fee, id
    ).fetch_optional(&state.db).await?;
    if slot_res.is_none() {
        // Refund
        let _ = sqlx::query!("UPDATE users SET balance = balance + $1 WHERE id = $2", total_fee, user.id).execute(&state.db).await;
        return Err(bad_request("Match is full"));
    }

    let new_filled = slot_res.unwrap().filled_slots;
    let team_number = (new_filled as f64 / m.team_size as f64).ceil() as i32;

    let participant = sqlx::query!(
        "INSERT INTO match_participants (match_id, user_id, team_name, team_number) VALUES ($1, $2, $3, $4) RETURNING id",
        id, user.id, body.team_name.as_deref(), team_number
    ).fetch_one(&state.db).await?;

    let player_list = body.players.as_deref().unwrap_or(&[]);
    if player_list.is_empty() {
        let ign = user.name.as_deref().unwrap_or(user.email.as_str()).to_string();
        let uid = submitted_uids.first().cloned().unwrap_or_else(|| format!("user-{}", user.id));
        let _ = sqlx::query!("INSERT INTO match_players (participant_id, match_id, ign, uid, position) VALUES ($1, $2, $3, $4, 1)", participant.id, id, ign, uid).execute(&state.db).await;
    } else {
        for (i, p) in player_list.iter().enumerate() {
            let ign = p["ign"].as_str().unwrap_or("").to_string();
            let uid = p["uid"].as_str().unwrap_or("").to_string();
            let _ = sqlx::query!("INSERT INTO match_players (participant_id, match_id, ign, uid, position) VALUES ($1, $2, $3, $4, $5)", participant.id, id, ign, uid, i as i32 + 1).execute(&state.db).await;
        }
    }

    let today = today_str();
    if total_fee > 0.0 {
        let _ = sqlx::query!("INSERT INTO match_escrow_transactions (match_id, user_id, type, amount) VALUES ($1, $2, 'entry_fee', $3)", id, user.id, total_fee.to_string()).execute(&state.db).await;
        // Trust score events
        let _ = sqlx::query!("INSERT INTO trust_score_events (user_id, event_type, point_change, reason, match_id) VALUES ($1, 'match_joined', 10, 'Joined a tournament match', $2)", user.id, id).execute(&state.db).await;
        let _ = sqlx::query!("INSERT INTO trust_score_events (user_id, event_type, point_change, reason, match_id) VALUES ($1, 'match_fee_paid', 30, 'Entry fee paid on time', $2)", user.id, id).execute(&state.db).await;
        let paid_count: i32 = sqlx::query!(
            "UPDATE users SET paid_matches_played = paid_matches_played + 1,
                daily_paid_matches = CASE WHEN daily_task_date = $1 THEN daily_paid_matches + 1 ELSE 1 END,
                daily_task_date = $1
            WHERE id = $2 RETURNING paid_matches_played",
            today, user.id
        ).fetch_one(&state.db).await?.paid_matches_played.unwrap_or(0);

        // Daily task completion bonus
        let daily_paid = sqlx::query!("SELECT daily_paid_matches FROM users WHERE id = $1", user.id)
            .fetch_one(&state.db).await?.daily_paid_matches.unwrap_or(0);
        if daily_paid == 3 {
            let _ = sqlx::query!("UPDATE users SET silver_coins = silver_coins + 10 WHERE id = $1", user.id).execute(&state.db).await;
        }

        // Referral completion check at 5 paid matches
        if paid_count == 5 {
            if let Some(referral) = sqlx::query!("SELECT id, referrer_id FROM referrals WHERE referred_id = $1 AND completed = false", user.id)
                .fetch_optional(&state.db).await?
            {
                let _ = sqlx::query!("UPDATE referrals SET completed = true, referrer_rewarded = true WHERE id = $1", referral.id).execute(&state.db).await;
                let _ = sqlx::query!("UPDATE users SET silver_coins = silver_coins + 3 WHERE id = $1", referral.referrer_id).execute(&state.db).await;
                let bonus_until = (chrono::Utc::now() + chrono::Duration::days(5)).format("%Y-%m-%d").to_string();
                let _ = sqlx::query!("UPDATE users SET referral_bonus_until = $1 WHERE id = $2", bonus_until, user.id).execute(&state.db).await;
            }
        }
    } else {
        let free_count = sqlx::query!(
            "UPDATE users SET daily_wins = CASE WHEN daily_task_date = $1 THEN daily_wins + 1 ELSE 1 END, daily_task_date = $1 WHERE id = $2 RETURNING daily_wins",
            today, user.id
        ).fetch_one(&state.db).await?.daily_wins.unwrap_or(0);
        if free_count == 3 {
            let _ = sqlx::query!("UPDATE users SET silver_coins = silver_coins + 10 WHERE id = $1", user.id).execute(&state.db).await;
        }
    }

    // Add to match group
    if let Some(gid) = m.group_id {
        let _ = sqlx::query!("INSERT INTO group_members (group_id, user_id) VALUES ($1, $2) ON CONFLICT DO NOTHING", gid, user.id).execute(&state.db).await;
    }

    state.emit("match:updated", json!({ "id": id }));
    let state_clone = state.clone();
    let host_id = m.host_id;
    let match_code = m.code.clone();
    tokio::spawn(async move {
        notify(&state_clone, host_id, "match_join", &format!("A player joined your match {}! 🎮", match_code), Some(&format!("/matches/{}", id))).await;
    });

    Ok(Json(json!({ "success": true, "message": "Joined successfully! Check the Room tab for credentials.", "groupId": m.group_id })))
}

#[derive(Deserialize)]
struct UpdateRoomBody {
    #[serde(rename = "roomId")]
    room_id: Option<String>,
    #[serde(rename = "roomPassword")]
    room_password: Option<String>,
}

async fn update_room(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
    Json(body): Json<UpdateRoomBody>,
) -> Result<Json<Value>> {
    let m = sqlx::query!("SELECT id, host_id, code FROM matches WHERE id = $1", id)
        .fetch_optional(&state.db).await?
        .ok_or_else(|| not_found("Match not found"))?;
    if m.host_id != user.id && user.role != "admin" { return Err(forbidden("Unauthorized")); }
    sqlx::query!("UPDATE matches SET room_id = $1, room_password = $2, room_released = true WHERE id = $3", body.room_id, body.room_password, id)
        .execute(&state.db).await?;
    let participants = sqlx::query!("SELECT user_id FROM match_participants WHERE match_id = $1", id)
        .fetch_all(&state.db).await?;
    let match_label = m.code.clone();
    let room_id_str = body.room_id.as_deref().unwrap_or("");
    let pass_str = body.room_password.as_deref().map(|p| format!(" | Password: {}", p)).unwrap_or_default();
    let msg = format!("🎮 Room is ready for \"{}\"! Room ID: {}{} — Join now!", match_label, room_id_str, pass_str);
    for p in participants {
        let state_clone = state.clone();
        let msg_clone = msg.clone();
        tokio::spawn(async move {
            notify(&state_clone, p.user_id, "room_ready", &msg_clone, Some(&format!("/matches/{}", id))).await;
        });
    }
    state.emit("match:updated", json!({ "id": id }));
    Ok(Json(json!({ "success": true, "message": "Room credentials updated" })))
}

async fn go_live(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let m = sqlx::query!("SELECT host_id, code FROM matches WHERE id = $1", id)
        .fetch_optional(&state.db).await?
        .ok_or_else(|| not_found("Match not found"))?;
    if m.host_id != user.id && user.role != "admin" { return Err(forbidden("Unauthorized")); }
    sqlx::query!("UPDATE matches SET status = 'live', escrow_status = 'locked' WHERE id = $1", id).execute(&state.db).await?;
    state.emit("match:updated", json!({ "id": id }));
    let participants = sqlx::query!("SELECT user_id FROM match_participants WHERE match_id = $1", id)
        .fetch_all(&state.db).await.unwrap_or_default();
    let msg = format!("Match {} has gone LIVE! 🔴 Get ready to play.", m.code);
    for p in participants {
        let state_clone = state.clone();
        let msg_clone = msg.clone();
        tokio::spawn(async move {
            notify(&state_clone, p.user_id, "match_live", &msg_clone, Some(&format!("/matches/{}", id))).await;
        });
    }
    Ok(Json(json!({ "success": true, "message": "Match is now live" })))
}

#[derive(Deserialize)]
struct ResultEntry {
    #[serde(rename = "participantId")]
    participant_id: i32,
    rank: i32,
    reward: f64,
    kills: Option<i32>,
}

#[derive(Deserialize)]
struct SubmitResultBody {
    results: Option<Vec<ResultEntry>>,
    #[serde(rename = "screenshotUrls")]
    screenshot_urls: Option<Vec<String>>,
}

async fn submit_result(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
    Json(body): Json<SubmitResultBody>,
) -> Result<Json<Value>> {
    let m = sqlx::query_as::<_, DbMatch>(&format!("{} WHERE id = $1", fetch_match_sql()))
        .bind(id).fetch_optional(&state.db).await?
        .ok_or_else(|| not_found("Match not found"))?;
    if m.host_id != user.id && user.role != "admin" { return Err(forbidden("Unauthorized")); }
    if m.status == "completed" { return Err(bad_request("Result already submitted")); }
    let results = body.results.filter(|r| !r.is_empty()).ok_or_else(|| bad_request("Results are required"))?;
    if results.iter().any(|r| r.reward < 0.0) { return Err(bad_request("All reward values must be non-negative numbers")); }

    let entry_fee = m.entry_fee.unwrap_or(0.0);
    let host_stake = m.host_stake.unwrap_or(0.0);
    let escrow_balance = m.escrow_balance.unwrap_or(0.0);
    let entry_fee_pool = m.filled_slots as f64 * entry_fee;
    let host_percent = m.host_commission_percent.unwrap_or(10.0) / 100.0;
    let platform_percent = 0.05;
    let max_winners_pool = (entry_fee_pool - entry_fee_pool * host_percent - entry_fee_pool * platform_percent).max(0.0);
    let host_cut = (entry_fee_pool * host_percent * 100.0).round() / 100.0;
    let platform_cut = (entry_fee_pool * platform_percent * 100.0).round() / 100.0;
    let total_reward: f64 = results.iter().map(|r| r.reward).sum();
    if total_reward > max_winners_pool + 0.01 {
        return Err(bad_request(format!("Total rewards ({} GC) exceed the winners pool ({:.2} GC)", total_reward, max_winners_pool)));
    }

    let today = today_str();
    let total_players = m.filled_slots.max(results.len() as i32);

    for r in &results {
        sqlx::query!(
            "UPDATE match_participants SET rank = $1, reward = $2, kills = $3 WHERE id = $4",
            r.rank, r.reward.to_string(), r.kills, r.participant_id
        ).execute(&state.db).await?;

        if r.reward > 0.0 {
            let win_res = sqlx::query!(
                "UPDATE users SET balance = balance + $1, tournament_wins = tournament_wins + 1,
                    daily_tournament_wins = CASE WHEN daily_task_date = $2 THEN daily_tournament_wins + 1 ELSE 1 END,
                    daily_task_date = $2
                WHERE id = (SELECT user_id FROM match_participants WHERE id = $3)
                RETURNING id, daily_tournament_wins",
                r.reward, today, r.participant_id
            ).fetch_optional(&state.db).await?;
            if let Some(w) = win_res {
                let _ = sqlx::query!("INSERT INTO match_escrow_transactions (match_id, user_id, type, amount) VALUES ($1, $2, 'prize_payout', $3)", id, w.id, r.reward.to_string()).execute(&state.db).await;
                if w.daily_tournament_wins.unwrap_or(0) == 5 {
                    let _ = sqlx::query!("UPDATE users SET silver_coins = silver_coins + 10 WHERE id = $1", w.id).execute(&state.db).await;
                }
            }
        }

        // ELO update
        let participant = sqlx::query!("SELECT user_id FROM match_participants WHERE id = $1", r.participant_id)
            .fetch_optional(&state.db).await?;
        if let Some(p) = participant {
            let delta = calc_elo_change(r.rank, total_players);
            let _ = sqlx::query!(
                "UPDATE users SET elo = GREATEST(0, elo + $1), elo_tier = CASE WHEN GREATEST(0, elo + $1) >= 2600 THEN 'Pro' WHEN GREATEST(0, elo + $1) >= 2200 THEN 'Diamond' WHEN GREATEST(0, elo + $1) >= 1800 THEN 'Platinum' WHEN GREATEST(0, elo + $1) >= 1400 THEN 'Gold' WHEN GREATEST(0, elo + $1) >= 1000 THEN 'Silver' ELSE 'Bronze' END WHERE id = $2",
                delta, p.user_id
            ).execute(&state.db).await;
        }
    }

    // Trust score for all participants
    let participants = sqlx::query!("SELECT user_id FROM match_participants WHERE match_id = $1", id)
        .fetch_all(&state.db).await?;
    for p in &participants {
        let ts: i32 = sqlx::query!("SELECT COALESCE(trust_score, 500) AS ts FROM users WHERE id = $1", p.user_id)
            .fetch_one(&state.db).await?.ts.unwrap_or(500);
        let new_ts = (ts + 50).min(1000);
        let tier = get_trust_tier(new_ts);
        let _ = sqlx::query!("UPDATE users SET trust_score = $1, trust_tier = $2 WHERE id = $3", new_ts, tier, p.user_id).execute(&state.db).await;
        let _ = sqlx::query!("INSERT INTO trust_score_events (user_id, event_type, point_change, reason, match_id) VALUES ($1, 'match_completed', 50, 'Completed match without dispute', $2)", p.user_id, id).execute(&state.db).await;
    }

    if host_cut > 0.0 {
        let _ = sqlx::query!("UPDATE users SET balance = balance + $1 WHERE id = $2", host_cut, m.host_id).execute(&state.db).await;
        let _ = sqlx::query!("INSERT INTO host_earnings (host_id, match_id, match_code, amount) VALUES ($1, $2, $3, $4)", m.host_id, id, m.code, host_cut.to_string()).execute(&state.db).await;
        let _ = sqlx::query!("INSERT INTO match_escrow_transactions (match_id, user_id, type, amount) VALUES ($1, $2, 'host_commission', $3)", id, m.host_id, host_cut.to_string()).execute(&state.db).await;
    }

    if platform_cut > 0.0 {
        let _ = sqlx::query!("INSERT INTO platform_earnings (host_id, match_id, match_code, amount) VALUES ($1, $2, $3, $4)", m.host_id, id, m.code, platform_cut.to_string()).execute(&state.db).await;
    }

    if host_stake > 0.0 {
        let _ = sqlx::query!("UPDATE users SET balance = balance + $1 WHERE id = $2", host_stake, m.host_id).execute(&state.db).await;
    }

    let screenshot_urls_json = serde_json::to_string(&body.screenshot_urls.as_deref().unwrap_or(&[])).unwrap_or_default();
    sqlx::query!(
        "UPDATE matches SET status = 'completed', result_screenshot_urls = $1, escrow_balance = '0', escrow_status = 'distributed', prize_distributed_at = NOW() WHERE id = $2",
        screenshot_urls_json, id
    ).execute(&state.db).await?;

    let state_clone = state.clone();
    tokio::spawn(async move {
        let participants = sqlx::query!("SELECT user_id, reward FROM match_participants WHERE match_id = $1", id)
            .fetch_all(&state_clone.db).await.unwrap_or_default();
        for p in participants {
            let reward: f64 = p.reward.as_deref().and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let msg = if reward > 0.0 {
                format!("Match {} results are in! You won {} GC 🏆", id, reward)
            } else {
                format!("Match {} results are in. Better luck next time! 💪", id)
            };
            notify(&state_clone, p.user_id, "match_result", &msg, Some(&format!("/matches/{}", id))).await;
        }
    });

    Ok(Json(json!({ "success": true, "message": "Result submitted and rewards distributed!" })))
}

async fn list_players(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let m = sqlx::query!("SELECT host_id FROM matches WHERE id = $1", id)
        .fetch_optional(&state.db).await?.ok_or_else(|| not_found("Match not found"))?;
    let can_see_full = user.role == "admin" || user.id == m.host_id;
    let participants = sqlx::query!("SELECT id, user_id, team_name, team_number, rank, reward, kills FROM match_participants WHERE match_id = $1 ORDER BY team_number", id)
        .fetch_all(&state.db).await?;
    let mut result = Vec::new();
    for p in &participants {
        let players = sqlx::query!("SELECT ign, uid, position FROM match_players WHERE participant_id = $1 ORDER BY position", p.id)
            .fetch_all(&state.db).await?;
        let user_info = sqlx::query!("SELECT trust_score, trust_tier, name, avatar, handle FROM users WHERE id = $1", p.user_id)
            .fetch_optional(&state.db).await?;
        result.push(json!({
            "id": p.id,
            "userId": p.user_id,
            "teamName": p.team_name,
            "teamNumber": p.team_number,
            "rank": p.rank,
            "reward": p.reward.as_deref().and_then(|s| s.parse::<f64>().ok()),
            "trustScore": user_info.as_ref().and_then(|u| u.trust_score).unwrap_or(500),
            "trustTier": user_info.as_ref().and_then(|u| u.trust_tier.as_deref()).unwrap_or("Trusted"),
            "userName": user_info.as_ref().and_then(|u| u.name.as_deref()),
            "userAvatar": user_info.as_ref().and_then(|u| u.avatar.as_deref()),
            "userHandle": if can_see_full { user_info.as_ref().and_then(|u| u.handle.as_deref()) } else { None },
            "kills": p.kills,
            "players": players.iter().map(|pl| json!({
                "ign": pl.ign,
                "uid": if can_see_full { pl.uid.clone() } else { pl.uid.as_deref().map(|u| format!("{}{}",  "•".repeat(u.len().saturating_sub(4)), &u[u.len().saturating_sub(4)..])) },
                "position": pl.position,
            })).collect::<Vec<_>>(),
        }));
    }
    Ok(Json(json!(result)))
}

#[derive(Deserialize)]
struct LeaderboardEntry {
    #[serde(rename = "participantId")]
    participant_id: i32,
    kills: Option<i32>,
    rank: Option<i32>,
}

#[derive(Deserialize)]
struct UpdateLeaderboardBody {
    entries: Option<Vec<LeaderboardEntry>>,
}

async fn update_leaderboard(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
    Json(body): Json<UpdateLeaderboardBody>,
) -> Result<Json<Value>> {
    let entries = body.entries.filter(|e| !e.is_empty()).ok_or_else(|| bad_request("entries array is required"))?;
    let m = sqlx::query!("SELECT host_id FROM matches WHERE id = $1", id)
        .fetch_optional(&state.db).await?.ok_or_else(|| not_found("Match not found"))?;
    if user.id != m.host_id && user.role != "admin" { return Err(forbidden("Only the host can update the leaderboard")); }
    for e in &entries {
        let _ = sqlx::query!("UPDATE match_participants SET kills = $1, rank = $2 WHERE id = $3 AND match_id = $4", e.kills, e.rank, e.participant_id, id)
            .execute(&state.db).await;
    }
    state.emit("match:leaderboard", json!({ "matchId": id }));
    Ok(Json(json!({ "success": true })))
}

async fn kick_participant(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path((match_id, pid)): Path<(i32, i32)>,
) -> Result<Json<Value>> {
    let m = sqlx::query_as::<_, DbMatch>(&format!("{} WHERE id = $1", fetch_match_sql()))
        .bind(match_id).fetch_optional(&state.db).await?
        .ok_or_else(|| not_found("Match not found"))?;
    if user.id != m.host_id && user.role != "admin" { return Err(forbidden("Only the host can remove players")); }
    if m.status == "completed" { return Err(bad_request("Cannot kick players from a completed match")); }
    let p = sqlx::query!("SELECT user_id FROM match_participants WHERE id = $1 AND match_id = $2", pid, match_id)
        .fetch_optional(&state.db).await?.ok_or_else(|| not_found("Participant not found"))?;
    let refund = m.entry_fee.unwrap_or(0.0) * m.team_size as f64;
    if refund > 0.0 {
        let _ = sqlx::query!("UPDATE users SET balance = balance + $1 WHERE id = $2", refund, p.user_id).execute(&state.db).await;
        let _ = sqlx::query!("INSERT INTO match_escrow_transactions (match_id, user_id, type, amount) VALUES ($1, $2, 'refund', $3)", match_id, p.user_id, refund.to_string()).execute(&state.db).await;
    }
    sqlx::query!("DELETE FROM match_players WHERE participant_id = $1", pid).execute(&state.db).await?;
    sqlx::query!("DELETE FROM match_participants WHERE id = $1", pid).execute(&state.db).await?;
    let _ = sqlx::query!("UPDATE matches SET filled_slots = GREATEST(0, filled_slots - $1), escrow_balance = GREATEST(0, escrow_balance - $2) WHERE id = $3", m.team_size, refund, match_id).execute(&state.db).await;
    state.emit("match:updated", json!({ "id": match_id }));
    Ok(Json(json!({ "success": true, "message": "Player kicked and entry fee refunded" })))
}

async fn player_matches(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(uid): Path<i32>,
) -> Result<Json<Value>> {
    let participations = sqlx::query!("SELECT match_id FROM match_participants WHERE user_id = $1", uid)
        .fetch_all(&state.db).await?;
    let mut result = Vec::new();
    for p in &participations {
        if let Ok(Some(m)) = sqlx::query_as::<_, DbMatch>(&format!("{} WHERE id = $1", fetch_match_sql()))
            .bind(p.match_id).fetch_optional(&state.db).await
        {
            result.push(serialize_match(&state, &m, Some(user.id)).await);
        }
    }
    Ok(Json(json!(result)))
}

async fn my_matches(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>> {
    if user.role == "host" || user.role == "admin" {
        let hosted = sqlx::query_as::<_, DbMatch>(&format!("{} WHERE host_id = $1", fetch_match_sql()))
            .bind(user.id).fetch_all(&state.db).await?;
        let serialized = futures::future::join_all(hosted.iter().map(|m| serialize_match(&state, m, Some(user.id)))).await;
        let participated: Vec<&Value> = serialized.iter().filter(|m| m["status"].as_str() != Some("completed")).collect();
        let history: Vec<&Value> = serialized.iter().filter(|m| m["status"].as_str() == Some("completed")).collect();
        return Ok(Json(json!({ "participated": participated, "history": history })));
    }
    let participations = sqlx::query!("SELECT match_id FROM match_participants WHERE user_id = $1", user.id)
        .fetch_all(&state.db).await?;
    let mut all_matches = Vec::new();
    for p in &participations {
        if let Ok(Some(m)) = sqlx::query_as::<_, DbMatch>(&format!("{} WHERE id = $1", fetch_match_sql()))
            .bind(p.match_id).fetch_optional(&state.db).await
        {
            all_matches.push(serialize_match(&state, &m, Some(user.id)).await);
        }
    }
    let participated: Vec<&Value> = all_matches.iter().filter(|m| m["status"].as_str() != Some("completed")).collect();
    let history: Vec<&Value> = all_matches.iter().filter(|m| m["status"].as_str() == Some("completed")).collect();
    Ok(Json(json!({ "participated": participated, "history": history })))
}

#[derive(Deserialize)]
struct ReviewBody {
    rating: Option<i32>,
    #[serde(rename = "overallRating")]
    overall_rating: Option<i32>,
    comment: Option<String>,
    #[serde(rename = "prizeOnTime")]
    prize_on_time: Option<bool>,
    #[serde(rename = "roomCodeOnTime")]
    room_code_on_time: Option<bool>,
}

async fn review_match(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
    Json(body): Json<ReviewBody>,
) -> Result<Json<Value>> {
    if user.role != "player" { return Err(forbidden("Only players can review hosts")); }
    let m = sqlx::query!("SELECT host_id, status FROM matches WHERE id = $1", id)
        .fetch_optional(&state.db).await?.ok_or_else(|| not_found("Match not found"))?;
    if m.status.as_deref() != Some("completed") { return Err(bad_request("Can only review completed matches")); }
    let participated = sqlx::query!("SELECT id FROM match_participants WHERE match_id = $1 AND user_id = $2", id, user.id)
        .fetch_optional(&state.db).await?.is_some();
    if !participated { return Err(forbidden("You did not participate in this match")); }
    let already_reviewed = sqlx::query!("SELECT id FROM host_ratings WHERE match_id = $1 AND rater_id = $2", id, user.id)
        .fetch_optional(&state.db).await?.is_some();
    if already_reviewed { return Err(bad_request("You have already reviewed this match")); }
    let rating = body.overall_rating.or(body.rating).unwrap_or(0);
    if rating < 1 || rating > 5 { return Err(bad_request("Rating must be between 1 and 5")); }
    let _ = sqlx::query!("INSERT INTO host_ratings (match_id, rater_id, host_id, prize_on_time, room_code_on_time, overall_rating) VALUES ($1, $2, $3, $4, $5, $6)", id, user.id, m.host_id, body.prize_on_time.unwrap_or(true), body.room_code_on_time.unwrap_or(true), rating)
        .execute(&state.db).await;
    let _ = sqlx::query!("INSERT INTO host_reviews (match_id, reviewer_id, host_id, rating, comment) VALUES ($1, $2, $3, $4, $5)", id, user.id, m.host_id, rating, body.comment.as_deref().map(|s| s.trim()))
        .execute(&state.db).await;
    // Recompute host rating
    let ratings = sqlx::query!("SELECT overall_rating FROM host_ratings WHERE host_id = $1", m.host_id)
        .fetch_all(&state.db).await?;
    let avg = if ratings.is_empty() { 0.0 } else { ratings.iter().map(|r| r.overall_rating as f64).sum::<f64>() / ratings.len() as f64 };
    let hosted_count = sqlx::query!("SELECT COUNT(*) as cnt FROM matches WHERE host_id = $1 AND status = 'completed'", m.host_id)
        .fetch_one(&state.db).await?.cnt.unwrap_or(0) as i32;
    let host_badge = crate::models::get_host_badge(hosted_count, avg);
    let _ = sqlx::query!("UPDATE users SET host_rating_avg = $1, host_rating_count = $2, host_badge = $3 WHERE id = $4", avg.to_string(), ratings.len() as i32, host_badge, m.host_id)
        .execute(&state.db).await;
    Ok(Json(json!({ "success": true })))
}

async fn get_bracket(
    State(state): State<Arc<AppState>>,
    _auth: AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let bracket = sqlx::query!("SELECT match_id, bracket_data FROM tournament_brackets WHERE match_id = $1", id)
        .fetch_optional(&state.db).await?.ok_or_else(|| not_found("No bracket found"))?;
    let bracket_data: Value = bracket.bracket_data.as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or(json!([]));
    Ok(Json(json!({ "matchId": bracket.match_id, "bracketData": bracket_data })))
}

#[derive(Deserialize)]
struct BracketBody {}

async fn create_bracket(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
    Json(_body): Json<BracketBody>,
) -> Result<Json<Value>> {
    let m = sqlx::query!("SELECT host_id, is_esports_only FROM matches WHERE id = $1", id)
        .fetch_optional(&state.db).await?.ok_or_else(|| not_found("Match not found"))?;
    if m.host_id != user.id && user.role != "admin" { return Err(forbidden("Not authorized")); }
    if !m.is_esports_only.unwrap_or(false) { return Err(bad_request("Brackets are only for esports matches")); }
    let existing = sqlx::query!("SELECT id FROM tournament_brackets WHERE match_id = $1", id)
        .fetch_optional(&state.db).await?;
    if existing.is_some() { return Err(bad_request("Bracket already exists")); }
    let teams = sqlx::query!("SELECT id, team_name, team_number FROM match_participants WHERE match_id = $1 ORDER BY team_number", id)
        .fetch_all(&state.db).await?;
    if teams.len() < 2 { return Err(bad_request("Need at least 2 teams to create a bracket")); }
    let team_names: Vec<String> = teams.iter().map(|t| t.team_name.clone().unwrap_or_else(|| format!("Team {}", t.team_number.unwrap_or(0)))).collect();
    let n = team_names.len();
    let mut slots = 1usize;
    while slots < n { slots *= 2; }
    let total_rounds = (slots as f64).log2() as usize;
    let round_names = ["Round of 16", "Quarter-Final", "Semi-Final", "Final"];
    let mut rounds = Vec::new();
    for r in 0..total_rounds {
        let match_count = slots / (2usize.pow((r + 1) as u32));
        let name = round_names.get(round_names.len().saturating_sub(total_rounds - r)).copied().unwrap_or("Round");
        let matches: Vec<Value> = (0..match_count).map(|i| json!({
            "id": format!("r{}m{}", r + 1, i + 1),
            "team1": if r == 0 { team_names.get(i * 2).cloned() } else { None::<String> },
            "team2": if r == 0 { team_names.get(i * 2 + 1).cloned() } else { None::<String> },
            "winner": null,
        })).collect();
        rounds.push(json!({ "name": name, "roundNumber": r + 1, "matches": matches }));
    }
    let bracket_json = serde_json::to_string(&rounds).unwrap_or_default();
    sqlx::query!("INSERT INTO tournament_brackets (match_id, bracket_data) VALUES ($1, $2)", id, bracket_json)
        .execute(&state.db).await?;
    Ok(Json(json!({ "matchId": id, "bracketData": rounds })))
}
