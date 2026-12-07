// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the X11 group-leader index with archived Mutter C.

use std::{
    ffi::{CStr, CString, c_char, c_ulong, c_void},
    fs, mem,
    path::Path,
    process::Command,
    ptr,
};

#[path = "../mutter/src/x11/group-registry.rs"]
mod registry;

use registry::{Groups, gr8_x11_groups_lookup, gr8_x11_groups_register, gr8_x11_groups_unregister};

type Object = *mut c_void;
type Lookup = unsafe extern "C" fn(Object, c_ulong) -> Object;
type Change = unsafe extern "C" fn(Object);

#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: i32) -> Object;
    fn dlsym(handle: Object, name: *const c_char) -> Object;
    fn dlclose(handle: Object) -> i32;
}

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const STEPS: usize = 4096;

#[derive(Clone, Copy)]
#[repr(C)]
struct Group {
    display: Object,
    leader: c_ulong,
}

fn archive(path: &str) -> String {
    let output = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .expect("read archived Mutter");
    assert!(output.status.success());
    String::from_utf8(output.stdout).expect("UTF-8 C source")
}

fn original() -> CString {
    let source = archive("src/x11/meta-x11-group.c");
    let utilities = archive("src/core/util.c");
    let (_, hash) = utilities
        .split_once("gint\nmeta_unsigned_long_equal (")
        .unwrap();
    let (hash, _) = hash
        .split_once("\nconst char*\nmeta_gravity_to_string")
        .unwrap();
    let (_, register) = source
        .split_once("  if (x11_display->groups_by_leader == NULL)")
        .unwrap();
    let (register, _) = register.split_once("  /* Fill these in the order").unwrap();
    let (_, unregister) = source
        .split_once("      g_assert (group->x11_display->groups_by_leader != NULL);")
        .unwrap();
    let (unregister, _) = unregister
        .split_once("      g_free (group->wm_client_machine);")
        .unwrap();
    let (_, lookup) = source
        .split_once("MetaGroup *\nmeta_x11_display_lookup_group (")
        .unwrap();
    let (lookup, _) = lookup.split_once("\n/**").unwrap();
    let directory = Path::new("build/x11-group-registry-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let source = directory.join("reference.c");
    let loaded = directory.join("reference.so");

    fs::write(
        &source,
        format!(
            r#"
#include <glib.h>
#include <limits.h>
typedef unsigned long Window;
typedef struct {{ GHashTable *groups_by_leader; }} MetaX11Display;
typedef struct {{ MetaX11Display *x11_display; Window group_leader; }} MetaGroup;
gint
meta_unsigned_long_equal ({hash}
void register_group(MetaGroup *group) {{
    MetaX11Display *x11_display = group->x11_display;
    Window group_leader = group->group_leader;
  if (x11_display->groups_by_leader == NULL){register}
}}
void unregister_group(MetaGroup *group) {{
      g_assert (group->x11_display->groups_by_leader != NULL);{unregister}
}}
MetaGroup *
meta_x11_display_lookup_group ({lookup}
"#
        ),
    )
    .expect("write fixture");

    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "glib-2.0"])
        .output()
        .expect("query GLib");
    assert!(flags.status.success());
    let flags = std::str::from_utf8(&flags.stdout).expect("UTF-8 pkg-config output");
    let status = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .args(["-std=c17", "-shared", "-fPIC", "-Wl,-z,defs"])
        .arg(&source)
        .arg("-o")
        .arg(&loaded)
        .args(flags.split_whitespace())
        .status()
        .expect("compile archived source");
    assert!(status.success());
    CString::new(loaded.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn compare(original_lookup: Lookup, add: Change, remove: Change) {
    let mut original: Object = ptr::null_mut();
    let original_slot = ptr::from_mut(&mut original).cast();
    let mut groups: *mut Groups = ptr::null_mut();
    let mut fixtures = std::array::from_fn::<_, 32, _>(|index| Group {
        display: original_slot,
        leader: match index {
            0 => 0,
            1 => c_ulong::MAX,
            _ => (index as c_ulong).rotate_left(21),
        },
    });
    let mut present = [None; 32];
    let mut seed = 0x3e21_dc83_u32;
    for step in 0..STEPS {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let index = ((seed >> 19) as usize) % fixtures.len();
        let group = ptr::from_mut(&mut fixtures[index]);
        let key = fixtures[index].leader;
        // SAFETY: Each C key lives in the corresponding stable fixture until
        // removal. The Rust map and archived table use the same group address.
        unsafe {
            match (present[index], seed >> 29) {
                (Some(_), 0..=3) => {
                    remove(group.cast());
                    assert_ne!(gr8_x11_groups_unregister(&mut groups, key), 0);
                    present[index] = None;
                }
                (None, 4..=7) => {
                    add(group.cast());
                    assert_ne!(gr8_x11_groups_register(&mut groups, key, group.cast()), 0);
                    present[index] = Some(group.cast::<c_void>());
                }
                _ => {}
            }
            if step % 128 == 0 {
                for candidate in present.iter_mut().filter_map(Option::take) {
                    remove(candidate);
                    assert_ne!(
                        gr8_x11_groups_unregister(&mut groups, (*candidate.cast::<Group>()).leader),
                        0
                    );
                }
            }
            for (fixture, expected) in fixtures.iter().zip(present) {
                let key = fixture.leader;
                let original = original_lookup(original_slot, key);
                let actual = gr8_x11_groups_lookup(groups, key);
                assert_eq!(original, expected.unwrap_or(ptr::null_mut()));
                assert_eq!(actual, original, "step {step} key {key}");
            }
            assert_eq!(
                original.is_null(),
                groups.is_null(),
                "lazy owner at step {step}"
            );
        }
    }

    // SAFETY: Every tracked pointer still identifies a live fixture.
    unsafe {
        for candidate in present.into_iter().flatten() {
            remove(candidate);
            assert_ne!(
                gr8_x11_groups_unregister(&mut groups, (*candidate.cast::<Group>()).leader),
                0
            );
        }
    }
    assert!(original.is_null());
    assert!(groups.is_null());
}

fn main() {
    // SAFETY: The generated shared object supplies exactly the tested ABI.
    // Keep it loaded while running all archive calls.
    unsafe {
        let original = original();
        let handle = dlopen(original.as_ptr(), 2);
        assert!(!handle.is_null());
        let symbol = |name: &CStr| {
            let address = dlsym(handle, name.as_ptr());
            assert!(!address.is_null(), "missing {name:?}");
            address
        };
        compare(
            mem::transmute::<Object, Lookup>(symbol(c"meta_x11_display_lookup_group")),
            mem::transmute::<Object, Change>(symbol(c"register_group")),
            mem::transmute::<Object, Change>(symbol(c"unregister_group")),
        );
        assert_eq!(dlclose(handle), 0);
    }
    println!(
        "{STEPS} archived X11 group operations, {} matching lookups",
        STEPS * 32
    );
}
