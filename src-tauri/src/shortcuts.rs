use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use tauri_plugin_global_shortcut::{Modifiers, Shortcut};

pub const DEFAULTS: [(&str, &str); 9] = [
    ("voice", "Alt+R"),
    ("snap", "Ctrl+Shift+S"),
    ("snip", "Ctrl+Shift+A"),
    ("visibility", "Ctrl+Shift+V"),
    ("click_through", "Alt+A"),
    ("chat_focus", "Ctrl+Shift+C"),
    ("settings", "Ctrl+,"),
    ("pause", "Ctrl+Shift+P"),
    ("panic", "Ctrl+Alt+Q"),
];

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub id: &'static str,
    pub requested: String,
    pub registered: Option<String>,
    pub error: Option<String>,
}

fn parse(text: &str) -> Result<Shortcut, String> {
    let shortcut = text
        .parse::<Shortcut>()
        .map_err(|_| "Use a combination like Ctrl+Shift+K.".to_string())?;
    if !shortcut
        .mods
        .intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SUPER)
    {
        return Err("Include Ctrl, Alt or the Windows key.".into());
    }
    Ok(shortcut)
}

/// The empty override explicitly unassigns a key. Only the factory voice key
/// tries an alternate chord, and the UI is told which one Windows accepted.
pub fn bind(
    saved: &BTreeMap<String, String>,
    mut register: impl FnMut(&'static str, Shortcut) -> Result<(), String>,
) -> Vec<Status> {
    let mut taken = HashMap::new();
    let mut result = Vec::new();
    let mut specs = DEFAULTS;
    specs.sort_by_key(|(id, _)| saved.contains_key(*id));
    for (id, default) in specs {
        let requested = saved.get(id).map(|s| s.trim()).unwrap_or(default);
        let mut status = Status {
            id,
            requested: requested.into(),
            registered: None,
            error: None,
        };
        let mut attempt = |key: &str| -> Result<String, String> {
            let shortcut = parse(key)?;
            if let Some(other) = taken.get(&shortcut.id()) {
                return Err(format!("Already assigned to {other}."));
            }
            register(id, shortcut)?;
            taken.insert(shortcut.id(), id);
            Ok(key.to_owned())
        };
        if !requested.is_empty() {
            let attempt = attempt(requested).or_else(|error| {
                if id == "voice" && !saved.contains_key("voice") {
                    attempt("Alt+Shift+M")
                } else {
                    Err(error)
                }
            });
            match attempt {
                Ok(key) => status.registered = Some(key),
                Err(error) => status.error = Some(error),
            }
        }
        result.push(status);
    }
    result.sort_by_key(|row| DEFAULTS.iter().position(|(id, _)| *id == row.id));
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_parse_and_windows_conflicts_are_truthful() {
        let normal = bind(&BTreeMap::new(), |_, _| Ok(()));
        assert!(normal.iter().all(|s| s.registered.is_some()), "{normal:?}");
        let blocked = bind(&BTreeMap::new(), |id, key| {
            if id == "snap" || key == parse("Alt+R").unwrap() {
                Err("Busy".into())
            } else {
                Ok(())
            }
        });
        assert_eq!(blocked[0].registered.as_deref(), Some("Alt+Shift+M"));
        assert!(blocked[1].registered.is_none());
        assert_eq!(blocked[1].error.as_deref(), Some("Busy"));
        let all = bind(&BTreeMap::new(), |_, _| Err("Busy".into()));
        assert!(all.iter().all(|s| s.registered.is_none()));
    }

    #[test]
    fn remapping_unassigning_and_collisions_survive_restart() {
        let settings = crate::config::settings::AppSettings {
            shortcuts: BTreeMap::from([
                ("snap".into(), "Alt+F8".into()),
                ("voice".into(), String::new()),
                ("snip".into(), "CTRL+SHIFT+C".into()),
                ("visibility".into(), "B".into()),
            ]),
            ..Default::default()
        };
        let json = serde_json::to_vec(&settings).unwrap();
        let restored: crate::config::settings::AppSettings = serde_json::from_slice(&json).unwrap();
        let status = bind(&restored.shortcuts, |_, _| Ok(()));
        assert_eq!(status[1].registered.as_deref(), Some("Alt+F8"));
        assert!(status[0].error.is_none() && status[0].registered.is_none());
        assert!(status[2].error.as_deref().unwrap().contains("chat_focus"));
        assert!(status[3].error.is_some());
    }
}
