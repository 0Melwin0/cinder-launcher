//! Asset indexes (`assets/indexes/<id>.json`) and their objects.

use serde::Deserialize;
use std::collections::HashMap;

pub const RESOURCES_BASE: &str = "https://resources.download.minecraft.net/";

#[derive(Clone, Debug, Deserialize)]
pub struct AssetIndex {
    pub objects: HashMap<String, AssetObject>,
    /// Pre-1.6 layout: assets copied to `<game>/resources` at launch.
    #[serde(default)]
    pub map_to_resources: bool,
    /// 1.6–1.7.2 layout: assets copied to `assets/virtual/<id>` at launch.
    #[serde(rename = "virtual", default)]
    pub is_virtual: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct AssetObject {
    pub hash: String,
    pub size: u64,
}

impl AssetObject {
    /// `ab/abcdef…`, relative to both `assets/objects/` and the resources CDN.
    pub fn rel_path(&self) -> String {
        format!("{}/{}", &self.hash[..2], self.hash)
    }

    pub fn url(&self) -> String {
        format!("{RESOURCES_BASE}{}", self.rel_path())
    }
}

impl AssetIndex {
    /// Unique objects (many names can share one hash).
    pub fn unique_objects(&self) -> Vec<&AssetObject> {
        let mut seen = std::collections::HashSet::new();
        self.objects
            .values()
            .filter(|o| o.hash.len() == 40 && seen.insert(o.hash.as_str()))
            .collect()
    }
}
