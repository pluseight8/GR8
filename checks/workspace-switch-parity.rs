// SPDX-License-Identifier: GPL-2.0-or-later

use std::{fs, path::Path};

fn read(build: &str, protocol: &str, mode: &str, kind: &str) -> String {
    let path = Path::new("build/focus-reentry")
        .join(build)
        .join(format!("{protocol}-workspace-{mode}-{kind}.log"));
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn compositor_events(log: &str) -> Vec<&str> {
    log.lines()
        .filter(|line| line.starts_with("workspace "))
        .collect()
}

fn check_keyboard(log: &str, protocol: &str, selected: char) {
    for window in ['A', 'B', 'C'] {
        let focused = window == selected;
        let line = if protocol == "wayland" {
            format!("focus seat {window} {focused}")
        } else {
            format!("focus X11 {window} input={focused} active={focused}")
        };
        assert!(
            log.lines().any(|actual| actual == line),
            "missing {line}: {log}"
        );
    }
}

fn main() {
    for protocol in ["wayland", "xwayland"] {
        for mode in ["normal", "destroy"] {
            let original = read("original", protocol, mode, "observer");
            let candidate = read("mutter", protocol, mode, "observer");
            let focused = if mode == "normal" { 'B' } else { 'C' };
            if mode == "normal" {
                assert_eq!(
                    compositor_events(&original),
                    compositor_events(&candidate),
                    "{protocol} {mode}"
                );
            } else {
                for trace in [&original, &candidate] {
                    for event in [
                        "workspace close B",
                        "workspace unmanaged B",
                        "workspace final active=B focus=C flags=[false, false, true] hidden=[true, false, false] mru=C",
                    ] {
                        assert!(
                            trace.lines().any(|line| line == event),
                            "missing {event}: {trace}"
                        );
                    }
                }
            }
            for build in ["original", "mutter"] {
                check_keyboard(&read(build, protocol, mode, "wire"), protocol, focused);
            }
        }

        let original = read("original", protocol, "nested", "observer");
        assert!(
            original.contains("workspace final active=B focus=B "),
            "{original}"
        );
        let candidate = read("mutter", protocol, "nested", "observer");
        for event in [
            "workspace active B",
            "workspace nested C",
            "workspace active C",
            "workspace notify A false",
            "workspace final active=C focus=C flags=[false, false, true] hidden=[true, true, false] mru=C",
        ] {
            assert!(
                candidate.lines().any(|line| line == event),
                "missing {event}: {candidate}"
            );
        }
        let switched: Vec<_> = candidate
            .lines()
            .filter(|line| line.starts_with("workspace switched "))
            .collect();
        assert_eq!(switched.len(), 1, "{candidate}");
        assert!(
            switched[0].starts_with("workspace switched 0 2 "),
            "{candidate}"
        );
        check_keyboard(&read("mutter", protocol, "nested", "wire"), protocol, 'C');

        let original = read("original", protocol, "remove", "observer");
        assert!(original.contains("workspace remove B"), "{original}");
        assert!(
            original.contains("meta_workspace_index: assertion"),
            "{original}"
        );
        let candidate = read("mutter", protocol, "remove", "observer");
        assert!(
            candidate.contains("workspace final active=A "),
            "{candidate}"
        );
        assert!(
            !candidate.contains("meta_workspace_index: assertion"),
            "{candidate}"
        );
        assert!(!candidate.contains("workspace switched "), "{candidate}");
        assert!(
            candidate.contains("hidden=[false, false, true]"),
            "{candidate}"
        );
        let focus = candidate
            .lines()
            .find_map(|line| line.strip_prefix("workspace final active=A focus="))
            .and_then(|line| line.chars().next())
            .expect("focus after removing B");
        assert!(matches!(focus, 'A' | 'B'), "{candidate}");
        check_keyboard(&read("mutter", protocol, "remove", "wire"), protocol, focus);
    }
    println!("Workspace visibility, focus and switch ordering verified against Mutter 51.1");
}
