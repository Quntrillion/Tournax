use crate::auth_middleware::AuthUser;
use crate::error::{bad_request, not_found, Result};
use crate::state::AppState;
use crate::store_items::get_store_items;
use axum::{
    extract::{Path, State},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/store/items", get(list_items))
        .route("/store/buy/:item_id", post(buy_item))
        .route("/store/equip/:item_id", post(equip_item))
        .route("/store/unequip/:category", post(unequip_item))
}

async fn list_items(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>> {
    let items = get_store_items();
    let owned_rows = sqlx::query!(
        "SELECT item_id FROM user_cosmetics WHERE user_id = $1",
        user.id
    )
    .fetch_all(&state.db)
    .await?;

    let owned_set: std::collections::HashSet<String> =
        owned_rows.into_iter().map(|r| r.item_id).collect();

    let user_data = sqlx::query!(
        "SELECT equipped_frame, equipped_badge, equipped_handle_color, profile_animation, early_bird, COALESCE(silver_coins, 0) AS silver_coins FROM users WHERE id = $1",
        user.id
    )
    .fetch_one(&state.db)
    .await?;

    let is_early_bird = user_data.early_bird.unwrap_or(false);
    let owned_list: Vec<&str> = if is_early_bird {
        items.iter().map(|i| i.id).collect()
    } else {
        items.iter().filter(|i| owned_set.contains(i.id)).map(|i| i.id).collect()
    };

    Ok(Json(json!({
        "items": items,
        "owned": owned_list,
        "isEarlyBird": is_early_bird,
        "equipped": {
            "frame": user_data.equipped_frame,
            "badge": user_data.equipped_badge,
            "handle_color": user_data.equipped_handle_color,
            "banner_animation": user_data.profile_animation,
        }
    })))
}

async fn buy_item(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(item_id): Path<String>,
) -> Result<Json<Value>> {
    let items = get_store_items();
    let item = items
        .iter()
        .find(|i| i.id == item_id)
        .ok_or_else(|| not_found("Item not found"))?
        .clone();

    if item.category == "ticket_pack" {
        if item.id != "ticket-pack-esports" {
            return Err(bad_request("Invalid ticket pack"));
        }
        let is_esports = sqlx::query!("SELECT is_esports_player FROM users WHERE id = $1", user.id)
            .fetch_one(&state.db)
            .await?
            .is_esports_player
            .unwrap_or(false);
        if !is_esports {
            return Err(bad_request("Esports ticket packs are only for esports players"));
        }
        let already = sqlx::query!("SELECT id FROM user_cosmetics WHERE user_id = $1 AND item_id = $2", user.id, item.id)
            .fetch_optional(&state.db)
            .await?;
        if already.is_some() {
            return Err(bad_request("You already own this item"));
        }
        let balance = sqlx::query!("SELECT COALESCE(silver_coins, 0)::float8 AS balance FROM users WHERE id = $1", user.id)
            .fetch_one(&state.db)
            .await?
            .balance
            .unwrap_or(0.0);
        if balance < item.cost as f64 {
            return Err(bad_request("Not enough Store Tokens"));
        }
        sqlx::query!("UPDATE users SET silver_coins = silver_coins - $1 WHERE id = $2 AND silver_coins >= $1", item.cost, user.id)
            .execute(&state.db)
            .await?;
        sqlx::query!("INSERT INTO user_cosmetics (user_id, item_id, category) VALUES ($1, $2, $3)", user.id, item.id, item.category)
            .execute(&state.db)
            .await?;
        return Ok(Json(json!({ "success": true, "message": "Esports ticket pack unlocked!", "item": item, "tickets": 50 })));
    }

    let existing = sqlx::query!(
        "SELECT id FROM user_cosmetics WHERE user_id = $1 AND item_id = $2",
        user.id, item.id
    )
    .fetch_optional(&state.db)
    .await?;
    if existing.is_some() {
        return Err(bad_request("You already own this item"));
    }

    let fresh_user = sqlx::query!(
        "SELECT COALESCE(silver_coins, 0)::float8 AS balance, early_bird FROM users WHERE id = $1",
        user.id
    )
    .fetch_one(&state.db)
    .await?;

    if fresh_user.early_bird.unwrap_or(false) {
        sqlx::query!(
            "INSERT INTO user_cosmetics (user_id, item_id, category) VALUES ($1, $2, $3)",
            user.id, item.id, item.category
        )
        .execute(&state.db)
        .await?;
        return Ok(Json(json!({
            "success": true,
            "message": format!("{} unlocked for free! (Early Bird perk 🐣)", item.name),
            "item": item
        })));
    }

    let balance = fresh_user.balance.unwrap_or(0.0);
    if balance < item.cost as f64 {
        return Err(bad_request(format!(
            "Not enough Store Tokens. You need {}, you have {}.",
            item.cost,
            balance.floor() as i64
        )));
    }

    sqlx::query!(
        "UPDATE users SET silver_coins = silver_coins - $1 WHERE id = $2 AND silver_coins >= $1",
        item.cost, user.id
    )
    .execute(&state.db)
    .await?;
    sqlx::query!(
        "INSERT INTO user_cosmetics (user_id, item_id, category) VALUES ($1, $2, $3)",
        user.id, item.id, item.category
    )
    .execute(&state.db)
    .await?;

    Ok(Json(json!({ "success": true, "message": format!("Purchased {}!", item.name), "item": item })))
}

#[derive(Deserialize)]
struct EquipBody {
    category: Option<String>,
}

async fn equip_item(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(item_id): Path<String>,
) -> Result<Json<Value>> {
    let items = get_store_items();
    let item = items
        .iter()
        .find(|i| i.id == item_id)
        .ok_or_else(|| not_found("Item not found"))?
        .clone();

    let is_early_bird = sqlx::query!("SELECT early_bird FROM users WHERE id = $1", user.id)
        .fetch_one(&state.db)
        .await?
        .early_bird
        .unwrap_or(false);

    if !is_early_bird {
        let owned = sqlx::query!(
            "SELECT id FROM user_cosmetics WHERE user_id = $1 AND item_id = $2",
            user.id, item.id
        )
        .fetch_optional(&state.db)
        .await?;
        if owned.is_none() {
            return Err(bad_request("You don't own this item"));
        }
    }

    let col = match item.category {
        "frame" => "equipped_frame",
        "badge" => "equipped_badge",
        "handle_color" => "equipped_handle_color",
        "banner_animation" => "profile_animation",
        _ => return Err(bad_request("Unknown category")),
    };

    sqlx::query(&format!("UPDATE users SET {} = $1 WHERE id = $2", col))
        .bind(&item_id)
        .bind(user.id)
        .execute(&state.db)
        .await?;

    Ok(Json(json!({ "success": true, "message": format!("{} equipped!", item.name) })))
}

async fn unequip_item(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(category): Path<String>,
) -> Result<Json<Value>> {
    let col = match category.as_str() {
        "frame" => "equipped_frame",
        "badge" => "equipped_badge",
        "handle_color" => "equipped_handle_color",
        "banner_animation" => "profile_animation",
        _ => return Err(bad_request("Unknown category")),
    };
    sqlx::query(&format!("UPDATE users SET {} = NULL WHERE id = $1", col))
        .bind(user.id)
        .execute(&state.db)
        .await?;
    Ok(Json(json!({ "success": true })))
}
