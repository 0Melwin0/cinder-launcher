//! Mojang `rules` evaluation (OS, architecture, feature flags).

use serde::Deserialize;
use std::collections::HashMap;

#[derive(Clone, Debug, Deserialize)]
pub struct Rule {
    pub action: RuleAction,
    #[serde(default)]
    pub os: Option<OsRule>,
    #[serde(default)]
    pub features: Option<HashMap<String, bool>>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RuleAction {
    Allow,
    Disallow,
}

#[derive(Clone, Debug, Deserialize)]
pub struct OsRule {
    pub name: Option<String>,
    pub version: Option<String>,
    pub arch: Option<String>,
}

/// The platform and feature set rules are evaluated against.
#[derive(Clone, Debug)]
pub struct Environment {
    /// `windows`, `osx` or `linux` (Mojang naming).
    pub os_name: String,
    pub os_version: String,
    /// `x86`, `x86_64`, `arm64`, …
    pub arch: String,
    pub features: HashMap<String, bool>,
}

impl Environment {
    pub fn current() -> Self {
        let os_name = match std::env::consts::OS {
            "macos" => "osx",
            "windows" => "windows",
            _ => "linux",
        };
        let arch = match std::env::consts::ARCH {
            "aarch64" => "arm64",
            other => other,
        };
        Self {
            os_name: os_name.to_string(),
            os_version: String::new(),
            arch: arch.to_string(),
            features: HashMap::new(),
        }
    }

    /// `32` or `64`, used in legacy `natives` classifier templates.
    pub fn arch_bits(&self) -> &'static str {
        match self.arch.as_str() {
            "x86" | "arm" => "32",
            _ => "64",
        }
    }

    /// The `natives-*` classifier suffix for modern LWJGL libraries.
    pub fn natives_classifiers(&self) -> Vec<String> {
        let os = match self.os_name.as_str() {
            "osx" => "macos",
            o => o,
        };
        let mut v = Vec::new();
        match self.arch.as_str() {
            "arm64" => v.push(format!("natives-{os}-arm64")),
            "x86" => v.push(format!("natives-{os}-x86")),
            _ => {}
        }
        v.push(format!("natives-{os}"));
        v
    }
}

/// Mojang semantics: no rules = allowed. With rules, start disallowed;
/// every matching rule sets the result to its action (last match wins).
pub fn rules_allow(rules: Option<&[Rule]>, env: &Environment) -> bool {
    let Some(rules) = rules else { return true };
    if rules.is_empty() {
        return true;
    }
    let mut allowed = false;
    for rule in rules {
        if rule_matches(rule, env) {
            allowed = rule.action == RuleAction::Allow;
        }
    }
    allowed
}

fn rule_matches(rule: &Rule, env: &Environment) -> bool {
    if let Some(os) = &rule.os {
        if os.name.as_deref().is_some_and(|n| n != env.os_name) {
            return false;
        }
        if os.arch.as_deref().is_some_and(|a| a != env.arch) {
            return false;
        }
        if let Some(pattern) = &os.version {
            match regex_lite::Regex::new(pattern) {
                Ok(re) if re.is_match(&env.os_version) => {}
                _ => return false,
            }
        }
    }
    if let Some(features) = &rule.features {
        for (name, wanted) in features {
            if env.features.get(name).copied().unwrap_or(false) != *wanted {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(os: &str, arch: &str) -> Environment {
        Environment {
            os_name: os.into(),
            os_version: "10.0".into(),
            arch: arch.into(),
            features: HashMap::new(),
        }
    }

    fn rules(json: &str) -> Vec<Rule> {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn no_rules_allows() {
        assert!(rules_allow(None, &env("linux", "x86_64")));
    }

    #[test]
    fn allow_all_but_osx() {
        let r = rules(r#"[{"action":"allow"},{"action":"disallow","os":{"name":"osx"}}]"#);
        assert!(rules_allow(Some(&r), &env("windows", "x86_64")));
        assert!(!rules_allow(Some(&r), &env("osx", "arm64")));
    }

    #[test]
    fn only_osx() {
        let r = rules(r#"[{"action":"allow","os":{"name":"osx"}}]"#);
        assert!(!rules_allow(Some(&r), &env("windows", "x86_64")));
        assert!(rules_allow(Some(&r), &env("osx", "x86_64")));
    }

    #[test]
    fn arch_and_version() {
        let r = rules(r#"[{"action":"allow","os":{"arch":"x86"}}]"#);
        assert!(rules_allow(Some(&r), &env("windows", "x86")));
        assert!(!rules_allow(Some(&r), &env("windows", "x86_64")));
        let r = rules(r#"[{"action":"allow","os":{"name":"windows","version":"^10\\."}}]"#);
        assert!(rules_allow(Some(&r), &env("windows", "x86_64")));
    }

    #[test]
    fn features() {
        let r = rules(r#"[{"action":"allow","features":{"is_demo_user":true}}]"#);
        let mut e = env("linux", "x86_64");
        assert!(!rules_allow(Some(&r), &e));
        e.features.insert("is_demo_user".into(), true);
        assert!(rules_allow(Some(&r), &e));
    }
}
