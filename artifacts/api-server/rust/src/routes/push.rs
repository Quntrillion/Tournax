use crate::auth_middleware::AuthUser;
use crate::error::Result;
use crate::state::AppState;
use axum::{
    extract::State,
    routing::{delete, get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/push/vapid-key", get(vapid_key))
        .route("/push/subscribe", post(subscribe))
        .route("/push/unsubscribe", delete(unsubscribe))
        .route("/notifications/read-all", post(read_all_notifications))
        .route("/notifications/clear-all", delete(clear_all_notifications))
}

async fn vapid_key(State(state): State<Arc<AppState>>) -> Result<Json<Value>> {
    match &state.vapid_public_key {
        Some(key) => Ok(Json(json!({ "publicKey": key }))),
        None => Err(crate::error::AppError::BadRequest(
            "Push notifications not configured".into(),
        )),
    }
}

#[derive(Deserialize)]
struct SubscribeBody {
    subscription: Option<Value>,
}

async fn subscribe(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Json(body): Json<SubscribeBody>,
) -> Result<Json<Value>> {
    let sub = body
        .subscription
        .ok_or_else(|| crate::error::bad_request("Invalid subscription"))?;
    let endpoint = sub["endpoint"]
        .as_str()
        .ok_or_else(|| crate::error::bad_request("Invalid subscription"))?
        .to_string();

    sqlx::query!(
        r#"INSERT INTO push_subscriptions (user_id, endpoint, subscription)
           VALUES ($1, $2, $3)
           ON CONFLICT (endpoint) DO UPDATE SET user_id = $1, subscription = $3"#,
        user.id,
        endpoint,
        sub
    )
    .execute(&state.db)
    .await?;

    Ok(Json(json!({ "success": true })))
}

#[derive(Deserialize)]
struct UnsubscribeBody {
    endpoint: Option<String>,
}

async fn unsubscribe(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Json(body): Json<UnsubscribeBody>,
) -> Result<Json<Value>> {
    match body.endpoint {
        Some(ep) => {
            sqlx::query!(
                "DELETE FROM push_subscriptions WHERE user_id = $1 AND endpoint = $2",
                user.id,
                ep
            )
            .execute(&state.db)
            .await?;
        }
        None => {
            sqlx::query!(
                "DELETE FROM push_subscriptions WHERE user_id = $1",
                user.id
            )
            .execute(&state.db)
            .await?;
        }
    }
    Ok(Json(json!({ "success": true })))
}

async fn read_all_notifications(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>> {
    sqlx::query!(
        "UPDATE notifications SET read = true WHERE user_id = $1",
        user.id
    )
    .execute(&state.db)
    .await?;
    Ok(Json(json!({ "success": true })))
}

async fn clear_all_notifications(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>> {
    sqlx::query!("DELETE FROM notifications WHERE user_id = $1", user.id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "success": true })))
}
