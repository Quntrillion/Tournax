use crate::auth_middleware::AuthUser;
use crate::error::{bad_request, forbidden, not_found, Result};
use crate::state::AppState;
use axum::{
    extract::{Path, Query, State},
    routing::{delete, get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

const POST_COST_SILVER: i32 = 10;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/posts", get(list_posts).post(create_post))
        .route("/posts/:id", get(get_post).delete(delete_post))
        .route("/posts/:id/like", post(like_post).delete(unlike_post))
        .route("/posts/:id/comments", get(get_comments).post(add_comment))
        .route("/posts/:id/comments/:cid", delete(delete_comment))
}

#[derive(Deserialize)]
struct PostsQuery {
    limit: Option<i32>,
    offset: Option<i32>,
    #[serde(rename = "userId")]
    user_id: Option<i32>,
}

async fn enrich_post(state: &AppState, post_id: i32, current_user_id: i32, post_data: Value) -> Value {
    let likes_count = sqlx::query!(
        "SELECT COUNT(*) as cnt FROM post_likes WHERE post_id = $1",
        post_id
    )
    .fetch_one(&state.db)
    .await
    .ok()
    .and_then(|r| r.cnt)
    .unwrap_or(0);

    let comments_count = sqlx::query!(
        "SELECT COUNT(*) as cnt FROM post_comments WHERE post_id = $1",
        post_id
    )
    .fetch_one(&state.db)
    .await
    .ok()
    .and_then(|r| r.cnt)
    .unwrap_or(0);

    let is_liked = sqlx::query!(
        "SELECT id FROM post_likes WHERE post_id = $1 AND user_id = $2",
        post_id,
        current_user_id
    )
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten()
    .is_some();

    let mut v = post_data;
    v["likesCount"] = json!(likes_count);
    v["commentsCount"] = json!(comments_count);
    v["isLiked"] = json!(is_liked);
    v
}

async fn list_posts(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Query(q): Query<PostsQuery>,
) -> Result<Json<Value>> {
    let limit = q.limit.unwrap_or(20).min(50);
    let offset = q.offset.unwrap_or(0);

    let rows = if let Some(uid) = q.user_id {
        sqlx::query!(
            r#"SELECT p.id, p.caption, p.media_url, p.media_type, p.created_at,
               u.id as user_id, u.name, u.handle, u.avatar
               FROM posts p LEFT JOIN users u ON u.id = p.user_id
               WHERE p.user_id = $1 ORDER BY p.created_at DESC LIMIT $2 OFFSET $3"#,
            uid, limit as i64, offset as i64
        )
        .fetch_all(&state.db)
        .await?
    } else {
        sqlx::query!(
            r#"SELECT p.id, p.caption, p.media_url, p.media_type, p.created_at,
               u.id as user_id, u.name, u.handle, u.avatar
               FROM posts p LEFT JOIN users u ON u.id = p.user_id
               ORDER BY p.created_at DESC LIMIT $1 OFFSET $2"#,
            limit as i64, offset as i64
        )
        .fetch_all(&state.db)
        .await?
    };

    let mut result = Vec::new();
    for row in &rows {
        let base = json!({
            "id": row.id,
            "caption": row.caption,
            "mediaUrl": row.media_url,
            "mediaType": row.media_type,
            "createdAt": row.created_at.map(|d| d.to_rfc3339()),
            "userId": row.user_id,
            "userName": row.name,
            "userHandle": row.handle,
            "userAvatar": row.avatar.as_deref().unwrap_or("🔥"),
        });
        result.push(enrich_post(&state, row.id, user.id, base).await);
    }
    Ok(Json(json!(result)))
}

#[derive(Deserialize)]
struct CreatePostBody {
    caption: Option<String>,
    #[serde(rename = "mediaUrl")]
    media_url: Option<String>,
    #[serde(rename = "mediaType")]
    media_type: Option<String>,
}

async fn create_post(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Json(body): Json<CreatePostBody>,
) -> Result<Json<Value>> {
    let media_url = body.media_url.filter(|s| !s.is_empty());
    let caption = body.caption.as_deref().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());

    if media_url.is_none() && caption.is_none() {
        return Err(bad_request("Caption or media required"));
    }

    // Deduct silver coins
    let result = sqlx::query!(
        "UPDATE users SET silver_coins = silver_coins - $1 WHERE id = $2 AND silver_coins >= $1 RETURNING id",
        POST_COST_SILVER,
        user.id
    )
    .fetch_optional(&state.db)
    .await?;
    if result.is_none() {
        return Err(bad_request(format!("You need {} Silver Coins to post", POST_COST_SILVER)));
    }

    let post = sqlx::query!(
        "INSERT INTO posts (user_id, caption, media_url, media_type) VALUES ($1, $2, $3, $4) RETURNING id, created_at",
        user.id, caption, media_url, body.media_type
    )
    .fetch_one(&state.db)
    .await?;

    // Extract and save mentions
    if let Some(ref cap) = body.caption {
        let re = regex::Regex::new(r"@([a-zA-Z0-9_]+)").unwrap();
        for caps in re.captures_iter(cap) {
            if let Some(handle) = caps.get(1) {
                let mentioned = sqlx::query!("SELECT id FROM users WHERE LOWER(handle) = LOWER($1)", handle.as_str())
                    .fetch_optional(&state.db)
                    .await
                    .ok()
                    .flatten();
                if let Some(m) = mentioned {
                    let _ = sqlx::query!("INSERT INTO post_mentions (post_id, mentioned_user_id) VALUES ($1, $2)", post.id, m.id)
                        .execute(&state.db).await;
                }
            }
        }
    }

    let base = json!({
        "id": post.id,
        "caption": body.caption,
        "mediaUrl": media_url,
        "mediaType": body.media_type,
        "createdAt": post.created_at.map(|d| d.to_rfc3339()),
        "userId": user.id,
        "userName": user.name,
        "userHandle": user.handle,
        "userAvatar": user.avatar.as_deref().unwrap_or("🔥"),
    });
    Ok(Json(enrich_post(&state, post.id, user.id, base).await))
}

