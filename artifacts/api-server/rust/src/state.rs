use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use socketioxide::SocketIo;
use sqlx::PgPool;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OtpEntry {
    pub otp: String,
    pub expiry: i64,
    pub attempts: u32,
    pub otp_type: String,
    pub pending_email: Option<String>,
    pub pending_password_hash: Option<String>,
    pub pending_referral_code: Option<String>,
}

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub jwt_secret: String,
    pub otp_store: Arc<DashMap<String, OtpEntry>>,
    pub io: Option<SocketIo>,
    pub gmail_user: Option<String>,
    pub gmail_pass: Option<String>,
    pub vapid_public_key: Option<String>,
    pub vapid_private_key: Option<String>,
    pub vapid_email: String,
    pub admin_upi_id: String,
    pub gemini_api_key: Option<String>,
    pub google_client_id: Option<String>,
    pub google_client_secret: Option<String>,
    pub app_url: Option<String>,
    pub replit_dev_domain: Option<String>,
    pub object_storage_bucket_id: Option<String>,
}

impl AppState {
    pub fn new(db: PgPool, jwt_secret: String) -> Self {
        Self {
            db,
            jwt_secret,
            otp_store: Arc::new(DashMap::new()),
            io: None,
            gmail_user: std::env::var("GMAIL_USER").ok(),
            gmail_pass: std::env::var("GMAIL_APP_PASSWORD").ok(),
            vapid_public_key: std::env::var("VAPID_PUBLIC_KEY").ok(),
            vapid_private_key: std::env::var("VAPID_PRIVATE_KEY").ok(),
            vapid_email: std::env::var("VAPID_EMAIL").unwrap_or_else(|_| "mailto:admin@tournax.app".into()),
            admin_upi_id: std::env::var("ADMIN_UPI_ID").unwrap_or_default(),
            gemini_api_key: std::env::var("GEMINI_API_KEY").ok(),
            google_client_id: std::env::var("GOOGLE_CLIENT_ID").ok(),
            google_client_secret: std::env::var("GOOGLE_CLIENT_SECRET").ok(),
            app_url: std::env::var("APP_URL").ok(),
            replit_dev_domain: std::env::var("REPLIT_DEV_DOMAIN").ok(),
            object_storage_bucket_id: std::env::var("DEFAULT_OBJECT_STORAGE_BUCKET_ID").ok(),
        }
    }

    pub fn with_io(mut self, io: SocketIo) -> Self {
        self.io = Some(io);
        self
    }

    pub fn get_app_base_url(&self) -> String {
        if let Some(url) = &self.app_url {
            return url.clone();
        }
        if let Some(domain) = &self.replit_dev_domain {
            return format!("https://{}", domain);
        }
        "http://localhost:3000".to_string()
    }

    pub fn emit(&self, event: &str, data: serde_json::Value) {
        if let Some(io) = &self.io {
            let _ = io.emit(event, data);
        }
    }

    pub fn emit_to_user(&self, user_id: i32, event: &str, data: serde_json::Value) {
        if let Some(io) = &self.io {
            let room = format!("user-{}", user_id);
            let _ = io.to(room).emit(event, data);
        }
    }
}
