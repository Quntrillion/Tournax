use crate::auth_middleware::AuthUser;
use crate::error::{bad_request, Result};
use crate::state::AppState;
use axum::{
    extract::State,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

const SILVER_TO_GOLD_RATE: i32 = 100;
const GOLD_PER_CONVERSION: i32 = 1;
const MIN_ADD_BALANCE_AMOUNT: f64 = 10.0;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/wallet", get(wallet_info))
        .route("/wallet/add-balance", post(add_balance))
        .route("/wallet/withdraw", post(withdraw))
        .route("/wallet/convert-silver", post(convert_silver))
}

async fn wallet_info(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>> {
    let add_history = sqlx::query!(
        "SELECT id, COALESCE(amount, 0)::float8 AS amount, status, created_at, utr_number FROM add_balance_requests WHERE user_id = $1 ORDER BY created_at DESC",
        user.id
    )
    .fetch_all(&state.db)
    .await?;

    let withdraw_history = sqlx::query!(
        "SELECT id, COALESCE(amount, 0)::float8 AS amount, status, created_at, upi_id FROM withdrawal_requests WHERE user_id = $1 ORDER BY created_at DESC",
        user.id
    )
    .fetch_all(&state.db)
    .await?;

    let escrow_txs = sqlx::query!(
        "SELECT id, match_id, COALESCE(amount, 0)::float8 AS amount, type, created_at FROM match_escrow_transactions WHERE user_id = $1 AND type IN ('entry_fee', 'prize_payout') ORDER BY created_at DESC",
        user.id
    )
    .fetch_all(&state.db)
    .await?;

    let match_ids: Vec<i32> = escrow_txs.iter().map(|t| t.match_id).collect::<std::collections::HashSet<_>>().into_iter().collect();
    let mut match_code_map = std::collections::HashMap::new();
    if !match_ids.is_empty() {
        let placeholders: String = match_ids.iter().enumerate().map(|(i, _)| format!("${}", i + 1)).collect::<Vec<_>>().join(",");
        let sql = format!("SELECT id, code FROM matches WHERE id IN ({})", placeholders);
        let mut q = sqlx::query(&sql);
        for id in &match_ids { q = q.bind(id); }
        let rows = q.fetch_all(&state.db).await?;
        for row in rows {
            use sqlx::Row;
            let id: i32 = row.get("id");
            let code: String = row.get("code");
            match_code_map.insert(id, code);
        }
    }

    let won_history: Vec<Value> = escrow_txs
        .iter()
        .filter(|t| t.r#type.as_deref() == Some("prize_payout"))
        .map(|t| json!({
            "id": t.id,
            "amount": t.amount.unwrap_or(0.0),
            "matchCode": match_code_map.get(&t.match_id).cloned().unwrap_or_else(|| t.match_id.to_string()),
            "createdAt": t.created_at.map(|d| d.to_rfc3339()),
        }))
        .collect();

    let spent_history: Vec<Value> = escrow_txs
        .iter()
        .filter(|t| t.r#type.as_deref() == Some("entry_fee"))
        .map(|t| json!({
            "id": t.id,
            "amount": t.amount.unwrap_or(0.0),
            "matchCode": match_code_map.get(&t.match_id).cloned().unwrap_or_else(|| t.match_id.to_string()),
            "createdAt": t.created_at.map(|d| d.to_rfc3339()),
        }))
        .collect();

    let mut earnings_history: Vec<Value> = Vec::new();
    if user.role == "host" || user.role == "admin" {
        let earnings = sqlx::query!(
            "SELECT id, match_code, COALESCE(amount, 0)::float8 AS amount, created_at FROM host_earnings WHERE host_id = $1 ORDER BY created_at DESC",
            user.id
        )
        .fetch_all(&state.db)
        .await?;
        earnings_history = earnings
            .iter()
            .map(|e| json!({
                "id": e.id,
                "matchCode": e.match_code,
                "amount": e.amount.unwrap_or(0.0),
                "createdAt": e.created_at.map(|d| d.to_rfc3339()),
            }))
            .collect();
    }

    Ok(Json(json!({
        "balance": user.balance.unwrap_or(0.0),
        "silverCoins": user.silver_coins.unwrap_or(0),
        "upiId": state.admin_upi_id,
        "role": user.role,
        "addBalanceHistory": add_history.iter().map(|r| json!({
            "id": r.id,
            "amount": r.amount.unwrap_or(0.0),
            "status": r.status,
            "createdAt": r.created_at.map(|d| d.to_rfc3339()),
            "note": r.utr_number,
        })).collect::<Vec<_>>(),
        "withdrawalHistory": withdraw_history.iter().map(|r| json!({
            "id": r.id,
            "amount": r.amount.unwrap_or(0.0),
            "status": r.status,
            "createdAt": r.created_at.map(|d| d.to_rfc3339()),
            "note": r.upi_id,
        })).collect::<Vec<_>>(),
        "wonHistory": won_history,
        "spentHistory": spent_history,
        "earningsHistory": earnings_history,
    })))
}

#[derive(Deserialize)]
struct AddBalanceBody {
    #[serde(rename = "utrNumber")]
    utr_number: Option<String>,
    amount: Option<serde_json::Value>,
    #[serde(rename = "receiptUrl")]
    receipt_url: Option<String>,
}

async fn add_balance(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Json(body): Json<AddBalanceBody>,
) -> Result<Json<Value>> {
    let raw_utr = body.utr_number.as_deref().unwrap_or("").trim().replace(' ', "").to_uppercase();
    let receipt_url = body.receipt_url.as_deref().unwrap_or("").trim().to_string();

    if raw_utr.is_empty() || body.amount.is_none() {
        return Err(bad_request("UTR and amount required"));
    }
    let utr_re = regex::Regex::new(r"^[A-Z0-9\-]{6,30}$").unwrap();
    if !utr_re.is_match(&raw_utr) {
        return Err(bad_request("Please enter a valid UTR/reference number"));
    }
    if receipt_url.is_empty() {
        return Err(bad_request("Payment receipt is required"));
    }
    let amount: f64 = match &body.amount {
        Some(v) => v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0.0),
        None => 0.0,
    };
    if amount < MIN_ADD_BALANCE_AMOUNT {
        return Err(bad_request(format!("Minimum add amount is {} Gold Coins", MIN_ADD_BALANCE_AMOUNT as i32)));
    }

    let existing = sqlx::query!(
        "SELECT id FROM add_balance_requests WHERE utr_number = $1",
        raw_utr
    )
    .fetch_optional(&state.db)
    .await?;
    if existing.is_some() {
        return Err(crate::error::conflict("This UTR/reference number has already been submitted"));
    }

    sqlx::query!(
        "INSERT INTO add_balance_requests (user_id, utr_number, amount, receipt_url, status) VALUES ($1, $2, $3, $4, 'pending')",
        user.id, raw_utr, amount.to_string(), receipt_url
    )
    .execute(&state.db)
    .await
    .map_err(|e| {
        if e.to_string().contains("23505") {
            crate::error::conflict("This UTR/reference number has already been submitted")
        } else {
            crate::error::AppError::Sqlx(e)
        }
    })?;

    Ok(Json(json!({ "success": true, "message": "Request submitted successfully" })))
}

#[derive(Deserialize)]
struct WithdrawBody {
    amount: Option<serde_json::Value>,
    #[serde(rename = "upiId")]
    upi_id: Option<String>,
}

async fn withdraw(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Json(body): Json<WithdrawBody>,
) -> Result<Json<Value>> {
    let upi_id = body.upi_id.filter(|s| !s.is_empty()).ok_or_else(|| bad_request("Amount and UPI ID required"))?;
    let amount: f64 = match &body.amount {
        Some(v) => v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0.0),
        None => return Err(bad_request("Amount and UPI ID required")),
    };
    if amount <= 0.0 { return Err(bad_request("Invalid amount")); }
    if amount < 10.0 { return Err(bad_request("Minimum withdrawal amount is 10 Gold Coins")); }

    let result = sqlx::query!(
        "UPDATE users SET balance = balance - $1 WHERE id = $2 AND balance >= $1 RETURNING id",
        amount, user.id
    )
    .fetch_optional(&state.db)
    .await?;
    if result.is_none() {
        return Err(bad_request("Insufficient balance"));
    }

    sqlx::query!(
        "INSERT INTO withdrawal_requests (user_id, amount, upi_id, status) VALUES ($1, $2, $3, 'pending')",
        user.id, amount.to_string(), upi_id
    )
    .execute(&state.db)
    .await?;

    Ok(Json(json!({ "success": true, "message": "Withdrawal requested" })))
}

async fn convert_silver(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>> {
    let current_silver = user.silver_coins.unwrap_or(0);
    if current_silver < SILVER_TO_GOLD_RATE {
        return Err(bad_request(format!(
            "You need at least {} Silver Coins to convert. You have {}.",
            SILVER_TO_GOLD_RATE, current_silver
        )));
    }
    let batches = current_silver / SILVER_TO_GOLD_RATE;
    let silver_to_spend = batches * SILVER_TO_GOLD_RATE;
    let gold_to_earn = batches * GOLD_PER_CONVERSION;

    let result = sqlx::query!(
        "UPDATE users SET silver_coins = silver_coins - $1, balance = balance + $2 WHERE id = $3 AND silver_coins >= $1 RETURNING id",
        silver_to_spend, gold_to_earn as f64, user.id
    )
    .fetch_optional(&state.db)
    .await?;

    if result.is_none() {
        return Err(bad_request("Insufficient Silver Coins. Please try again."));
    }

    Ok(Json(json!({
        "success": true,
        "message": format!("Converted {} Silver Coins into {} Gold Coins!", silver_to_spend, gold_to_earn)
    })))
}
