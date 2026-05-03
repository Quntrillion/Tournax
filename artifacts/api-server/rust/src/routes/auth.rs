use crate::auth_middleware::AuthUser;
use crate::email::send_otp_email;
use crate::error::{bad_request, not_found, unauthorized, AppError, Result};
use crate::models::{fetch_user_sql, get_trust_tier, today_str, yesterday_str, DbUser};
use crate::state::{AppState, OtpEntry};
use axum::{
    extract::{Query, State},
    response::Redirect,
    routing::{get, patch, post},
    Json, Router,
};
use bcrypt::{hash, verify, DEFAULT_COST};
use chrono::Utc;
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Serialize, Deserialize)]
struct Claims {
    #[serde(rename = "userId")]
    user_id: i32,
    exp: usize,
}

#[derive(Serialize, Deserialize)]
struct ResetClaims {
    email: String,
    purpose: String,
    exp: usize,
}

pub fn generate_token(user_id: i32, secret: &str) -> String {
    let exp = (Utc::now() + chrono::Duration::days(30)).timestamp() as usize;
    let claims = Claims { user_id, exp };
    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .unwrap_or_default()
}

fn generate_reset_token(email: &str, secret: &str) -> String {
    let exp = (Utc::now() + chrono::Duration::minutes(15)).timestamp() as usize;
    let claims = ResetClaims { email: email.to_lowercase(), purpose: "reset".into(), exp };
    encode(&Header::default(), &claims, &EncodingKey::from_secret(secret.as_bytes()))
        .unwrap_or_default()
}

fn verify_reset_token(token: &str, secret: &str) -> Option<ResetClaims> {
    let mut v = Validation::new(Algorithm::HS256);
    v.validate_exp = true;
    decode::<ResetClaims>(token, &DecodingKey::from_secret(secret.as_bytes()), &v)
        .ok()
        .map(|d| d.claims)
}

fn generate_otp() -> String {
    rand::thread_rng().gen_range(100000u32..1000000u32).to_string()
}

fn otp_key(email: &str, otp_type: &str) -> String {
    format!("{}:{}", otp_type, email.to_lowercase())
}

async fn fetch_user(db: &sqlx::PgPool, user_id: i32) -> Result<DbUser> {
    let sql = format!("{} WHERE id = $1", fetch_user_sql());
    sqlx::query_as::<_, DbUser>(&sql)
        .bind(user_id)
        .fetch_optional(db)
        .await
        .map_err(AppError::Sqlx)?
        .ok_or_else(|| not_found("User not found"))
}

async fn fetch_user_by_email(db: &sqlx::PgPool, email: &str) -> Result<Option<DbUser>> {
    let sql = format!("{} WHERE LOWER(email) = LOWER($1)", fetch_user_sql());
    Ok(sqlx::query_as::<_, DbUser>(&sql)
        .bind(email)
        .fetch_optional(db)
        .await
        .map_err(AppError::Sqlx)?)
}

/// Returns (item_id, category, reward_name, reward_emoji, bonus_coins) for the milestone, or None
fn streak_milestone_reward(streak: i32) -> Option<(&'static str, &'static str, &'static str, &'static str, i32)> {
    match streak {
        3  => Some(("badge-warrior",      "badge",            "Warrior Badge",       "⚔️", 30)),
        7  => Some(("frame-fire",          "frame",            "Fire Ring Frame",     "🔥", 50)),
        15 => Some(("banner-rainfall",     "banner_animation", "Rain Banner Effect",  "🌧️", 75)),
        30 => Some(("frame-neon",          "frame",            "Neon Ring Frame",     "⚡", 100)),
        45 => Some(("banner-firestorm",    "banner_animation", "Firestorm Banner",    "🔥", 150)),
        60 => Some(("frame-legend",        "frame",            "Legend Aura Frame",   "👑", 250)),
        _  => None,
    }
}

