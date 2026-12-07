// SPDX-License-Identifier: GPL-2.0-or-later

use std::{fs, path::Path};

fn read(build: &str, protocol: &str, mode: &str) -> String {
    let path = Path::new("build/focus-reentry")
        .join(build)
        .join(format!("{protocol}-membership-{mode}-observer.log"));
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn main() {
    for protocol in ["wayland", "xwayland"] {
        for (scenario, upstream_target, upstream_consistent, rust_target) in [
            ("normal", 1, true, 1),
            ("removed", 1, false, 2),
            ("added", 2, true, 2),
            ("changed", 2, true, 2),
            ("destroy", 1, false, -1),
            ("generated", 0, true, 0),
        ] {
            let original = read("original", protocol, scenario);
            let rust = read("mutter", protocol, scenario);
            let expected = [
                format!(
                    "membership final target={upstream_target} consistent={upstream_consistent} callbacks=false"
                ),
                format!("membership final target={rust_target} consistent=true callbacks=true"),
            ];
            for (trace, result) in [&original, &rust].into_iter().zip(expected) {
                assert!(
                    trace.lines().any(|line| line == result),
                    "{protocol} {scenario}: {trace}"
                );
            }
            if scenario == "generated" {
                for trace in [&original, &rust] {
                    assert!(
                        trace
                            .lines()
                            .any(|line| line == "membership generated exact MRU order")
                    );
                }
            }
            if scenario == "normal" {
                for trace in [&original, &rust] {
                    let events = trace
                        .lines()
                        .filter(|line| {
                            line.starts_with("membership removed ")
                                || line.starts_with("membership added ")
                                || line.starts_with("membership changed ")
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(
                        events,
                        [
                            "membership removed 0",
                            "membership added 1",
                            "membership changed 1"
                        ]
                    );
                }
            }
        }
    }
    println!("Workspace membership and MRU invariants verified during real client notifications");
}
