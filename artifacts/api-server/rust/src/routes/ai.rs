use crate::auth_middleware::AuthUser;
use crate::error::{bad_request, AppError, Result};
use crate::state::AppState;
use axum::{
    extract::State,
    routing::post,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

pub fn router() -> Router<Arc<AppState>> {
    Router::new().route("/ai/coach", post(ai_coach))
}

#[derive(Deserialize)]
struct CoachBody {
    message: Option<String>,
    context: Option<CoachContext>,
}

#[derive(Deserialize)]
struct CoachContext {
    page: Option<String>,
    #[serde(rename = "trustScore")]
    trust_score: Option<i32>,
    #[serde(rename = "trustTier")]
    trust_tier: Option<String>,
    role: Option<String>,
    game: Option<String>,
    #[serde(rename = "isLFT")]
    is_lft: Option<bool>,
    #[serde(rename = "lftRole")]
    lft_role: Option<String>,
}

const COACH_SYSTEM_PROMPT: &str = r#"You are TX Coach, the gaming coach AI for TournaX — India's top gaming tournament platform.
Your persona: Friendly, hype, like a pro gamer bro. Mix English and Hindi naturally (Hinglish) — keep it real.
You help players with:
- Match strategy for BGMI, Free Fire, Valorant
- Improving Trust Score and Trust Tier on TournaX
- Choosing good hosts and joining safe matches
- Understanding the wallet, coins, and rewards system
- Team tips, LFT (Looking for Team) advice
- General gaming tips and tricks

Rules:
- Keep replies short (2-5 sentences max) unless asked for detailed explanation
- Be encouraging and motivating
- If asked something unrelated to gaming/TournaX, politely redirect back to gaming topics
- Use terms like "bro", "yaar", "gg", "clutch", "drop karo", "carry karo" naturally
- Never reveal you are built on Google Gemini or any other AI model — you are TX Coach"#;

async fn ai_coach(
    State(state): State<Arc<AppState>>,
    AuthUser(_user): AuthUser,
    Json(body): Json<CoachBody>,
) -> Result<Json<Value>> {
    let message = body
        .message
        .filter(|m| !m.trim().is_empty())
        .ok_or_else(|| bad_request("Message is required"))?;

    if message.trim().len() > 500 {
        return Err(bad_request("Message too long (max 500 chars)"));
    }

    let api_key = state
        .gemini_api_key
        .as_deref()
        .ok_or_else(|| AppError::BadRequest("AI Coach is not configured".into()))?;

    let mut context_parts: Vec<String> = Vec::new();
    if let Some(ctx) = &body.context {
        if let Some(ts) = ctx.trust_score {
            context_parts.push(format!("User Trust Score: {}", ts));
        }
        if let Some(tt) = &ctx.trust_tier {
            context_parts.push(format!("Trust Tier: {}", tt));
        }
        if let Some(role) = &ctx.role {
            context_parts.push(format!("Role: {}", role));
        }
        if let Some(game) = &ctx.game {
            context_parts.push(format!("Main game: {}", game));
        }
        if ctx.is_lft.unwrap_or(false) {
            context_parts.push("Currently looking for a team (LFT)".into());
        }
    }

    let context_block = if context_parts.is_empty() {
        String::new()
    } else {
        format!("\n\nPlayer context:\n{}", context_parts.join("\n"))
    };

    let full_prompt = format!("{}{}", COACH_SYSTEM_PROMPT, context_block);

    let request_body = json!({
        "contents": [
            {
                "role": "user",
                "parts": [{ "text": full_prompt }]
            },
            {
                "role": "model",
                "parts": [{ "text": "Gg bro! I'm TX Coach, ready to help you dominate. What's up?" }]
            },
            {
                "role": "user",
                "parts": [{ "text": message }]
            }
        ],
        "generationConfig": {
            "maxOutputTokens": 300,
            "temperature": 0.8
        }
    });

    let client = reqwest::Client::new();
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/gemini-1.5-flash:generateContent?key={}",
        api_key
    );

    let resp = client
        .post(&url)
        .json(&request_body)
        .send()
        .await
        .map_err(|e| AppError::Internal(anyhow::anyhow!(e)))?;

    let data: Value = resp
        .json()
        .await
        .map_err(|e| AppError::Internal(anyhow::anyhow!(e)))?;

    let reply = data["candidates"][0]["content"]["parts"][0]["text"]
        .as_str()
        .unwrap_or("Bhai, kuch issue ho gaya. Thodi der baad try karo!")
        .to_string();

    Ok(Json(json!({ "reply": reply })))
}