async fn gift_streak_reward_if_needed(db: &sqlx::PgPool, user_id: i32, streak: i32) {
    if let Some((item_id, category, _, _, bonus_coins)) = streak_milestone_reward(streak) {
        let _ = sqlx::query!(
            "INSERT INTO user_cosmetics (user_id, item_id, category) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
            user_id, item_id, category
        )
        .execute(db)
        .await;
        // Gift bonus coins at milestone
        let _ = sqlx::query!(
            "UPDATE users SET silver_coins = silver_coins + $1 WHERE id = $2",
            bonus_coins, user_id
        )
        .execute(db)
        .await;
        // Extra milestone at day 60: also gift badge-legend
        if streak == 60 {
            let _ = sqlx::query!(
                "INSERT INTO user_cosmetics (user_id, item_id, category) VALUES ($1, 'badge-legend', 'badge') ON CONFLICT DO NOTHING",
                user_id
            )
            .execute(db)
            .await;
        }
    }
}

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/auth/send-register-otp", post(send_register_otp))
        .route("/auth/verify-register", post(verify_register))
        .route("/auth/forgot-password", post(forgot_password))
        .route("/auth/verify-reset-otp", post(verify_reset_otp))
        .route("/auth/reset-password", post(reset_password))
        .route("/auth/login", post(login))
        .route("/auth/me", get(me).patch(update_me))
        .route("/auth/logout", post(logout))
        .route("/auth/daily-checkin", post(daily_checkin))
        .route("/auth/daily-tasks", get(daily_tasks))
        .route("/auth/setup-profile", post(setup_profile))
        .route("/auth/google", get(google_auth))
        .route("/auth/google/callback", get(google_callback))
}

// ─── send-register-otp ───────────────────────────────────────────────────────

#[derive(Deserialize)]
struct SendRegisterOtpBody {
    email: Option<String>,
    password: Option<String>,
    #[serde(rename = "referralCode")]
    referral_code: Option<String>,
}

async fn send_register_otp(
    State(state): State<Arc<AppState>>,
    Json(body): Json<SendRegisterOtpBody>,
) -> Result<Json<Value>> {
    let email = body.email.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Email and password required"))?;
    let password = body.password.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Email and password required"))?;
    if password.len() < 6 {
        return Err(bad_request("Password must be at least 6 characters"));
    }
    let existing = sqlx::query!("SELECT id FROM users WHERE LOWER(email) = LOWER($1)", email)
        .fetch_optional(&state.db)
        .await?;
    if existing.is_some() {
        return Err(bad_request("Email already registered"));
    }
    if let Some(rc) = body.referral_code.as_deref().filter(|s| !s.trim().is_empty()) {
        let found = sqlx::query!("SELECT id FROM users WHERE LOWER(referral_code) = LOWER($1)", rc.trim())
            .fetch_optional(&state.db)
            .await?;
        if found.is_none() {
            return Err(bad_request("Invalid referral code"));
        }
    }
    let otp = generate_otp();
    let password_hash = hash(&password, DEFAULT_COST).map_err(|e| AppError::Internal(anyhow::anyhow!(e)))?;
    let key = otp_key(&email, "register");
    let expiry = Utc::now().timestamp_millis() + 10 * 60 * 1000;
    state.otp_store.insert(key.clone(), OtpEntry {
        otp: otp.clone(),
        expiry,
        attempts: 0,
        otp_type: "register".into(),
        pending_email: Some(email.to_lowercase()),
        pending_password_hash: Some(password_hash),
        pending_referral_code: body.referral_code.as_deref().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
    });
    if let (Some(user), Some(pass)) = (&state.gmail_user, &state.gmail_pass) {
        if let Err(e) = send_otp_email(user, pass, &email, &otp, "register").await {
            state.otp_store.remove(&key);
            tracing::warn!("Failed to send OTP email: {}", e);
            return Err(bad_request("Failed to send OTP email. Please try again."));
        }
    } else {
        tracing::info!("OTP for {} (register): {}", email, otp);
    }
    Ok(Json(json!({ "success": true, "message": "OTP sent to your email" })))
}

// ─── verify-register ─────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct VerifyRegisterBody {
    email: Option<String>,
    otp: Option<String>,
}

