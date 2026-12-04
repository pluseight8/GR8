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

fn verify(build: &str, scenario: &Scenario) {
    let directory = Path::new("build/focus-reentry").join(build);
    let observer = fs::read_to_string(directory.join(format!("{}-observer.log", scenario.name)))
        .expect("read compositor trace");
    let protocol = fs::read_to_string(directory.join(format!("{}-wire.log", scenario.name)))
        .expect("read Wayland trace");
    let description = format!("{build} {}", scenario.name);
    let start = format!("focus begin {}", scenario.name);
    let mut events = observer.lines();
    for event in std::iter::once(start.as_str())
        .chain(scenario.events.iter().copied())
        .chain(std::iter::once(scenario.final_state))
    {
        assert!(
            events.by_ref().any(|line| line == event),
            "{description}: missing or out-of-order {event:?}\n{observer}"
        );
    }
    assert!(!observer.contains("focus close timed out"), "{description}");
    if build == "mutter" && scenario.name != "normal" {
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

    let expected = ['A', 'B', 'C']
        .map(|window| format!("focus seat {window} {}", scenario.seat == Some(window)));
    let actual = protocol
        .lines()
        .filter(|line| line.starts_with("focus seat "))
        .collect::<Vec<_>>();
    assert_eq!(actual, expected, "{description}: Wayland seat focus");
}

fn main() {
    for (build, scenarios) in [("original", &ORIGINAL), ("mutter", &FORK)] {
        verify(build, &NORMAL);
        for scenario in scenarios {
            verify(build, scenario);
        }
    }
    println!("Verified causal focus transitions, MRU and Wayland seat focus on both builds");
}
