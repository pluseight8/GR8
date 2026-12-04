use gtk::{gio, prelude::*};

const SCHEMA: &str = "org.gnome.desktop.wm.preferences";
const KEYS: [&str; 3] = [
    "button-layout",
    "action-double-click-titlebar",
    "action-middle-click-titlebar",
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub left: bool,
    pub minimize: bool,
    pub maximize: bool,
    menu: bool,
}

impl Layout {
    pub fn parse(raw: &str) -> Option<Self> {
        let layout = Self {
            left: raw.starts_with("close"),
            minimize: raw.contains("minimize"),
            maximize: raw.contains("maximize"),
            menu: raw.contains("appmenu"),
        };
        // Only edit layouts that survive a byte-for-byte round trip.
        (layout.encode() == raw).then_some(layout)
    }

    pub fn buttons(self) -> Vec<&'static str> {
        let mut buttons = vec!["close"];
        if self.maximize {
            buttons.push("maximize");
        }
        if self.minimize {
            buttons.push("minimize");
        }
        if !self.left {
            buttons.reverse();
        }
        buttons
    }

    pub fn encode(self) -> String {
        let controls = self.buttons().join(",");
        let menu = if self.menu { "appmenu" } else { "" };
        if self.left {
            format!("{controls}:{menu}")
        } else {
            format!("{menu}:{controls}")
        }
    }
}

pub type Values = [String; 3];

pub struct Store {
    settings: gio::Settings,
    schema: gio::SettingsSchema,
    live: bool,
}

impl Store {
    pub fn open(live: bool) -> Result<Self, String> {
        let schema = gio::SettingsSchemaSource::default()
            .and_then(|source| source.lookup(SCHEMA, true))
            .ok_or_else(|| format!("Missing GSettings schema {SCHEMA}"))?;
        if schema.path().is_none()
            || KEYS
                .iter()
                .any(|k| !schema.has_key(k) || schema.key(k).value_type().as_str() != "s")
        {
            return Err(format!("Incompatible GSettings schema {SCHEMA}"));
        }
        let backend = (!live).then(gio::memory_settings_backend_new);
        let settings = gio::Settings::new_full(&schema, backend.as_ref(), None);
        settings.delay();
        Ok(Self {
            settings,
            schema,
            live,
        })
    }

    pub fn read(&self) -> Values {
        KEYS.map(|k| self.settings.string(k).to_string())
    }

    pub fn is_live(&self) -> bool {
        self.live
    }

    pub fn writable(&self, i: usize) -> bool {
        self.settings.is_writable(KEYS[i])
    }

    pub fn apply(&self, original: &Values, next: &Values) -> Result<(), String> {
        let current = self.read();
        let changed = (0..KEYS.len()).filter(|&i| original[i] != next[i]);
        for i in changed.clone() {
            if original[i] != current[i] {
                return Err("Settings changed elsewhere. Discard and reload.".into());
            }
            if !self.writable(i) || !self.schema.key(KEYS[i]).range_check(&next[i].to_variant()) {
                return Err(format!("Cannot change {} on this system.", KEYS[i]));
            }
        }
        for i in changed.clone() {
            if let Err(e) = self.settings.set_string(KEYS[i], &next[i]) {
                self.settings.revert();
                return Err(e.to_string());
            }
        }
        self.settings.apply();
        if self.live {
            gio::Settings::sync();
        }
        let updated = self.read();
        if changed.into_iter().any(|i| updated[i] != next[i]) {
            return Err("Could not verify changes. Discard and reload.".into());
        }
        Ok(())
    }
}

pub const ACTIONS: [(&str, &str); 7] = [
    ("toggle-maximize", "Toggle maximize"),
    ("toggle-maximize-horizontally", "Toggle full width"),
    ("toggle-maximize-vertically", "Toggle full height"),
    ("minimize", "Minimize"),
    ("menu", "Window menu"),
    ("lower", "Send to back"),
    ("none", "Do nothing"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_layouts_round_trip() {
        for bits in 0..16 {
            let layout = Layout {
                left: bits & 1 != 0,
                maximize: bits & 2 != 0,
                minimize: bits & 4 != 0,
                menu: bits & 8 != 0,
            };
            assert_eq!(Layout::parse(&layout.encode()), Some(layout));
        }
        let mut layout = Layout::parse("appmenu:minimize,maximize,close").unwrap();
        layout.left = true;
        assert_eq!(layout.encode(), "close,maximize,minimize:appmenu");
    }

    #[test]
    fn custom_layouts_are_read_only() {
        for value in [
            "menu:minimize,spacer,close",
            ":close,close",
            "maximize:close",
            "",
            ":future,close",
            "close",
        ] {
            assert_eq!(Layout::parse(value), None);
        }
    }

    #[test]
    fn independent_memory_profiles_and_external_changes() {
        let store = Store::open(false).unwrap();
        let base = store.read();
        let mut other = base.clone();
        other[0] = "menu:spacer,close".into();
        store.apply(&base, &other).unwrap();
        let mut edit = base.clone();
        edit[1] = "menu".into();
        store.apply(&base, &edit).unwrap();
        assert_eq!(store.read()[0], other[0]);
        assert_eq!(store.read()[1], edit[1]);
        assert_eq!(Store::open(false).unwrap().read(), base);

        let before = store.read();
        edit[0] = "close:appmenu".into();
        assert!(store.apply(&base, &edit).is_err());
        assert_eq!(store.read(), before);
    }

    #[test]
    fn invalid_action_cannot_partially_apply() {
        let store = Store::open(false).unwrap();
        let base = store.read();
        let mut edit = base.clone();
        edit[0] = "close:appmenu".into();
        edit[2] = "unrecognized".into();
        assert!(store.apply(&base, &edit).is_err());
        assert_eq!(store.read(), base);
    }
}
