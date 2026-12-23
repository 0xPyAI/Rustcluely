use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};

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

/// OS-critical combinations that hijack task switching, window closing or session lock
/// when registered globally through RegisterHotKey.
fn is_os_reserved(shortcut: &Shortcut) -> bool {
    let m = shortcut.mods;
    match shortcut.key {
        Code::F4 if m == Modifiers::ALT => true,
        Code::Tab if m == Modifiers::ALT => true,
        Code::Escape
            if m == Modifiers::ALT
                || m == Modifiers::CONTROL
                || m == (Modifiers::CONTROL | Modifiers::SHIFT) =>
        {
            true
        }
        Code::KeyL if m == Modifiers::SUPER => true,
        _ => false,
    }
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
    if is_os_reserved(&shortcut) {
        return Err("Reserved Windows system key (Alt+F4, Alt+Tab, Esc chords or Win+L) cannot be assigned."
            .into());
    }
    Ok(shortcut)
}

/// The empty override explicitly unassigns a key. User-customized bindings are
/// registered before untouched factory defaults so overrides win conflicts.
pub fn bind(
    saved: &BTreeMap<String, String>,
    mut register: impl FnMut(&'static str, Shortcut) -> Result<(), String>,
) -> Vec<Status> {
    let mut taken = HashMap::new();
    let mut result = Vec::new();
    let mut specs = DEFAULTS;
    // `false` (not in saved = factory default) sorts after `true` (user override).
    specs.sort_by_key(|(id, _)| !saved.contains_key(*id));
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
        // Custom override binds first: `snip` gets Ctrl+Shift+C and default `chat_focus` loses.
        assert_eq!(status[2].registered.as_deref(), Some("CTRL+SHIFT+C"));
        assert!(status[2].error.is_none());
        assert!(status[5].registered.is_none());
        assert!(status[5].error.as_deref().unwrap().contains("snip"));
        assert!(status[3].error.is_some());
    }

    #[test]
    fn custom_override_beats_factory_default_and_system_chords_are_blocked() {
        let saved = BTreeMap::from([("voice".to_string(), "Ctrl+Shift+C".to_string())]);
        let status = bind(&saved, |_, _| Ok(()));
        let voice = status.iter().find(|s| s.id == "voice").unwrap();
        let chat_focus = status.iter().find(|s| s.id == "chat_focus").unwrap();
        assert_eq!(voice.registered.as_deref(), Some("Ctrl+Shift+C"));
        assert!(chat_focus.registered.is_none());
        assert!(chat_focus.error.is_some());

        for chord in [
            "Alt+F4",
            "Alt+Tab",
            "Ctrl+Esc",
            "Ctrl+Shift+Esc",
            "Win+L",
            "Alt+Esc",
        ] {
            let map = BTreeMap::from([("snap".to_string(), chord.to_string())]);
            let rows = bind(&map, |_, _| Ok(()));
            let snap = rows.iter().find(|s| s.id == "snap").unwrap();
            assert!(snap.registered.is_none(), "{chord} must not register");
            assert!(snap.error.is_some(), "{chord} error missing");
        }
    }
}
