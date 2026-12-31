//! Réglages de l'utilisateur, gardés dans `%APPDATA%\Rustoff\config.json`.

use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io, path::PathBuf};

/// Ce que Rustoff fait d'une application pendant un nettoyage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rule {
    /// Ne jamais y toucher.
    Keep,
    /// Rendre la RAM qu'elle n'utilise pas, sans la fermer.
    #[default]
    Trim,
    /// La fermer.
    Close,
}

impl Rule {
    pub fn index(self) -> i32 {
        match self {
            Rule::Keep => 0,
            Rule::Trim => 1,
            Rule::Close => 2,
        }
    }
    pub fn from_index(i: i32) -> Self {
        match i {
            0 => Rule::Keep,
            2 => Rule::Close,
            _ => Rule::Trim,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Règles par chemin d'exécutable, en minuscules. `Trim` n'est pas enregistré.
    pub rules: BTreeMap<String, Rule>,
    pub clean_on_game: bool,
    pub clean_on_threshold: bool,
    pub threshold_percent: u32,
    pub purge_cache: bool,
    pub close_to_tray: bool,
    pub auto_update: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            rules: BTreeMap::new(),
            clean_on_game: true,
            clean_on_threshold: false,
            threshold_percent: 85,
            purge_cache: false,
            close_to_tray: true,
            auto_update: true,
        }
    }
}

impl Config {
    fn path() -> Option<PathBuf> {
        Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Rustoff").join("config.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::path() else { return Self::default() };
        let Ok(text) = fs::read_to_string(&path) else { return Self::default() };
        let mut config: Self = serde_json::from_str(&text).unwrap_or_else(|_| {
            // Un fichier illisible est mis de côté, pas écrasé.
            let _ = fs::rename(&path, path.with_extension("json.illisible"));
            Self::default()
        });
        config.threshold_percent = config.threshold_percent.clamp(50, 95);
        config
    }

    pub fn save(&self) -> io::Result<()> {
        let path = Self::path().ok_or(io::ErrorKind::NotFound)?;
        fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(tmp, path)
    }

    pub fn rule(&self, key: &str) -> Rule {
        self.rules.get(key).copied().unwrap_or_default()
    }

    pub fn set_rule(&mut self, key: &str, rule: Rule) {
        if rule == Rule::default() {
            self.rules.remove(key);
        } else {
            self.rules.insert(key.to_owned(), rule);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_rule_is_not_stored() {
        let mut c = Config::default();
        c.set_rule("a.exe", Rule::Close);
        assert_eq!(c.rule("a.exe"), Rule::Close);
        c.set_rule("a.exe", Rule::Trim);
        assert!(c.rules.is_empty());
    }

    #[test]
    fn missing_fields_take_defaults() {
        let c: Config = serde_json::from_str(r#"{"rules":{"x":"close"}}"#).unwrap();
        assert_eq!(c.rule("x"), Rule::Close);
        assert_eq!(c.threshold_percent, 85);
        assert!(c.clean_on_game && c.auto_update);
    }
}
