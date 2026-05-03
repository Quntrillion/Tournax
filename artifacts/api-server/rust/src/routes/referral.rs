use crate::auth_middleware::AuthUser;
use crate::error::{bad_request, forbidden, not_found, Result};
use crate::state::AppState;
use axum::{
    extract::State,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/referral/apply", post(apply_referral))
        .route("/referral/stats", get(referral_stats))
}

#[derive(Deserialize)]
struct ApplyBody {
    code: Option<String>,
}

async fn apply_referral(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Json(body): Json<ApplyBody>,
) -> Result<Json<Value>> {
    if user.role != "player" {
        return Err(forbidden("Only players can use referral codes"));
    }
    let existing = sqlx::query!("SELECT id FROM referrals WHERE referred_id = $1", user.id)
        .fetch_optional(&state.db)
        .await?;
    if existing.is_some() {
        return Err(bad_request("You have already used a referral code"));
    }
    let code = body.code
        .as_deref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad_request("Referral code is required"))?;

    let referrer = sqlx::query!(
        "SELECT id FROM users WHERE LOWER(referral_code) = LOWER($1)",
        code
    )
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| not_found("Invalid referral code"))?;

    if referrer.id == user.id {
        return Err(bad_request("You cannot use your own referral code"));
    }

    sqlx::query!(
        "INSERT INTO referrals (referrer_id, referred_id) VALUES ($1, $2)",
        referrer.id, user.id
    )
    .execute(&state.db)
    .await?;

    Ok(Json(json!({ "success": true, "message": "Referral code applied! Play 5 paid matches to unlock Store Tokens." })))
}

async fn referral_stats(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>> {
    let referrals = sqlx::query!(
        "SELECT id, completed, referrer_rewarded FROM referrals WHERE referrer_id = $1",
        user.id
    )
    .fetch_all(&state.db)
    .await?;

    let total = referrals.len() as i32;
    let completed = referrals.iter().filter(|r| r.completed.unwrap_or(false)).count() as i32;
    let pending = total - completed;

    let my_referral = sqlx::query!(
        "SELECT id, completed FROM referrals WHERE referred_id = $1",
        user.id
    )
    .fetch_optional(&state.db)
    .await?;

    let used_code = my_referral.is_some();
    let my_referral_completed = my_referral.as_ref().and_then(|r| r.completed).unwrap_or(false);

    let today = crate::models::today_str();
    let bonus_active = user.referral_bonus_until
        .as_deref()
        .map(|d| d >= today.as_str())
        .unwrap_or(false);

    Ok(Json(json!({
        "total": total,
        "completed": completed,
        "pending": pending,
        "usedCode": used_code,
        "myReferralCompleted": my_referral_completed,
        "bonusActive": bonus_active,
        "referralCode": user.referral_code,
    })))
}
