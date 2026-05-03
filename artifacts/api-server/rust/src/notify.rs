use crate::state::AppState;
use sqlx::PgPool;

pub async fn notify(
    state: &AppState,
    user_id: i32,
    notif_type: &str,
    message: &str,
    url: Option<&str>,
) {
    let url_val = url.unwrap_or("/notifications");
    let result = sqlx::query!(
        "INSERT INTO notifications (user_id, type, message) VALUES ($1, $2, $3) RETURNING id, created_at",
        user_id,
        notif_type,
        message
    )
    .fetch_one(&state.db)
    .await;

    if let Ok(row) = result {
        state.emit_to_user(
            user_id,
            "notification:new",
            serde_json::json!({
                "id": row.id,
                "type": notif_type,
                "message": message,
                "url": url_val,
                "read": false,
                "createdAt": row.created_at.map(|t| t.to_rfc3339()),
            }),
        );
    }

    // Web push notifications
    if let (Some(vapid_pub), Some(_vapid_priv)) =
        (&state.vapid_public_key, &state.vapid_private_key)
    {
        let subs = sqlx::query!(
            "SELECT id, endpoint, subscription FROM push_subscriptions WHERE user_id = $1",
            user_id
        )
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();

        let payload = serde_json::json!({
            "title": "TournaX",
            "body": message,
            "url": url_val,
        })
        .to_string();

        for sub in subs {
            let sub_json: serde_json::Value = match &sub.subscription {
                Some(v) => v.clone(),
                None => continue,
            };
            let endpoint = sub_json["endpoint"].as_str().unwrap_or("").to_string();
            let p256dh = sub_json["keys"]["p256dh"].as_str().unwrap_or("").to_string();
            let auth_key = sub_json["keys"]["auth"].as_str().unwrap_or("").to_string();

            let db_clone = state.db.clone();
            let sub_id = sub.id;
            let payload_clone = payload.clone();
            let vapid_pub_clone = vapid_pub.clone();
            let vapid_priv_clone = state.vapid_private_key.clone().unwrap_or_default();
            let vapid_email_clone = state.vapid_email.clone();

            tokio::spawn(async move {
                let _ = send_web_push(
                    &endpoint,
                    &p256dh,
                    &auth_key,
                    &payload_clone,
                    &vapid_pub_clone,
                    &vapid_priv_clone,
                    &vapid_email_clone,
                    &db_clone,
                    sub_id,
                )
                .await;
            });
        }
    }
}

async fn send_web_push(
    endpoint: &str,
    _p256dh: &str,
    _auth: &str,
    payload: &str,
    _vapid_pub: &str,
    _vapid_priv: &str,
    _vapid_email: &str,
    db: &PgPool,
    sub_id: i32,
) -> anyhow::Result<()> {
    let client = reqwest::Client::new();
    let resp = client
        .post(endpoint)
        .header("Content-Type", "application/json")
        .body(payload.to_string())
        .send()
        .await;

    match resp {
        Ok(r) if r.status().as_u16() == 410 || r.status().as_u16() == 404 => {
            let _ = sqlx::query!("DELETE FROM push_subscriptions WHERE id = $1", sub_id)
                .execute(db)
                .await;
        }
        _ => {}
    }
    Ok(())
}
