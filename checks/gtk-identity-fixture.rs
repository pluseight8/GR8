// SPDX-License-Identifier: GPL-2.0-or-later

use std::ffi::CStr;

pub const TITLE: &CStr = c"GR8 GTK identity";
pub const VALUES: [&CStr; 6] = [
    c"org.gr8.Identity",
    c":1.55",
    c"/org/gr8/Identity/AppMenu",
    c"/org/gr8/Identity/Menubar",
    c"/org/gr8/Identity",
    c"/org/gr8/Identity/Window",
];

pub fn marker(stage: usize) -> String {
    format!("/run/test/gr8-gtk-identity-{stage}")
}
