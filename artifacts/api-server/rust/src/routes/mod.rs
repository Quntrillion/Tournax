pub mod admin;
pub mod ai;
pub mod auctions;
pub mod auth;
pub mod games;
pub mod groups;
pub mod health;
pub mod leaderboard;
pub mod matches;
pub mod posts;
pub mod push;
pub mod referral;
pub mod storage;
pub mod store;
pub mod users;
pub mod wallet;

use crate::state::AppState;
use axum::Router;
use std::sync::Arc;

pub fn create_router(state: Arc<AppState>) -> Router {
    Router::new()
        .merge(health::router())
        .merge(auth::router())
        .merge(games::router())
        .merge(referral::router())
        .merge(push::router())
        .merge(ai::router())
        .merge(leaderboard::router())
        .merge(wallet::router())
        .merge(store::router())
        .merge(auctions::router())
        .merge(matches::router())
        .merge(users::router())
        .merge(admin::router())
        .merge(groups::router())
        .merge(posts::router())
        .merge(storage::router())
        .with_state(state)
}