async fn get_post(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let row = sqlx::query!(
        r#"SELECT p.id, p.caption, p.media_url, p.media_type, p.created_at,
           u.id as user_id, u.name, u.handle, u.avatar
           FROM posts p LEFT JOIN users u ON u.id = p.user_id WHERE p.id = $1"#,
        id
    )
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| not_found("Post not found"))?;
    let base = json!({
        "id": row.id,
        "caption": row.caption,
        "mediaUrl": row.media_url,
        "mediaType": row.media_type,
        "createdAt": row.created_at.map(|d| d.to_rfc3339()),
        "userId": row.user_id,
        "userName": row.name,
        "userHandle": row.handle,
        "userAvatar": row.avatar.as_deref().unwrap_or("🔥"),
    });
    Ok(Json(enrich_post(&state, id, user.id, base).await))
}

async fn delete_post(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let post = sqlx::query!("SELECT user_id FROM posts WHERE id = $1", id)
        .fetch_optional(&state.db).await?
        .ok_or_else(|| not_found("Post not found"))?;
    if post.user_id != Some(user.id) && user.role != "admin" {
        return Err(forbidden("Not authorized"));
    }
    sqlx::query!("DELETE FROM post_likes WHERE post_id = $1", id).execute(&state.db).await?;
    sqlx::query!("DELETE FROM post_comments WHERE post_id = $1", id).execute(&state.db).await?;
    sqlx::query!("DELETE FROM post_mentions WHERE post_id = $1", id).execute(&state.db).await?;
    sqlx::query!("DELETE FROM posts WHERE id = $1", id).execute(&state.db).await?;
    Ok(Json(json!({ "success": true })))
}

async fn like_post(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let _ = sqlx::query!("INSERT INTO post_likes (post_id, user_id) VALUES ($1, $2) ON CONFLICT DO NOTHING", id, user.id)
        .execute(&state.db).await;
    let cnt = sqlx::query!("SELECT COUNT(*) as cnt FROM post_likes WHERE post_id = $1", id)
        .fetch_one(&state.db).await?.cnt.unwrap_or(0);
    Ok(Json(json!({ "success": true, "likesCount": cnt })))
}

async fn unlike_post(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    sqlx::query!("DELETE FROM post_likes WHERE post_id = $1 AND user_id = $2", id, user.id)
        .execute(&state.db).await?;
    let cnt = sqlx::query!("SELECT COUNT(*) as cnt FROM post_likes WHERE post_id = $1", id)
        .fetch_one(&state.db).await?.cnt.unwrap_or(0);
    Ok(Json(json!({ "success": true, "likesCount": cnt })))
}

async fn get_comments(
    State(state): State<Arc<AppState>>,
    _auth: AuthUser,
    Path(id): Path<i32>,
) -> Result<Json<Value>> {
    let comments = sqlx::query!(
        r#"SELECT c.id, c.content, c.created_at, u.id as user_id, u.name, u.handle, u.avatar
           FROM post_comments c LEFT JOIN users u ON u.id = c.user_id
           WHERE c.post_id = $1 ORDER BY c.created_at ASC"#,
        id
    )
    .fetch_all(&state.db)
    .await?;
    let result: Vec<Value> = comments.iter().map(|c| json!({
        "id": c.id,
        "content": c.content,
        "createdAt": c.created_at.map(|d| d.to_rfc3339()),
        "userId": c.user_id,
        "userName": c.name,
        "userHandle": c.handle,
        "userAvatar": c.avatar.as_deref().unwrap_or("🔥"),
    })).collect();
    Ok(Json(json!(result)))
}

#[derive(Deserialize)]
struct CommentBody {
    content: Option<String>,
}

async fn add_comment(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path(id): Path<i32>,
    Json(body): Json<CommentBody>,
) -> Result<Json<Value>> {
    let content = body.content.as_deref().map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| bad_request("Comment content required"))?;
    let c = sqlx::query!(
        "INSERT INTO post_comments (post_id, user_id, content) VALUES ($1, $2, $3) RETURNING id, created_at",
        id, user.id, content
    )
    .fetch_one(&state.db).await?;
    Ok(Json(json!({
        "id": c.id,
        "content": content,
        "createdAt": c.created_at.map(|d| d.to_rfc3339()),
        "userId": user.id,
        "userName": user.name,
        "userHandle": user.handle,
        "userAvatar": user.avatar.as_deref().unwrap_or("🔥"),
    })))
}

async fn delete_comment(
    State(state): State<Arc<AppState>>,
    AuthUser(user): AuthUser,
    Path((post_id, cid)): Path<(i32, i32)>,
) -> Result<Json<Value>> {
    let c = sqlx::query!("SELECT user_id FROM post_comments WHERE id = $1 AND post_id = $2", cid, post_id)
        .fetch_optional(&state.db).await?
        .ok_or_else(|| not_found("Comment not found"))?;
    if c.user_id != Some(user.id) && user.role != "admin" {
        return Err(forbidden("Not authorized"));
    }
    sqlx::query!("DELETE FROM post_comments WHERE id = $1", cid).execute(&state.db).await?;
    Ok(Json(json!({ "success": true })))
}
