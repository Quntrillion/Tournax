use crate::error::{unauthorized, AppError};
use crate::models::{fetch_user_sql, DbUser};
use crate::state::AppState;
use axum::{
    async_trait,
    extract::FromRequestParts,
    http::request::Parts,
};
use jsonwebtoken::{decode, Algorithm, DecodingKey, Validation};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Serialize, Deserialize)]
pub struct Claims {
    #[serde(rename = "userId")]
    pub user_id: i32,
    pub exp: usize,
}

pub fn verify_token(token: &str, secret: &str) -> Option<i32> {
    let mut validation = Validation::new(Algorithm::HS256);
    validation.validate_exp = true;
    match decode::<Claims>(
        token,
        &DecodingKey::from_secret(secret.as_bytes()),
        &validation,
    ) {
        Ok(data) => Some(data.claims.user_id),
        Err(_) => None,
    }
}

pub struct AuthUser(pub DbUser);
pub struct AdminUser(pub DbUser);

#[async_trait]
impl FromRequestParts<Arc<AppState>> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let auth_header = parts
            .headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| unauthorized("Unauthorized"))?;

        if !auth_header.starts_with("Bearer ") {
            return Err(unauthorized("Unauthorized"));
        }
        let token = &auth_header[7..];
        let user_id = verify_token(token, &state.jwt_secret)
            .ok_or_else(|| unauthorized("Invalid token"))?;

        let sql = format!("{} WHERE id = $1", fetch_user_sql());
        let user = sqlx::query_as::<_, DbUser>(&sql)
            .bind(user_id)
            .fetch_optional(&state.db)
            .await
            .map_err(|e| AppError::Sqlx(e))?
            .ok_or_else(|| unauthorized("User not found"))?;

        Ok(AuthUser(user))
    }
}

#[async_trait]
impl FromRequestParts<Arc<AppState>> for AdminUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let AuthUser(user) = AuthUser::from_request_parts(parts, state).await?;
        if user.role != "admin" {
            return Err(crate::error::forbidden("Admin access required"));
        }
        Ok(AdminUser(user))
    }
}