async fn verify_register(
    State(state): State<Arc<AppState>>,
    Json(body): Json<VerifyRegisterBody>,
) -> Result<Json<Value>> {
    let email = body.email.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Email and OTP required"))?;
    let otp = body.otp.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Email and OTP required"))?;
    let key = otp_key(&email, "register");
    let now = Utc::now().timestamp_millis();

    let entry = state.otp_store.get(&key).ok_or_else(|| bad_request("OTP not found or expired. Please request a new one."))?;
    if now > entry.expiry {
        drop(entry);
        state.otp_store.remove(&key);
        return Err(bad_request("OTP expired. Please request a new one."));
    }
    if entry.attempts >= 3 {
        drop(entry);
        state.otp_store.remove(&key);
        return Err(bad_request("Too many incorrect attempts. Please request a new OTP."));
    }
    if entry.otp != otp.trim() {
        let remaining = {
            let mut e = state.otp_store.get_mut(&key).unwrap();
            e.attempts += 1;
            3 - e.attempts
        };
        if remaining == 0 {
            state.otp_store.remove(&key);
            return Err(bad_request("Incorrect OTP. OTP has been invalidated after 3 failed attempts."));
        }
        return Err(bad_request(format!("Incorrect OTP. {} attempt{} remaining.", remaining, if remaining == 1 { "" } else { "s" })));
    }
    let pending_email = entry.pending_email.clone().ok_or_else(|| bad_request("Invalid session. Please try again."))?;
    let pending_hash = entry.pending_password_hash.clone().ok_or_else(|| bad_request("Invalid session."))?;
    let pending_referral = entry.pending_referral_code.clone();
    drop(entry);
    state.otp_store.remove(&key);

    let existing = sqlx::query!("SELECT id FROM users WHERE LOWER(email) = LOWER($1)", pending_email)
        .fetch_optional(&state.db)
        .await?;
    if existing.is_some() {
        return Err(bad_request("Email already registered"));
    }

    let mut referrer_id: Option<i32> = None;
    if let Some(rc) = &pending_referral {
        if let Some(r) = sqlx::query!("SELECT id FROM users WHERE LOWER(referral_code) = LOWER($1)", rc.as_str())
            .fetch_optional(&state.db)
            .await?
        {
            referrer_id = Some(r.id);
        }
    }

    let new_user = sqlx::query!(
        "INSERT INTO users (email, password, role, status, profile_setup, balance) VALUES ($1, $2, 'player', 'active', false, 0) RETURNING id",
        pending_email, pending_hash
    )
    .fetch_one(&state.db)
    .await?;

    let referral_code = format!("Tx-user{:0>3}", new_user.id);
    sqlx::query!("UPDATE users SET referral_code = $1 WHERE id = $2", referral_code, new_user.id)
        .execute(&state.db)
        .await?;

    if let Some(ref_id) = referrer_id {
        if ref_id != new_user.id {
            let _ = sqlx::query!("INSERT INTO referrals (referrer_id, referred_id) VALUES ($1, $2)", ref_id, new_user.id)
                .execute(&state.db)
                .await;
            let today = today_str();
            let _ = sqlx::query!(
                "UPDATE users SET daily_task_date = $1, daily_invite_shared = 1, silver_coins = silver_coins + 10 WHERE id = $2",
                today, ref_id
            )
            .execute(&state.db)
            .await;
        }
    }

    let user = fetch_user(&state.db, new_user.id).await?;
    let token = generate_token(user.id, &state.jwt_secret);
    Ok(Json(json!({ "user": user.serialize(), "token": token })))
}

// ─── forgot-password ──────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct ForgotPasswordBody {
    email: Option<String>,
}

