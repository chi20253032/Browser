use serde::{Deserialize, Serialize};

pub const JSON: &str = include_str!("../../../design/tokens.json");

/// Measured on the glass of iOS 26 by scripts/measure.py; lengths in points.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Tokens {
    pub merge: f32,
    /// How far inwards the rim looks, and how quickly that fades with depth.
    pub bend: f32,
    pub bend_depth: f32,
    /// Standard deviations of the blur behind small and large glass.
    pub blur_small: f32,
    pub blur_large: f32,
    pub spring_stiffness: f32,
    pub spring_damping: f32,
    pub press_stiffness: f32,
    pub press_damping: f32,
    pub release_stiffness: f32,
    pub release_damping: f32,
    /// How much longer a held button gets.
    pub press_grow: f32,
    pub accent: [f32; 3],
    pub bar_height: f32,
    pub compact_height: f32,
    pub margin: f32,
    pub panel_radius: f32,
}

impl Default for Tokens {
    fn default() -> Self {
        serde_json::from_str(JSON).expect("design/tokens.json is checked by the tests")
    }
}
