mod auth_middleware;
mod email;
mod error;
mod models;
mod notify;
mod routes;
mod state;
mod store_items;

use axum::Router;
use socketioxide::{extract::SocketRef, SocketIo};
use sqlx::postgres::PgPoolOptions;
use state::AppState;
use std::sync::Arc;
use tower_http::cors::{Any, CorsLayer};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

#[tokio::main]
async fn main() {
    // Load .env if present
    let _ = std::fs::read_to_string(".env").ok().map(|contents| {
        for line in contents.lines() {
            if let Some((k, v)) = line.split_once('=') {
                let k = k.trim();
                let v = v.trim().trim_matches('"');
                if !k.starts_with('#') && std::env::var(k).is_err() {
                    std::env::set_var(k, v);
                }
            }
        }
    });

    tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with(tracing_subscriber::fmt::layer())
        .init();

    let database_url = std::env::var("DATABASE_URL").expect("DATABASE_URL must be set");
    let jwt_secret = std::env::var("JWT_SECRET").unwrap_or_else(|_| "tournax-super-secret-jwt-key-2024".to_string());
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3001);

    let db = PgPoolOptions::new()
        .max_connections(20)
        .connect(&database_url)
        .await
        .expect("Failed to connect to database");

    tracing::info!("Connected to PostgreSQL");

    // Socket.IO setup
    let (socket_layer, io) = SocketIo::new_layer();
    io.ns("/", |socket: SocketRef| {
        tracing::info!("Socket.IO client connected: {}", socket.id);

        socket.on("join-room", |socket: SocketRef, axum::extract::State(()): axum::extract::State<()>| async move {});

        socket.on("join-user-room", move |socket: SocketRef, data: socketioxide::extract::Data<serde_json::Value>| async move {
            if let Some(user_id) = data.0.as_i64() {
                let _ = socket.join(format!("user-{}", user_id));
            }
        });

        socket.on_disconnect(|socket: SocketRef| async move {
            tracing::info!("Socket.IO client disconnected: {}", socket.id);
        });
    });

    let app_state = Arc::new(AppState::new(db.clone(), jwt_secret).with_io(io));

    // Background jobs
    let state_bg = app_state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(tokio::time::Duration::from_secs(300)); // 5 min
        loop {
            interval.tick().await;
            run_match_reminders(&state_bg).await;
        }
    });

    let state_cleanup = app_state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(tokio::time::Duration::from_secs(6 * 3600)); // 6 hours
        loop {
            interval.tick().await;
            run_message_cleanup(&state_cleanup).await;
        }
    });

    let state_otp_cleanup = app_state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(tokio::time::Duration::from_secs(600)); // 10 min
        loop {
            interval.tick().await;
            let now = chrono::Utc::now().timestamp_millis();
            state_otp_cleanup.otp_store.retain(|_, v| v.expiry > now);
        }
    });

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let api_router = routes::create_router(app_state);
    let app = Router::new()
        .nest("/api", api_router)
        .layer(socket_layer)
        .layer(cors);

    let addr = format!("0.0.0.0:{}", port);
    tracing::info!("TournaX Rust API starting on {}", addr);
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

async fn run_match_reminders(state: &AppState) {
    let now = chrono::Utc::now();
    let one_hour_later = now + chrono::Duration::hours(1);
    let thirty_min_later = now + chrono::Duration::minutes(30);

    let matches = sqlx::query!(
        "SELECT id, code, start_time FROM matches WHERE status = 'upcoming' AND start_time IS NOT NULL AND (reminder_sent_at IS NULL OR reminder_sent_at < $1)",
        now - chrono::Duration::hours(2)
    )
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();

    for m in matches {
        let start = match m.start_time { Some(t) => t, None => continue };
        let diff = (start - now).num_minutes();
        if diff < 0 || diff > 60 { continue; }

        let label = if diff <= 30 { "30 minutes" } else { "1 hour" };
        let participants = sqlx::query!("SELECT user_id FROM match_participants WHERE match_id = $1", m.id)
            .fetch_all(&state.db)
            .await
            .unwrap_or_default();

        let msg = format!("⏰ Match {} starts in {}! Get ready.", m.code, label);
        for p in participants {
            let state_clone = state.clone();
            let msg_clone = msg.clone();
            let match_id = m.id;
            tokio::spawn(async move {
                notify::notify(&state_clone, p.user_id, "match_reminder", &msg_clone, Some(&format!("/matches/{}", match_id))).await;
            });
        }
        let _ = sqlx::query!("UPDATE matches SET reminder_sent_at = $1 WHERE id = $2", now, m.id)
            .execute(&state.db)
            .await;
    }
}

async fn run_message_cleanup(state: &AppState) {
    tracing::info!("Running message cleanup job");
    let groups = sqlx::query!("SELECT id, message_retention_days FROM groups")
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();

    for g in groups {
        let retention = g.message_retention_days.unwrap_or(3);
        let cutoff = chrono::Utc::now() - chrono::Duration::days(retention as i64);
        let _ = sqlx::query!(
            "DELETE FROM group_messages WHERE group_id = $1 AND created_at < $2",
            g.id, cutoff
        )
        .execute(&state.db)
        .await;
    }
}
