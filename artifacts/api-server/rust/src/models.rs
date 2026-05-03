use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::FromRow;

#[derive(Debug, Clone, FromRow)]
pub struct DbUser {
    pub id: i32,
    pub email: String,
    pub password: Option<String>,
    pub name: Option<String>,
    pub handle: Option<String>,
    pub avatar: Option<String>,
    pub game: Option<String>,
    pub game_uid: Option<String>,
    pub role: String,
    pub balance: Option<f64>,
    pub silver_coins: Option<i32>,
    pub status: Option<String>,
    pub profile_setup: Option<bool>,
    pub followers_count: Option<i32>,
    pub following_count: Option<i32>,
    pub instagram: Option<String>,
    pub discord: Option<String>,
    pub x: Option<String>,
    pub youtube: Option<String>,
    pub twitch: Option<String>,
    pub referral_code: Option<String>,
    pub referral_bonus_until: Option<String>,
    pub paid_matches_played: Option<i32>,
    pub equipped_frame: Option<String>,
    pub equipped_badge: Option<String>,
    pub equipped_handle_color: Option<String>,
    pub is_esports_player: Option<bool>,
    pub trust_score: Option<i32>,
    pub trust_tier: Option<String>,
    pub host_rating_avg: Option<f64>,
    pub host_rating_count: Option<i32>,
    pub host_badge: Option<String>,
    pub bio: Option<String>,
    pub ingame_role: Option<String>,
    pub profile_animation: Option<String>,
    pub profile_color: Option<String>,
    pub game_ign: Option<String>,
    pub tournament_wins: Option<i32>,
    pub state: Option<String>,
    pub city: Option<String>,
    pub login_streak: Option<i32>,
    pub max_streak: Option<i32>,
    pub last_login_date: Option<String>,
    pub daily_task_date: Option<String>,
    pub daily_wins: Option<i32>,
    pub daily_paid_matches: Option<i32>,
    pub daily_tournament_wins: Option<i32>,
    pub daily_invite_shared: Option<i32>,
    pub google_id: Option<String>,
    pub recommended: Option<bool>,
    pub early_bird: Option<bool>,
    pub elo: Option<i32>,
    pub elo_tier: Option<String>,
}

pub fn today_str() -> String {
    Utc::now().format("%Y-%m-%d").to_string()
}

pub fn yesterday_str() -> String {
    (Utc::now() - chrono::Duration::days(1))
        .format("%Y-%m-%d")
        .to_string()
}

impl DbUser {
    pub fn serialize(&self) -> Value {
        let today = today_str();
        let referral_bonus_active = self
            .referral_bonus_until
            .as_deref()
            .map(|d| d >= today.as_str())
            .unwrap_or(false);
        serde_json::json!({
            "id": self.id,
            "email": self.email,
            "name": self.name,
            "handle": self.handle,
            "avatar": self.avatar.as_deref().unwrap_or("🔥"),
            "game": self.game,
            "gameUid": self.game_uid,
            "role": self.role,
            "balance": self.balance.unwrap_or(0.0),
            "silverCoins": self.silver_coins.unwrap_or(0),
            "status": self.status,
            "profileSetup": self.profile_setup.unwrap_or(false),
            "followersCount": self.followers_count.unwrap_or(0),
            "followingCount": self.following_count.unwrap_or(0),
            "instagram": self.instagram,
            "discord": self.discord,
            "x": self.x,
            "youtube": self.youtube,
            "twitch": self.twitch,
            "referralCode": self.referral_code,
            "referralBonusActive": referral_bonus_active,
            "referralBonusUntil": self.referral_bonus_until,
            "paidMatchesPlayed": self.paid_matches_played.unwrap_or(0),
            "equippedFrame": self.equipped_frame,
            "equippedBadge": self.equipped_badge,
            "equippedHandleColor": self.equipped_handle_color,
            "isEsportsPlayer": self.is_esports_player.unwrap_or(false),
            "trustScore": self.trust_score.unwrap_or(500),
            "trustTier": self.trust_tier.as_deref().unwrap_or("Trusted"),
            "hostRatingAvg": self.host_rating_avg.unwrap_or(0.0),
            "hostRatingCount": self.host_rating_count.unwrap_or(0),
            "hostBadge": self.host_badge.as_deref().unwrap_or("New Host"),
            "bio": self.bio,
            "ingameRole": self.ingame_role,
            "profileAnimation": self.profile_animation,
            "profileColor": self.profile_color,
            "gameIgn": self.game_ign,
            "tournamentWins": self.tournament_wins.unwrap_or(0),
            "state": self.state,
            "city": self.city,
            "loginStreak": self.login_streak.unwrap_or(0),
            "maxStreak": self.max_streak.unwrap_or(0),
        })
    }
}