async fn forgot_password(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ForgotPasswordBody>,
) -> Result<Json<Value>> {
    let email = body.email.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Email required"))?;
    let user = sqlx::query!("SELECT id FROM users WHERE LOWER(email) = LOWER($1)", email)
        .fetch_optional(&state.db)
        .await?;
    if user.is_none() {
        return Ok(Json(json!({ "success": true, "message": "If that email exists, an OTP has been sent" })));
    }
    let otp = generate_otp();
    let key = otp_key(&email, "reset");
    let expiry = Utc::now().timestamp_millis() + 10 * 60 * 1000;
    state.otp_store.insert(key.clone(), OtpEntry {
        otp: otp.clone(), expiry, attempts: 0, otp_type: "reset".into(),
        pending_email: None, pending_password_hash: None, pending_referral_code: None,
    });
    if let (Some(gu), Some(gp)) = (&state.gmail_user, &state.gmail_pass) {
        if let Err(e) = send_otp_email(gu, gp, &email, &otp, "reset").await {
            state.otp_store.remove(&key);
            tracing::warn!("Failed to send reset OTP: {}", e);
            return Err(bad_request("Failed to send OTP email. Please try again."));
        }
    } else {
        tracing::info!("Reset OTP for {}: {}", email, otp);
    }
    Ok(Json(json!({ "success": true, "message": "OTP sent to your email" })))
}

// ─── verify-reset-otp ────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct VerifyResetOtpBody {
    email: Option<String>,
    otp: Option<String>,
}

async fn verify_reset_otp(
    State(state): State<Arc<AppState>>,
    Json(body): Json<VerifyResetOtpBody>,
) -> Result<Json<Value>> {
    let email = body.email.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Email and OTP required"))?;
    let otp = body.otp.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Email and OTP required"))?;
    let key = otp_key(&email, "reset");
    let now = Utc::now().timestamp_millis();

    let entry = state.otp_store.get(&key).ok_or_else(|| bad_request("OTP not found or expired. Please request a new one."))?;
    if now > entry.expiry {
        drop(entry); state.otp_store.remove(&key);
        return Err(bad_request("OTP expired. Please request a new one."));
    }
    if entry.attempts >= 3 {
        drop(entry); state.otp_store.remove(&key);
        return Err(bad_request("Too many incorrect attempts. Please request a new OTP."));
    }
    if entry.otp != otp.trim() {
        let remaining = { let mut e = state.otp_store.get_mut(&key).unwrap(); e.attempts += 1; 3 - e.attempts };
        if remaining == 0 { state.otp_store.remove(&key); return Err(bad_request("Incorrect OTP. OTP has been invalidated after 3 failed attempts.")); }
        return Err(bad_request(format!("Incorrect OTP. {} attempt{} remaining.", remaining, if remaining == 1 { "" } else { "s" })));
    }
    drop(entry);
    state.otp_store.remove(&key);
    let reset_token = generate_reset_token(&email, &state.jwt_secret);
    Ok(Json(json!({ "success": true, "resetToken": reset_token })))
}

// ─── reset-password ──────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct ResetPasswordBody {
    #[serde(rename = "resetToken")]
    reset_token: Option<String>,
    #[serde(rename = "newPassword")]
    new_password: Option<String>,
}

async fn reset_password(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ResetPasswordBody>,
) -> Result<Json<Value>> {
    let token = body.reset_token.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Reset token and new password required"))?;
    let new_pass = body.new_password.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Reset token and new password required"))?;
    if new_pass.len() < 6 { return Err(bad_request("Password must be at least 6 characters")); }
    let claims = verify_reset_token(&token, &state.jwt_secret)
        .filter(|c| c.purpose == "reset")
        .ok_or_else(|| bad_request("Invalid or expired reset token. Please start over."))?;
    let user = fetch_user_by_email(&state.db, &claims.email).await?
        .ok_or_else(|| not_found("User not found"))?;
    let hash = hash(&new_pass, DEFAULT_COST).map_err(|e| AppError::Internal(anyhow::anyhow!(e)))?;
    sqlx::query!("UPDATE users SET password = $1 WHERE id = $2", hash, user.id)
        .execute(&state.db)
        .await?;
    let updated = fetch_user(&state.db, user.id).await?;
    let token = generate_token(updated.id, &state.jwt_secret);
    Ok(Json(json!({ "user": updated.serialize(), "token": token })))
}

// ─── login ───────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct LoginBody {
    email: Option<String>,
    password: Option<String>,
}

