//! User-defined agent targets read from `~/.chest/targets.toml` or
//! `CHEST_TARGETS`.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use super::{ChestError, invalid};
use crate::tools::path::home_dir;

/// Environment variable that overrides `~/.chest/targets.toml`.
pub const TARGETS_ENV: &str = "CHEST_TARGETS";

/// One custom agent target parsed from a targets TOML file.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomTarget {
    /// Display name shown in prompts. Matching a built-in name replaces it.
    pub name: String,
    /// Project-relative paths whose presence marks the target as detected.
    #[serde(default)]
    pub markers: Vec<String>,
    /// Project-relative skills folder.
    #[serde(default)]
    pub skills: Option<String>,
    /// Project-relative subagents folder.
    #[serde(default)]
    pub agents: Option<String>,
    /// Home-relative marker path checked for global scope (`chest -g init`).
    #[serde(default)]
    pub home_marker: Option<String>,
    /// Home-relative skills folder for global scope.
    #[serde(default)]
    pub home_skills: Option<String>,
    /// Home-relative subagents folder for global scope.
    #[serde(default)]
    pub home_agents: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TargetsFile {
    #[serde(default, rename = "target")]
    target: Vec<CustomTarget>,
}

/// Parses and validates custom agent targets from TOML `text`.
///
/// # Errors
///
/// Returns [`ChestError::Invalid`] if `text` is invalid TOML, uses unknown
/// keys, has an empty or duplicate target name, omits every skills and agents
/// folder, or uses a non-relative or escaping path.
pub fn parse_custom(text: &str) -> Result<Vec<CustomTarget>, ChestError> {
    let parsed: TargetsFile = toml_edit::de::from_str(text)
        .map_err(|err| super::manifest::toml_error(text, err.message(), err.span()))?;
    let mut seen = HashSet::with_capacity(parsed.target.len());
    for entry in &parsed.target {
        validate_entry(entry, &mut seen)?;
    }
    Ok(parsed.target)
}

/// Loads custom agent targets from `CHEST_TARGETS` when set, otherwise from
/// `~/.chest/targets.toml`. Returns an empty list when the default file does
/// not exist.
///
/// # Errors
///
/// Returns [`ChestError::Io`] if reading the file fails (including when
/// `CHEST_TARGETS` names a missing file), or [`ChestError::Invalid`] if its
/// contents fail [`parse_custom`].
pub fn load_custom() -> Result<Vec<CustomTarget>, ChestError> {
    let explicit = std::env::var_os(TARGETS_ENV).filter(|value| !value.is_empty());
    let path = match explicit {
        Some(ref value) => PathBuf::from(value),
        None => home_dir().join(".chest/targets.toml"),
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound && explicit.is_none() => {
            return Ok(Vec::new());
        }
        Err(source) => return Err(ChestError::Io { path, source }),
    };
    parse_custom(&text).map_err(|err| invalid(format!("{}: {err}", path.display())))
}

fn validate_entry<'a>(
    entry: &'a CustomTarget,
    seen: &mut HashSet<&'a str>,
) -> Result<(), ChestError> {
    if entry.name.trim().is_empty() {
        return Err(invalid("custom target `name` cannot be empty"));
    }
    if !seen.insert(entry.name.as_str()) {
        return Err(invalid(format!("duplicate custom target `{}`", entry.name)));
    }
    if entry.skills.is_none()
        && entry.agents.is_none()
        && entry.home_skills.is_none()
        && entry.home_agents.is_none()
    {
        return Err(invalid(format!(
            "custom target `{}` must set at least one skills or agents folder",
            entry.name
        )));
    }
    for marker in &entry.markers {
        check_rel_path(&entry.name, "markers", marker)?;
    }
    for (field, value) in [
        ("skills", entry.skills.as_deref()),
        ("agents", entry.agents.as_deref()),
        ("home_marker", entry.home_marker.as_deref()),
        ("home_skills", entry.home_skills.as_deref()),
        ("home_agents", entry.home_agents.as_deref()),
    ] {
        if let Some(path) = value {
            check_rel_path(&entry.name, field, path)?;
        }
    }
    Ok(())
}

fn check_rel_path(target: &str, field: &str, path: &str) -> Result<(), ChestError> {
    if valid_rel_path(path) {
        return Ok(());
    }
    Err(invalid(format!(
        "custom target `{target}`: `{field}` must be a clean relative path without `.`, `..`, or `~`: `{path}`"
    )))
}

fn valid_rel_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('~')
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_targets_parse() {
        let toml = r#"
[[target]]
name = "Acme Code"
markers = [".acme", "ACME.md"]
skills = ".acme/skills"
agents = ".acme/agents"
home_marker = ".config/acme"
home_skills = ".config/acme/skills"
home_agents = ".config/acme/agents"
"#;
        let parsed = parse_custom(toml).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "Acme Code");
        assert_eq!(parsed[0].markers, vec![".acme", "ACME.md"]);
        assert_eq!(parsed[0].skills.as_deref(), Some(".acme/skills"));
        assert_eq!(
            parsed[0].home_skills.as_deref(),
            Some(".config/acme/skills")
        );
        assert!(parse_custom("").unwrap().is_empty());
    }

    #[test]
    fn custom_targets_reject_invalid() {
        let cases = [
            "[[target]]\nname = \"   \"\nskills = \".a/skills\"\n",
            "[[target]]\nname = \"Dup\"\nskills = \".a/skills\"\n[[target]]\nname = \"Dup\"\nagents = \".b/agents\"\n",
            "[[target]]\nname = \"Empty\"\nmarkers = [\".x\"]\n",
            "[[target]]\nname = \"Abs\"\nskills = \"/tmp/skills\"\n",
            "[[target]]\nname = \"Escape\"\nmarkers = [\"../out\"]\nskills = \".a/skills\"\n",
            "[[target]]\nname = \"Tilde\"\nhome_skills = \"~/.a/skills\"\n",
            "[[target]]\nname = \"Cur\"\nagents = \"./.a/agents\"\n",
            "[[target]]\nname = \"Unknown\"\nskills = \".a/skills\"\nextra = true\n",
        ];
        for case in cases {
            assert!(parse_custom(case).is_err(), "expected error for:\n{case}");
        }
    }
}
