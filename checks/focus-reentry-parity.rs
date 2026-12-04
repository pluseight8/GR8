// SPDX-License-Identifier: GPL-2.0-or-later

use std::{fs, path::Path};

struct Scenario {
    name: &'static str,
    events: &'static [&'static str],
    final_state: &'static str,
    seat: Option<char>,
}

const NORMAL: Scenario = Scenario {
    name: "normal",
    events: &[
        "focus signal B",
        "focus notify window A false",
        "focus notify window B true",
        "focus notify display B",
    ],
    final_state: "focus final B flags=[false, true, false] mru=BAC",
    seat: Some('B'),
};

const ORIGINAL: [Scenario; 3] = [
    Scenario {
        name: "signal",
        events: &[
            "focus signal B",
            "focus nested C",
            "focus signal C",
            "focus late listener C",
            "focus notify window A false",
            "focus notify window C true",
            "focus notify display C",
            "focus late listener B",
            "focus notify window C false",
            "focus notify window B true",
            "focus notify display B",
        ],
        final_state: "focus final B flags=[false, true, false] mru=BCA",
        seat: Some('C'),
    },
    Scenario {
        name: "blur",
        events: &[
            "focus signal B",
            "focus notify window A false",
            "focus nested C",
            "focus signal C",
            "focus notify window C true",
            "focus notify display C",
            "focus notify window B true",
            "focus notify display B",
        ],
        final_state: "focus final B flags=[false, true, true] mru=BCA",
        seat: Some('C'),
    },
    Scenario {
        name: "destroy",
        events: &[
            "focus signal B",
            "focus close B",
            "focus unmanaged B",
            "focus notify window B true",
            "focus notify display B",
        ],
        final_state: "focus final B flags=[false, true, false] mru=AC",
        seat: None,
    },
];

const FORK: [Scenario; 3] = [
    Scenario {
        name: "signal",
        events: &[
            "focus signal B",
            "focus nested C",
            "focus signal C",
            "focus late listener C",
            "focus notify window A false",
            "focus notify window C true",
            "focus notify display C",
        ],
        final_state: "focus final C flags=[false, false, true] mru=CAB",
        seat: Some('C'),
    },
    Scenario {
        name: "blur",
        events: &[
            "focus signal B",
            "focus notify window A false",
            "focus nested C",
            "focus signal C",
            "focus notify window C true",
            "focus notify display C",
        ],
        final_state: "focus final C flags=[false, false, true] mru=CAB",
        seat: Some('C'),
    },
    Scenario {
        name: "destroy",
        events: &["focus signal B", "focus close B", "focus unmanaged B"],
        final_state: "focus final A flags=[true, false, false] mru=AC",
        seat: Some('A'),
    },
];

fn verify(build: &str, backend: &str, scenario: &Scenario, mode: &str) {
    let directory = Path::new("build/focus-reentry").join(build);
    let observer = fs::read_to_string(directory.join(format!("{backend}-{mode}-observer.log")))
        .expect("read compositor trace");
    let protocol = fs::read_to_string(directory.join(format!("{backend}-{mode}-wire.log")))
        .expect("read client focus trace");
    let description = format!("{build} {backend} {mode}");
    let start = format!("focus begin {mode}");
    let mut events = observer.lines();
    let mut expected = vec![start.as_str()];
    for event in scenario.events {
        if mode == "cross-signal" && *event == "focus nested C" {
            expected.extend([
                "focus bridge through display notify",
                "focus notify display A",
            ]);
        }
        expected.push(event);
    }
    expected.push(scenario.final_state);
    if mode == "normal" {
        let actual = observer
            .lines()
            .skip_while(|line| *line != start)
            .filter(|line| line.starts_with("focus "))
            .collect::<Vec<_>>();
        assert_eq!(actual, expected, "{description}: ordinary focus trace");
    }
    for event in expected {
        assert!(
            events.by_ref().any(|line| line == event),
            "{description}: missing or out-of-order {event:?}\n{observer}"
        );
    }
    assert!(!observer.contains("focus close timed out"), "{description}");
    if build == "mutter" && mode != "normal" {
        for stale in [
            "focus late listener B",
            "focus notify window B true",
            "focus notify display B",
        ] {
            assert!(
                !observer.lines().any(|line| line == stale),
                "{description}: cancelled focus published {stale:?}\n{observer}"
            );
        }
    }

    if backend == "wayland" {
        let expected = ['A', 'B', 'C']
            .map(|window| format!("focus seat {window} {}", scenario.seat == Some(window)));
        let actual = protocol
            .lines()
            .filter(|line| line.starts_with("focus seat "))
            .collect::<Vec<_>>();
        assert_eq!(actual, expected, "{description}: Wayland seat focus");
    } else {
        let actual = protocol
            .lines()
            .filter(|line| line.starts_with("focus X11 "))
            .collect::<Vec<_>>();
        assert_eq!(actual.len(), 3, "{description}: X11 samples");
        // In the inherited reentrant cases, X11 FocusIn reconciliation may
        // happen before or after either snapshot. Preserve the observed data.
        if mode == "normal" || build == "mutter" {
            let expected = ['A', 'B', 'C'].map(|window| {
                let focused = scenario.seat == Some(window);
                format!("focus X11 {window} input={focused} active={focused}")
            });
            assert_eq!(
                actual, expected,
                "{description}: X11 input and active window"
            );
        }
    }
}

fn main() {
    for (build, scenarios) in [("original", &ORIGINAL), ("mutter", &FORK)] {
        for backend in ["wayland", "xwayland"] {
            verify(build, backend, &NORMAL, NORMAL.name);
            for scenario in scenarios {
                verify(build, backend, scenario, scenario.name);
            }
            verify(build, backend, &scenarios[0], "cross-signal");
        }
    }
    println!("Verified causal focus transitions, MRU and Wayland/X11 input focus on both builds");
}