async fn login(
    State(state): State<Arc<AppState>>,
    Json(body): Json<LoginBody>,
) -> Result<Json<Value>> {
    let email = body.email.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Email and password required"))?;
    let password = body.password.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Email and password required"))?;
    let user = fetch_user_by_email(&state.db, &email).await?
        .ok_or_else(|| unauthorized("Invalid email or password"))?;
    let pw_hash = user.password.as_deref().ok_or_else(|| unauthorized("This account uses Google Sign-In. Please use the Continue with Google button."))?;
    if !verify(&password, pw_hash).map_err(|e| AppError::Internal(anyhow::anyhow!(e)))? {
        return Err(unauthorized("Invalid email or password"));
    }
    let today = today_str();
    let is_first_login_today = user.last_login_date.as_deref() != Some(today.as_str());
    let mut updated_user = user.clone();
    let mut daily_streak = user.login_streak.unwrap_or(0);
    if is_first_login_today {
        let yesterday = yesterday_str();
        let new_streak = if user.last_login_date.as_deref() == Some(yesterday.as_str()) {
            user.login_streak.unwrap_or(0) + 1
        } else { 1 };
        let new_max = std::cmp::max(new_streak, user.max_streak.unwrap_or(0));
        sqlx::query!(
            "UPDATE users SET last_login_date = $1, silver_coins = silver_coins + 10, login_streak = $2, max_streak = $3 WHERE id = $4",
            today, new_streak, new_max, user.id
        )
        .execute(&state.db)
        .await?;
        updated_user = fetch_user(&state.db, user.id).await?;
        daily_streak = new_streak;
        gift_streak_reward_if_needed(&state.db, user.id, new_streak).await;
    }
    let token = generate_token(updated_user.id, &state.jwt_secret);
    Ok(Json(json!({
        "user": updated_user.serialize(),
        "token": token,
        "dailyLoginBonus": if is_first_login_today { 10 } else { 0 },
        "loginStreak": daily_streak,
    })))
}

// ─── me ──────────────────────────────────────────────────────────────────────

async fn me(AuthUser(user): AuthUser) -> Result<Json<Value>> {
    Ok(Json(user.serialize()))
}

async fn logout(_auth: AuthUser) -> Result<Json<Value>> {
    Ok(Json(json!({ "success": true, "message": "Logged out" })))
}

// ─── daily-checkin ───────────────────────────────────────────────────────────

fn build_milestone_plan() -> Vec<Value> {
    vec![
        json!({ "day": 3,  "reward": "Warrior Badge",     "emoji": "⚔️",  "type": "badge",   "bonusCoins": 30 }),
        json!({ "day": 7,  "reward": "Fire Ring Frame",    "emoji": "🔥",  "type": "frame",   "bonusCoins": 50 }),
        json!({ "day": 15, "reward": "Rain Banner Effect", "emoji": "🌧️",  "type": "banner",  "bonusCoins": 75 }),
        json!({ "day": 30, "reward": "Neon Ring Frame",    "emoji": "⚡",  "type": "frame",   "bonusCoins": 100 }),
        json!({ "day": 45, "reward": "Firestorm Banner",   "emoji": "🔥",  "type": "banner",  "bonusCoins": 150 }),
        json!({ "day": 60, "reward": "Legend Aura + Badge","emoji": "👑",  "type": "legendary","bonusCoins": 250 }),
    ]
}

