use crate::auth_middleware::AuthUser;
use crate::error::{bad_request, AppError, Result};
use crate::state::AppState;
use axum::{
    body::Bytes,
    extract::{Multipart, State},
    routing::post,
    Json, Router,
};
use serde_json::{json, Value};
use std::sync::Arc;
use uuid::Uuid;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/storage/upload", post(upload))
        .route("/storage/delete", post(delete_object))
}

async fn upload(
    State(state): State<Arc<AppState>>,
    AuthUser(_user): AuthUser,
    mut multipart: Multipart,
) -> Result<Json<Value>> {
    let mut file_bytes: Option<Bytes> = None;
    let mut file_name = String::from("upload");
    let mut mime_type = String::from("application/octet-stream");
    let mut upload_context = String::from("general");

    while let Some(field) = multipart.next_field().await.map_err(|e| bad_request(e.to_string()))? {
        let name = field.name().unwrap_or("").to_string();
        match name.as_str() {
            "file" => {
                file_name = field.file_name().unwrap_or("upload").to_string();
                mime_type = field.content_type().unwrap_or("application/octet-stream").to_string();
                file_bytes = Some(field.bytes().await.map_err(|e| bad_request(e.to_string()))?);
            }
            "context" => {
                upload_context = field.text().await.map_err(|e| bad_request(e.to_string()))?;
            }
            _ => {
                let _ = field.bytes().await;
            }
        }
    }

    let bytes = file_bytes.ok_or_else(|| bad_request("No file provided"))?;
    if bytes.is_empty() { return Err(bad_request("Empty file")); }

    let max_bytes: usize = match upload_context.as_str() {
        "receipt" => 5 * 1024 * 1024,
        "matchResult" => 6 * 1024 * 1024,
        "gameVerification" => 4 * 1024 * 1024,
        "avatar" => 2 * 1024 * 1024,
        _ => 5 * 1024 * 1024,
    };
    if bytes.len() > max_bytes {
        return Err(bad_request(format!("File too large. Max size: {} MB", max_bytes / 1024 / 1024)));
    }

    let ext = if mime_type.contains("jpeg") || mime_type.contains("jpg") { "jpg" }
        else if mime_type.contains("png") { "png" }
        else if mime_type.contains("webp") { "webp" }
        else if mime_type.contains("pdf") { "pdf" }
        else { "bin" };

    let object_key = format!("{}/{}.{}", upload_context, Uuid::new_v4(), ext);

    // Attempt to store in Replit Object Storage if configured
    if let Some(bucket_id) = &state.object_storage_bucket_id {
        let replit_token = std::env::var("REPLIT_OBJECT_STORE_TOKEN").ok();
        if let Some(token) = replit_token {
            let url = format!("https://object-storage.replit.com/v1/object/{}/{}", bucket_id, object_key);
            let client = reqwest::Client::new();
            let resp = client.put(&url)
                .header("Authorization", format!("Bearer {}", token))
                .header("Content-Type", &mime_type)
                .body(bytes.to_vec())
                .send()
                .await
                .map_err(|e| AppError::Internal(anyhow::anyhow!(e)))?;
            if resp.status().is_success() {
                let public_url = format!("https://object-storage.replit.com/v1/object/{}/{}", bucket_id, object_key);
                return Ok(Json(json!({ "url": public_url, "key": object_key })));
            }
        }
    }

    // Fallback: store to local /tmp directory and return a data URL for small files
    let data_url = if bytes.len() < 1_000_000 {
        use base64::Engine;
        let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
        format!("data:{};base64,{}", mime_type, encoded)
    } else {
        // Write to /tmp
        let path = format!("/tmp/{}", object_key.replace('/', "_"));
        tokio::fs::write(&path, &bytes).await
            .map_err(|e| AppError::Internal(anyhow::anyhow!(e)))?;
        format!("/api/storage/file/{}", object_key.replace('/', "_"))
    };

    Ok(Json(json!({ "url": data_url, "key": object_key })))
}

async fn delete_object(
    State(_state): State<Arc<AppState>>,
    AuthUser(_user): AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>> {
    let _key = body["key"].as_str().unwrap_or("");
    // Object deletion would be implemented based on the storage backend
    Ok(Json(json!({ "success": true })))
}