pub fn fetch_user_sql() -> &'static str {
    r#"SELECT
        id, email, password, name, handle, avatar, game, game_uid, role,
        COALESCE(balance, 0)::float8 AS balance,
        silver_coins, status, profile_setup, followers_count, following_count,
        instagram, discord, x, youtube, twitch, referral_code, referral_bonus_until,
        paid_matches_played, equipped_frame, equipped_badge, equipped_handle_color,
        is_esports_player, trust_score, trust_tier,
        COALESCE(host_rating_avg, 0)::float8 AS host_rating_avg,
        host_rating_count, host_badge, bio, ingame_role, profile_animation,
        profile_color, game_ign, tournament_wins, state, city,
        login_streak, max_streak, last_login_date, daily_task_date,
        daily_wins, daily_paid_matches, daily_tournament_wins, daily_invite_shared,
        google_id, recommended, early_bird, elo, elo_tier
    FROM users"#
}

pub fn get_trust_tier(score: i32) -> &'static str {
    if score < 300 {
        "Risky"
    } else if score < 500 {
        "Beginner"
    } else if score < 700 {
        "Trusted"
    } else if score < 900 {
        "Veteran"
    } else {
        "Elite"
    }
}

pub fn get_host_badge(matches_hosted: i32, avg_rating: f64) -> &'static str {
    if matches_hosted < 5 {
        "New Host"
    } else if avg_rating < 3.0 {
        "Flagged Host"
    } else if matches_hosted >= 50 && avg_rating >= 4.8 {
        "Elite Organizer"
    } else if matches_hosted >= 20 && avg_rating >= 4.5 {
        "Trusted Organizer"
    } else if matches_hosted >= 5 && avg_rating >= 4.0 {
        "Verified Organizer"
    } else {
        "New Host"
    }
}

pub fn calc_elo_change(rank: i32, total: i32) -> i32 {
    if total <= 1 {
        return 0;
    }
    let percentile = 1.0 - (rank as f64 - 1.0) / (total as f64 - 1.0);
    let base: f64 = if percentile >= 0.9 {
        50.0
    } else if percentile >= 0.7 {
        30.0
    } else if percentile >= 0.5 {
        10.0
    } else if percentile >= 0.3 {
        -10.0
    } else if percentile >= 0.1 {
        -20.0
    } else {
        -30.0
    };
    base as i32
}

#[derive(Debug, Clone, FromRow)]
pub struct DbMatch {
    pub id: i32,
    pub code: String,
    pub game: String,
    pub mode: String,
    pub team_size: i32,
    pub entry_fee: Option<f64>,
    pub slots: i32,
    pub filled_slots: i32,
    pub host_id: i32,
    pub status: String,
    pub start_time: Option<DateTime<Utc>>,
    pub room_id: Option<String>,
    pub room_password: Option<String>,
    pub room_released: Option<bool>,
    pub description: Option<String>,
    pub thumbnail_image: Option<String>,
    pub showcase_prize_pool: Option<f64>,
    pub host_contribution: Option<f64>,
    pub host_stake: Option<f64>,
    pub host_commission_percent: Option<f64>,
    pub escrow_balance: Option<f64>,
    pub escrow_status: Option<String>,
    pub min_trust_score: Option<i32>,
    pub category: Option<String>,
    pub map: Option<String>,
    pub reward_distribution: Option<String>,
    pub is_esports_only: Option<bool>,
    pub stream_link: Option<String>,
    pub custom_rules: Option<String>,
    pub result_screenshot_urls: Option<String>,
    pub screenshot_uploaded_at: Option<DateTime<Utc>>,
    pub prize_distributed_at: Option<DateTime<Utc>>,
    pub group_id: Option<i32>,
    pub created_at: Option<DateTime<Utc>>,
    pub reminder_sent_at: Option<DateTime<Utc>>,
}

pub fn fetch_match_sql() -> &'static str {
    r#"SELECT
        id, code, game, mode, team_size,
        COALESCE(entry_fee, 0)::float8 AS entry_fee,
        slots, filled_slots, host_id, status, start_time,
        room_id, room_password, room_released, description, thumbnail_image,
        COALESCE(showcase_prize_pool, 0)::float8 AS showcase_prize_pool,
        COALESCE(host_contribution, 0)::float8 AS host_contribution,
        COALESCE(host_stake, 0)::float8 AS host_stake,
        COALESCE(host_commission_percent, 10)::float8 AS host_commission_percent,
        COALESCE(escrow_balance, 0)::float8 AS escrow_balance,
        escrow_status, min_trust_score, category, map,
        reward_distribution, is_esports_only, stream_link, custom_rules,
        result_screenshot_urls, screenshot_uploaded_at, prize_distributed_at,
        group_id, created_at, reminder_sent_at
    FROM matches"#
}