async fn daily_checkin(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>> {
    let today = today_str();
    let milestones = build_milestone_plan();

    if user.last_login_date.as_deref() == Some(today.as_str()) {
        return Ok(Json(json!({
            "claimed": false,
            "bonus": 0,
            "silverCoins": user.silver_coins.unwrap_or(0),
            "loginStreak": user.login_streak.unwrap_or(0),
            "maxStreak": user.max_streak.unwrap_or(0),
            "milestones": milestones,
            "milestoneReward": null,
        })));
    }

    let referral_bonus = if user.referral_bonus_until.as_deref().map(|d| d >= today.as_str()).unwrap_or(false) { 1 } else { 0 };
    let base_bonus = 5 + referral_bonus;
    let yesterday = yesterday_str();
    let new_streak = if user.last_login_date.as_deref() == Some(yesterday.as_str()) {
        user.login_streak.unwrap_or(0) + 1
    } else { 1 };
    let new_max = std::cmp::max(new_streak, user.max_streak.unwrap_or(0));

    // Check for milestone reward
    let milestone_info = streak_milestone_reward(new_streak);
    let milestone_bonus = milestone_info.map(|(_, _, _, _, coins)| coins).unwrap_or(0);
    let total_bonus = base_bonus + milestone_bonus;

    let updated = sqlx::query!(
        "UPDATE users SET last_login_date = $1, silver_coins = silver_coins + $2, login_streak = $3, max_streak = $4 WHERE id = $5 RETURNING silver_coins",
        today, total_bonus, new_streak, new_max, user.id
    )
    .fetch_one(&state.db)
    .await?;

    gift_streak_reward_if_needed(&state.db, user.id, new_streak).await;

    let milestone_reward_val = milestone_info.map(|(item_id, _, name, emoji, bonus_coins)| {
        json!({
            "itemId": item_id,
            "name": name,
            "emoji": emoji,
            "bonusCoins": bonus_coins,
        })
    });

    Ok(Json(json!({
        "claimed": true,
        "bonus": total_bonus,
        "baseBonus": base_bonus,
        "referralBonus": referral_bonus,
        "silverCoins": updated.silver_coins.unwrap_or(0),
        "loginStreak": new_streak,
        "maxStreak": new_max,
        "milestones": milestones,
        "milestoneReward": milestone_reward_val,
    })))
}

// ─── daily-tasks ─────────────────────────────────────────────────────────────

async fn daily_tasks(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>> {
    let today = today_str();
    let mut daily_wins = user.daily_wins.unwrap_or(0);
    let mut daily_paid = user.daily_paid_matches.unwrap_or(0);
    let mut daily_invite = user.daily_invite_shared.unwrap_or(0);
    if user.daily_task_date.as_deref() != Some(today.as_str()) {
        sqlx::query!(
            "UPDATE users SET daily_task_date = $1, daily_wins = 0, daily_paid_matches = 0, daily_tournament_wins = 0, daily_invite_shared = 0 WHERE id = $2",
            today, user.id
        )
        .execute(&state.db)
        .await?;
        daily_wins = 0; daily_paid = 0; daily_invite = 0;
    }
    Ok(Json(json!({
        "loginClaimed": user.last_login_date.as_deref() == Some(today.as_str()),
        "loginStreak": user.login_streak.unwrap_or(0),
        "maxStreak": user.max_streak.unwrap_or(0),
        "freeMatchesToday": daily_wins,
        "freeMatchesClaimed": daily_wins >= 3,
        "paidMatchesToday": daily_paid,
        "paidMatchesClaimed": daily_paid >= 3,
        "tournamentWinsToday": if user.daily_task_date.as_deref() == Some(today.as_str()) { user.daily_tournament_wins.unwrap_or(0) } else { 0 },
        "tournamentWinsClaimed": user.daily_task_date.as_deref() == Some(today.as_str()) && user.daily_tournament_wins.unwrap_or(0) >= 5,
        "inviteClaimed": daily_invite >= 1,
    })))
}

// ─── setup-profile ───────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct SetupProfileBody {
    avatar: Option<String>,
    game: Option<String>,
    name: Option<String>,
    handle: Option<String>,
}

async fn setup_profile(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Json(body): Json<SetupProfileBody>,
) -> Result<Json<Value>> {
    let handle_raw = body.handle.as_deref().unwrap_or("");
    let handle: String = handle_raw.to_lowercase().replace(|c: char| c.is_whitespace(), "_")
        .chars().filter(|c| c.is_alphanumeric() || *c == '_').collect();
    let name = body.name.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("All fields required"))?;
    let game = body.game.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("All fields required"))?;
    if handle.is_empty() { return Err(bad_request("All fields required")); }
    let existing = sqlx::query!("SELECT id FROM users WHERE handle = $1", handle)
        .fetch_optional(&state.db)
        .await?;
    if let Some(e) = existing {
        if e.id != user.id { return Err(bad_request("Handle already taken")); }
    }
    let referral_code = format!("Tx-{}{:0>3}", handle, user.id);
    let bonus = if user.profile_setup.unwrap_or(false) { 0 } else { 20 };
    let trust_score = std::cmp::min(1000, user.trust_score.unwrap_or(500) + bonus);
    let trust_tier = get_trust_tier(trust_score);
    let avatar = body.avatar.filter(|s| !s.is_empty()).unwrap_or_else(|| "🔥".into());
    sqlx::query!(
        "UPDATE users SET avatar = $1, name = $2, game = $3, handle = $4, referral_code = $5, profile_setup = true, status = 'active', trust_score = $6, trust_tier = $7 WHERE id = $8",
        avatar, name, game, handle, referral_code, trust_score, trust_tier, user.id
    )
    .execute(&state.db)
    .await?;
    if bonus > 0 {
        let _ = sqlx::query!(
            "INSERT INTO trust_score_events (user_id, event_type, point_change, reason) VALUES ($1, 'profile_completed', $2, 'Profile completed')",
            user.id, bonus
        )
        .execute(&state.db)
        .await;
    }
    let updated = fetch_user(&state.db, user.id).await?;
    Ok(Json(updated.serialize()))
}

