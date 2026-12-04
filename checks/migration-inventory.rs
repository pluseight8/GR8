//! Report the share of Rust source lines in each maintained component.
use std::{fs, io, path::Path, process::Command};

const COMPONENTS: &[&str] = &[
    "Mtk",
    "Mutter core and backends",
    "Clutter",
    "Cogl",
    "Mutter utilities and devkit",
    "Shell and services",
    "St",
    "GNOME Extensions tool",
    "Shell developer utilities",
    "GR8 Settings",
];

fn component(path: &str) -> Option<usize> {
    if path.split('/').any(|part| {
        matches!(
            part,
            "test" | "tests" | "examples" | "third_party" | "vendor"
        )
    }) {
        return None;
    }
    let rule = [
        ("mutter/mtk/", 0),
        ("mutter/src/", 1),
        ("mutter/clutter/", 2),
        ("mutter/cogl/", 3),
        ("mutter/mdk/", 4),
        ("mutter/tools/", 4),
        ("gnome-shell/src/st/", 6),
        ("gnome-shell/subprojects/extensions-tool/", 7),
        ("gnome-shell/src/", 5),
        ("gnome-shell/js/", 5),
        ("gnome-shell/tools/", 8),
        ("settings/src/", 9),
    ];
    rule.into_iter()
        .find_map(|(prefix, id)| path.starts_with(prefix).then_some(id))
}

fn is_source(path: &str) -> bool {
    if matches!(
        path,
        "mutter/clutter/clutter/clutter-keysyms.h"
            | "mutter/clutter/clutter/clutter-keysyms-table.c"
            | "mutter/cogl/cogl/cogl-soft-float.c"
            | "mutter/cogl/cogl/cogl-soft-float.h"
    ) {
        return false;
    }
    matches!(
        Path::new(path).extension().and_then(|ext| ext.to_str()),
        Some(
            "rs" | "c"
                | "h"
                | "cc"
                | "cpp"
                | "hpp"
                | "js"
                | "ts"
                | "py"
                | "sh"
                | "rb"
                | "vala"
                | "glsl"
        )
    ) || matches!(
        path,
        "mutter/tools/gdctl"
            | "mutter/tools/gnome-service-client"
            | "gnome-shell/js/dbusServices/dbus-service.in"
            | "gnome-shell/src/gnome-shell-extension-tool.in"
            | "gnome-shell/subprojects/extensions-tool/completion/bash/gnome-extensions"
    )
}

fn source_lines(text: &str, rust: bool) -> usize {
    let mut skipped_item = false;
    text.lines()
        .filter(|line| {
            if rust && matches!(*line, "#[test]" | "#[cfg(test)]") {
                skipped_item = true;
                return false;
            }
            if skipped_item {
                // In the root modules, rustfmt closes a top-level test item
                // with an unindented brace or terminates a module declaration.
                if *line == "}" || (line.starts_with("mod ") && line.ends_with(';')) {
                    skipped_item = false;
                }
                return false;
            }
            !line.trim().is_empty()
        })
        .count()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let files = Command::new("git")
        .args(["ls-files", "-z", "--", "mutter", "gnome-shell", "settings"])
        .output()?;
    if !files.status.success() {
        return Err(io::Error::other("Run from the root of the GR8 Git worktree").into());
    }
    let mut counts = vec![[0, 0]; COMPONENTS.len()];
    for path in std::str::from_utf8(&files.stdout)?.split_terminator('\0') {
        let Some(id) = component(path).filter(|_| is_source(path)) else {
            continue;
        };
        if !fs::symlink_metadata(path)?.is_file() {
            continue;
        }
        let body = fs::read_to_string(path)?;
        let generated = body.lines().take(12).any(|line| {
            let line = line.to_ascii_lowercase();
            line.contains("do not edit") || line.contains("automatically generated")
        });
        if generated {
            continue;
        }
        let rust = path.ends_with(".rs");
        counts[id][usize::from(!rust)] += source_lines(&body, rust);
    }
    println!("| Component | Rust | Other source | Rust share |");
    println!("| --- | ---: | ---: | ---: |");
    for (name, [rust, other]) in COMPONENTS.iter().zip(counts) {
        let total = rust + other;
        let share = if total == 0 {
            "—".into()
        } else {
            format!("{:.2}%", 100.0 * rust as f64 / total as f64)
        };
        println!("| {name} | {rust} | {other} | {share} |");
    }
    Ok(())
}
