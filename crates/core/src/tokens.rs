use serde::{Deserialize, Serialize};

pub const JSON: &str = include_str!("../../../design/tokens.json");

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Tokens {
    pub merge: f32,
    pub bezel: f32,
    pub thickness: f32,
    pub frost_bar: f32,
    pub frost_panel: f32,
    pub tint: f32,
    pub saturation: f32,
    pub spring_stiffness: f32,
    pub spring_damping: f32,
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