// ─── PATCH /auth/me ──────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct UpdateMeBody {
    name: Option<String>,
    handle: Option<String>,
}

async fn update_me(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Json(body): Json<UpdateMeBody>,
) -> Result<Json<Value>> {
    let name_trimmed = body.name.as_deref().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let handle_trimmed = body.handle.as_deref().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if name_trimmed.is_none() && handle_trimmed.is_none() {
        return Err(bad_request("Nothing to update"));
    }
    if let Some(ref h) = handle_trimmed {
        let cleaned: String = h.to_lowercase().chars().filter(|c| c.is_alphanumeric() || *c == '_').collect();
        if cleaned.is_empty() { return Err(bad_request("Invalid handle")); }
        let existing = sqlx::query!("SELECT id FROM users WHERE handle = $1", cleaned)
            .fetch_optional(&state.db)
            .await?;
        if let Some(e) = existing {
            if e.id != user.id { return Err(bad_request("Handle already taken")); }
        }
        sqlx::query!("UPDATE users SET handle = $1 WHERE id = $2", cleaned, user.id)
            .execute(&state.db)
            .await?;
    }
    if let Some(ref n) = name_trimmed {
        sqlx::query!("UPDATE users SET name = $1 WHERE id = $2", n, user.id)
            .execute(&state.db)
            .await?;
    }
    let updated = fetch_user(&state.db, user.id).await?;
    Ok(Json(updated.serialize()))
}

// ─── Google OAuth ─────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct GoogleCallbackQuery {
    code: Option<String>,
    error: Option<String>,
}

async fn google_auth(State(state): State<Arc<AppState>>) -> Result<Redirect> {
    let client_id = state.google_client_id.as_deref().ok_or_else(|| AppError::BadRequest("Google login is not configured".into()))?;
    let base_url = state.get_app_base_url();
    let redirect_uri = format!("{}/api/auth/google/callback", base_url);
    let params = [
        ("client_id", client_id),
        ("redirect_uri", &redirect_uri),
        ("response_type", "code"),
        ("scope", "openid email profile"),
        ("access_type", "offline"),
        ("prompt", "select_account"),
    ];
    let qs = serde_urlencoded::to_string(params).unwrap_or_default();
    Ok(Redirect::to(&format!("https://accounts.google.com/o/oauth2/v2/auth?{}", qs)))
}

