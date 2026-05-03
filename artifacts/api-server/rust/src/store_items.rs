use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CosmeticItem {
    pub id: &'static str,
    pub category: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub emoji: &'static str,
    pub cost: i32,
    #[serde(rename = "cssValue")]
    pub css_value: &'static str,
}

pub fn get_store_items() -> Vec<CosmeticItem> {
    vec![
        CosmeticItem { id: "ticket-pack-esports", category: "ticket_pack", name: "Esports Ticket Pack", description: "50 Esports tickets for competitive players", emoji: "🎫", cost: 99, css_value: "bg-gradient-to-r from-yellow-500 to-orange-500 text-white" },
        CosmeticItem { id: "frame-fire",    category: "frame", name: "Fire Ring",    description: "Burn bright with a blazing orange frame",    emoji: "🔥", cost: 50,  css_value: "ring-2 ring-orange-500 ring-offset-2 ring-offset-background" },
        CosmeticItem { id: "frame-galaxy",  category: "frame", name: "Galaxy Ring",  description: "Mysterious cosmic purple-blue border",        emoji: "🌌", cost: 80,  css_value: "ring-2 ring-purple-500 ring-offset-2 ring-offset-background" },
        CosmeticItem { id: "frame-gold",    category: "frame", name: "Gold Ring",    description: "Show off your status with gleaming gold",     emoji: "✨", cost: 100, css_value: "ring-2 ring-amber-400 ring-offset-2 ring-offset-background" },
        CosmeticItem { id: "frame-neon",    category: "frame", name: "Neon Ring",    description: "Electric cyan glow that stands out",          emoji: "⚡", cost: 120, css_value: "ring-2 ring-cyan-400 ring-offset-2 ring-offset-background" },
        CosmeticItem { id: "frame-legend",  category: "frame", name: "Legend Aura",  description: "Red champion aura for true legends",         emoji: "👑", cost: 200, css_value: "ring-2 ring-red-500 ring-offset-2 ring-offset-background shadow-[0_0_12px_2px_rgba(239,68,68,0.5)]" },
        CosmeticItem { id: "badge-warrior",  category: "badge", name: "Warrior",  description: "For those who never back down",           emoji: "⚔️", cost: 30,  css_value: "⚔️" },
        CosmeticItem { id: "badge-ghost",    category: "badge", name: "Ghost",    description: "Silent, deadly — impossible to catch",    emoji: "👻", cost: 40,  css_value: "👻" },
        CosmeticItem { id: "badge-champion", category: "badge", name: "Champion", description: "Proven winner across multiple tourneys",  emoji: "🏆", cost: 60,  css_value: "🏆" },
        CosmeticItem { id: "badge-dragon",   category: "badge", name: "Dragon",   description: "Rare prestige badge for elite players",   emoji: "🐲", cost: 80,  css_value: "🐲" },
        CosmeticItem { id: "badge-legend",   category: "badge", name: "Legend",   description: "The highest badge — for the chosen few",  emoji: "👑", cost: 100, css_value: "👑" },
        CosmeticItem { id: "color-purple", category: "handle_color", name: "Purple",  description: "Vibrant royal purple handle",        emoji: "💜", cost: 40,  css_value: "text-purple-400" },
        CosmeticItem { id: "color-red",    category: "handle_color", name: "Red",     description: "Bold danger-red handle",             emoji: "❤️", cost: 50,  css_value: "text-red-400" },
        CosmeticItem { id: "color-green",  category: "handle_color", name: "Green",   description: "Toxic neon-green handle",            emoji: "💚", cost: 50,  css_value: "text-green-400" },
        CosmeticItem { id: "color-cyan",   category: "handle_color", name: "Cyan",    description: "Ice-cold electric cyan handle",      emoji: "🩵", cost: 60,  css_value: "text-cyan-400" },
        CosmeticItem { id: "color-gold",   category: "handle_color", name: "Gold",    description: "Prestigious gold handle color",      emoji: "💛", cost: 70,  css_value: "text-amber-400" },
        CosmeticItem { id: "banner-rainfall",   category: "banner_animation", name: "Rain",            description: "Realistic water rain drops falling across your banner", emoji: "🌧️", cost: 90,  css_value: "rainfall" },
        CosmeticItem { id: "banner-firestorm",  category: "banner_animation", name: "Firestorm",       description: "Blazing fire waves and ember particles for your banner", emoji: "🔥", cost: 120, css_value: "firestorm" },
        CosmeticItem { id: "banner-star-night", category: "banner_animation", name: "Starry Snowfall", description: "Galaxy night sky with drifting snow and stars",           emoji: "🌌", cost: 140, css_value: "star-night" },
        CosmeticItem { id: "banner-night-stars",category: "banner_animation", name: "Night Stars",     description: "Deep night sky with twinkling stars shimmering across your banner", emoji: "⭐", cost: 150, css_value: "night-stars" },
        CosmeticItem { id: "banner-dragon-sky", category: "banner_animation", name: "Dragon Sky",      description: "Flying dragon silhouette across a stormy sky",             emoji: "🐉", cost: 160, css_value: "dragon-sky" },
        CosmeticItem { id: "banner-samurai-wave",category: "banner_animation", name: "Samurai Wave",   description: "Samurai spirit with flowing wave energy and katana trails", emoji: "🥷", cost: 170, css_value: "samurai-wave" },
        CosmeticItem { id: "banner-neon-grid",   category: "banner_animation", name: "Neon Grid",      description: "Retro neon cyber grid with fast-moving light lines",       emoji: "🟪", cost: 150, css_value: "neon-grid" },
        CosmeticItem { id: "banner-vortex",      category: "banner_animation", name: "Vortex Rush",    description: "Spinning energy vortex with high-speed gaming motion",     emoji: "🌀", cost: 180, css_value: "vortex" },
        CosmeticItem { id: "banner-lightning",   category: "banner_animation", name: "Lightning Storm", description: "Storm clouds with electric lightning flashes",             emoji: "⚡", cost: 175, css_value: "lightning" },
        CosmeticItem { id: "banner-aurora",      category: "banner_animation", name: "Aurora Drift",   description: "Northern lights drifting across the sky",                 emoji: "🌈", cost: 165, css_value: "aurora" },
        CosmeticItem { id: "banner-void",        category: "banner_animation", name: "Void Portal",    description: "Dark sci-fi portal with glowing edges",                   emoji: "🕳️", cost: 190, css_value: "void" },
        CosmeticItem { id: "banner-synthwave",   category: "banner_animation", name: "Synthwave",      description: "80s synthwave skyline with neon sunset motion",           emoji: "🌃", cost: 155, css_value: "synthwave" },
    ]
}