async fn google_callback(
    State(state): State<Arc<AppState>>,
    Query(q): Query<GoogleCallbackQuery>,
) -> Redirect {
    let base_url = state.get_app_base_url();
    if q.error.is_some() || q.code.is_none() {
        return Redirect::to(&format!("{}/auth?error=google_cancelled", base_url));
    }
    let code = q.code.unwrap();
    let client_id = match &state.google_client_id { Some(c) => c.clone(), None => return Redirect::to(&format!("{}/auth?error=google_not_configured", base_url)) };
    let client_secret = match &state.google_client_secret { Some(c) => c.clone(), None => return Redirect::to(&format!("{}/auth?error=google_not_configured", base_url)) };
    let redirect_uri = format!("{}/api/auth/google/callback", base_url);

    let client = reqwest::Client::new();
    let token_res = client.post("https://oauth2.googleapis.com/token")
        .form(&[("code", &code), ("client_id", &client_id), ("client_secret", &client_secret), ("redirect_uri", &redirect_uri), ("grant_type", &"authorization_code".to_string())])
        .send().await;
    let token_data: Value = match token_res { Ok(r) => r.json().await.unwrap_or_default(), Err(_) => return Redirect::to(&format!("{}/auth?error=google_failed", base_url)) };
    let access_token = match token_data["access_token"].as_str() { Some(t) => t.to_string(), None => return Redirect::to(&format!("{}/auth?error=google_failed", base_url)) };
    let user_info: Value = match client.get("https://www.googleapis.com/oauth2/v2/userinfo").bearer_auth(&access_token).send().await {
        Ok(r) => r.json().await.unwrap_or_default(),
        Err(_) => return Redirect::to(&format!("{}/auth?error=google_failed", base_url)),
    };
    let google_id = user_info["id"].as_str().unwrap_or("").to_string();
    let email = match user_info["email"].as_str() { Some(e) => e.to_lowercase(), None => return Redirect::to(&format!("{}/auth?error=google_no_email", base_url)) };
    let name = user_info["name"].as_str().unwrap_or("").to_string();

    let today = today_str();
    let existing_sql = format!("{} WHERE LOWER(email) = LOWER($1) OR google_id = $2", fetch_user_sql());
    let existing = sqlx::query_as::<_, DbUser>(&existing_sql).bind(&email).bind(&google_id).fetch_optional(&state.db).await;
    let (user_id, is_new) = match existing {
        Ok(Some(u)) => {
            let mut patch = vec![];
            if u.google_id.is_none() { let _ = sqlx::query!("UPDATE users SET google_id = $1 WHERE id = $2", google_id, u.id).execute(&state.db).await; }
            if u.last_login_date.as_deref() != Some(today.as_str()) {
                let yesterday = yesterday_str();
                let new_streak = if u.last_login_date.as_deref() == Some(yesterday.as_str()) { u.login_streak.unwrap_or(0) + 1 } else { 1 };
                let new_max = std::cmp::max(new_streak, u.max_streak.unwrap_or(0));
                let _ = sqlx::query!("UPDATE users SET last_login_date = $1, silver_coins = silver_coins + 10, login_streak = $2, max_streak = $3 WHERE id = $4", today, new_streak, new_max, u.id).execute(&state.db).await;
                gift_streak_reward_if_needed(&state.db, u.id, new_streak).await;
            }
            (u.id, false)
        }
        _ => {
            let new_u = sqlx::query!("INSERT INTO users (email, google_id, name, role, status, profile_setup, balance) VALUES ($1, $2, $3, 'player', 'active', false, 0) RETURNING id", email, google_id, name)
                .fetch_one(&state.db).await;
            match new_u {
                Ok(r) => {
                    let rc = format!("Tx-user{:0>3}", r.id);
                    let _ = sqlx::query!("UPDATE users SET referral_code = $1, last_login_date = $2, silver_coins = silver_coins + 10 WHERE id = $3", rc, today, r.id).execute(&state.db).await;
                    (r.id, true)
                }
                Err(_) => return Redirect::to(&format!("{}/auth?error=google_failed", base_url)),
            }
        }
    };

    let token = generate_token(user_id, &state.jwt_secret);
    let needs_setup = if is_new { "true" } else { "false" };
    Redirect::to(&format!("{}/auth/google?token={}&needsSetup={}", base_url, token, needs_setup))
}
