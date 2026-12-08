// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived Wayland activation dispatch with the native Rust adapter.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const MAX_EVENTS: usize = 48;

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

type Replay = unsafe extern "C" fn(c_int, c_int, c_int, u64, u32, i32, *mut u64) -> usize;

fn excerpt<'a>(source: &'a str, begin: &str) -> &'a str {
    let start = source.find(begin).expect("start of dispatch");
    let (_, activate) = source[start..]
        .split_once("\nmaybe_activate (")
        .expect("dispatch entry point");
    let (body, _) = activate.split_once("\n}\n").expect("end of dispatch");
    let end = source.len() - activate.len() + body.len() + 2;
    &source[start..end]
}

fn build_fixture() -> CString {
    let archive = Command::new("git")
        .args([
            "show",
            &format!("{PIN}:src/wayland/meta-wayland-activation.c"),
        ])
        .output()
        .expect("read archived Mutter activation");
    assert!(archive.status.success());
    let archive = String::from_utf8(archive.stdout).expect("UTF-8 archive");
    let original = excerpt(&archive, "static gboolean\nstartup_sequence_is_recent (")
        .replace("\nmaybe_activate (", "\narchived_maybe_activate (");
    let port = fs::read_to_string("mutter/src/wayland/meta-wayland-activation.c")
        .expect("read native adapter");
    let current = excerpt(
        &port,
        "typedef struct\n{\n  MetaXdgActivationToken *token;\n  MetaStartupSequence *sequence;",
    );
    let build = Path::new("build/wayland-activation-dispatch-parity");
    fs::create_dir_all(build).expect("fixture directory");
    let source = build.join("activation.c");
    let library = build.join("activation.so");
    fs::write(
        &source,
        format!("{HEADER}\n{original}\n{current}\n{DRIVER}"),
    )
    .expect("write comparison fixture");

    let glib = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("query GLib");
    assert!(glib.status.success());
    let flags = std::str::from_utf8(&glib.stdout).expect("UTF-8 GLib flags");
    let object = std::env::var_os("GR8_PLACEMENT_OBJECT")
        .unwrap_or_else(|| "build/mutter/src/gr8-placement.o".into());
    assert!(
        Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
            .args([
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fPIC",
                "-shared",
                "-Wl,-z,defs",
            ])
            .arg(source)
            .arg(object)
            .args(flags.split_whitespace())
            .arg("-lm")
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile archive and Rust adapter")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn main() {
    let path = build_fixture();
    // SAFETY: The fixture defines both symbols with the declared ABI. The
    // event arrays remain writable for each call and the library stays open.
    unsafe {
        let handle = dlopen(path.as_ptr(), 2);
        assert!(!handle.is_null());
        let replay = dlsym(handle, c"replay".as_ptr());
        assert!(!replay.is_null());
        let replay = std::mem::transmute::<*mut c_void, Replay>(replay);
        for target in 0..4 {
            for source in 0..6 {
                for stamp in [0, 1, u32::MAX.into(), 1 << 32, (1 << 32) + 1, u64::MAX] {
                    for clock in [0, 1, u32::MAX / 2, u32::MAX] {
                        for workspace in [-1, 0, 2, i32::MAX] {
                            let traces = [0, 1].map(|port| {
                                let mut events = [0; MAX_EVENTS];
                                let len = replay(
                                    port,
                                    target,
                                    source,
                                    stamp,
                                    clock,
                                    workspace,
                                    events.as_mut_ptr(),
                                );
                                events[..len].to_vec()
                            });
                            assert_eq!(
                                traces[1], traces[0],
                                "target={target}, source={source}, stamp={stamp}, clock={clock}, workspace={workspace}",
                            );
                        }
                    }
                }
            }
        }
        let lifetime = dlsym(handle, c"retire_during_dispatch".as_ptr());
        assert!(!lifetime.is_null());
        let lifetime = std::mem::transmute::<*mut c_void, unsafe extern "C" fn(c_int)>(lifetime);
        for protocol_token in 0..=1 {
            lifetime(protocol_token);
        }
        assert_eq!(dlclose(handle), 0);
    }
    println!(
        "2,304 Mutter 51.1 activation dispatch cases matched; Rust retained both objects through retirement"
    );
}

const HEADER: &str = r#"
#include <glib-object.h>
#include <stdint.h>
#include <string.h>

typedef struct {
    GObject parent;
    gboolean unmanaging, mapped;
} FixtureWindow;
typedef GObjectClass FixtureWindowClass;
G_DEFINE_TYPE(FixtureWindow, fixture_window, G_TYPE_OBJECT)
static void fixture_window_class_init(FixtureWindowClass *type) { (void) type; }
static void fixture_window_init(FixtureWindow *window) { (void) window; }
typedef FixtureWindow MetaWindow;

typedef struct {
    GObject parent;
    uint64_t timestamp;
    int workspace;
    gboolean completed;
} FixtureSequence;
typedef GObjectClass FixtureSequenceClass;
G_DEFINE_TYPE(FixtureSequence, fixture_sequence, G_TYPE_OBJECT)
static void fixture_sequence_class_init(FixtureSequenceClass *type) { (void) type; }
static void fixture_sequence_init(FixtureSequence *sequence) { (void) sequence; }
typedef FixtureSequence MetaStartupSequence;

typedef struct {
    MetaStartupSequence *sequence;
    MetaStartupSequence *reference;
    gboolean authorized;
} MetaXdgActivationToken;

typedef struct {
    uint32_t clock;
    MetaStartupSequence *startup_notification;
} MetaDisplay;

typedef struct {
    MetaDisplay *display;
    GHashTable *tokens;
} MetaWaylandActivation;

typedef enum { META_CLIENT_TYPE_APPLICATION = 1 } MetaClientType;
enum {
    DISPLAY = 1, LOOKUP_TOKEN, LOOKUP, AUTHORIZE, TIMESTAMP, LAST_USER_TIME, WORKSPACE,
    MOVE, ACTIVATE, ATTENTION, COMPLETE, SIGNAL, RESULT,
};

static const char identifier[] = "activation-key";
static struct {
    uint64_t *events;
    size_t count;
    MetaWaylandActivation *activation;
    MetaWindow *window_owner;
    MetaStartupSequence *sequence_owner;
    gboolean retire;
    gboolean window_finalized, sequence_finalized;
} fixture;

static void record(uint64_t effect, uint32_t value)
{
    g_assert(fixture.count < 48);
    fixture.events[fixture.count++] = effect << 32 | value;
}

static MetaDisplay *display_from_activation(MetaWaylandActivation *activation)
{
    record(DISPLAY, 0);
    return activation->display;
}

static void *lookup_token(GHashTable *tokens, const void *key)
{
    g_assert_cmpstr(key, ==, identifier);
    void *token = g_hash_table_lookup(tokens, key);
    record(LOOKUP_TOKEN, token != NULL);
    return token;
}

#define g_hash_table_lookup lookup_token
#define gr8_wayland_activation_tokens_lookup lookup_token
#define gr8_wayland_activation_token_get_sequence(reference) (reference)

static MetaStartupSequence *meta_startup_notification_lookup_sequence(
    MetaStartupSequence *registry_slot, const char *name)
{
    g_assert_cmpstr(name, ==, identifier);
    record(LOOKUP, 0);
    return registry_slot;
}

static gboolean token_can_activate(MetaXdgActivationToken *token)
{
    record(AUTHORIZE, token->authorized);
    return token->authorized;
}

static uint64_t meta_startup_sequence_get_timestamp(MetaStartupSequence *seq)
{
    record(TIMESTAMP, 0);
    return seq->timestamp;
}

static uint32_t meta_display_get_last_user_time(MetaDisplay *display)
{
    record(LAST_USER_TIME, display->clock);
    return display->clock;
}

static int meta_startup_sequence_get_workspace(MetaStartupSequence *seq)
{
    record(WORKSPACE, seq->workspace);
    return seq->workspace;
}

static void meta_window_change_workspace_by_index(MetaWindow *window, int index, gboolean append)
{
    g_assert_true(G_IS_OBJECT(window));
    g_assert_true(append);
    record(MOVE, index);
    if (fixture.retire) {
        g_hash_table_remove_all(fixture.activation->tokens);
        fixture.activation->display->startup_notification = NULL;
        g_clear_object(&fixture.window_owner);
        g_clear_object(&fixture.sequence_owner);
        g_assert_false(fixture.window_finalized);
        g_assert_false(fixture.sequence_finalized);
    }
}

static void meta_window_activate_full(MetaWindow *window, uint32_t stamp,
                                      MetaClientType origin, void *workspace)
{
    g_assert_true(G_IS_OBJECT(window));
    g_assert_cmpint(origin, ==, META_CLIENT_TYPE_APPLICATION);
    g_assert_null(workspace);
    record(ACTIVATE, stamp);
}

static void meta_window_set_demands_attention(MetaWindow *window)
{
    g_assert_true(G_IS_OBJECT(window));
    record(ATTENTION, 0);
}

static void meta_startup_sequence_complete(MetaStartupSequence *seq)
{
    g_assert_true(G_IS_OBJECT(seq));
    record(COMPLETE, 0);
    if (!seq->completed) {
        seq->completed = TRUE;
        record(SIGNAL, 0);
        g_hash_table_remove(fixture.activation->tokens, identifier);
    }
}
"#;

const DRIVER: &str = r#"
size_t replay(int port, int target_kind, int source_kind, uint64_t stamp,
              uint32_t clock, int32_t workspace, uint64_t events[48])
{
    MetaWindow *window = g_object_new(fixture_window_get_type(), NULL);
    MetaStartupSequence *sequence = g_object_new(fixture_sequence_get_type(), NULL);
    sequence->workspace = workspace;
    sequence->timestamp = stamp;
    sequence->completed = source_kind == 5;
    MetaDisplay display = {
        .clock = clock,
        .startup_notification = source_kind >= 3 ? sequence : NULL,
    };
    MetaWaylandActivation activation = {
        .display = &display,
        .tokens = g_hash_table_new(g_str_hash, g_str_equal),
    };
    MetaXdgActivationToken token = {
        .sequence = source_kind == 4 ? NULL : sequence,
        .reference = source_kind == 4 ? NULL : sequence,
        .authorized = source_kind == 1,
    };
    if (source_kind == 1 || source_kind == 2 || source_kind == 4)
        g_hash_table_insert(activation.tokens, (void *) identifier, &token);
    window->unmanaging = target_kind == 1;
    window->mapped = target_kind == 3;
    fixture.events = events;
    fixture.count = 0;
    fixture.activation = &activation;
    fixture.retire = FALSE;
    gboolean (*activate)(MetaWaylandActivation *, MetaWindow *, const char *) =
        port ? maybe_activate : archived_maybe_activate;
    MetaWindow *target = target_kind == 0 ? NULL : window;
    record(RESULT, activate(&activation, target, identifier));
    if (target_kind == 2)
        window->mapped = TRUE;
    record(RESULT, activate(&activation, target, identifier));
    g_hash_table_destroy(activation.tokens);
    g_object_unref(sequence);
    g_object_unref(window);
    return fixture.count;
}

static void weakly_retired(void *data, GObject *object)
{
    (void) object;
    *(gboolean *) data = TRUE;
}

void retire_during_dispatch(int protocol_token)
{
    uint64_t events[48];
    MetaWindow *window = g_object_new(fixture_window_get_type(), NULL);
    MetaStartupSequence *sequence = g_object_new(fixture_sequence_get_type(), NULL);
    window->mapped = TRUE;
    sequence->workspace = 1;
    MetaDisplay display = { .startup_notification = protocol_token ? NULL : sequence };
    MetaWaylandActivation activation = {
        .display = &display,
        .tokens = g_hash_table_new_full(g_str_hash, g_str_equal, NULL, g_free),
    };
    if (protocol_token) {
        MetaXdgActivationToken *token = g_new(MetaXdgActivationToken, 1);
        *token = (MetaXdgActivationToken) { .sequence = sequence, .reference = sequence, .authorized = TRUE };
        g_hash_table_insert(activation.tokens, (void *) identifier, token);
    }
    fixture.events = events;
    fixture.count = 0;
    fixture.retire = TRUE;
    fixture.activation = &activation;
    fixture.window_owner = window;
    fixture.sequence_owner = sequence;
    fixture.window_finalized = FALSE;
    fixture.sequence_finalized = FALSE;
    g_object_weak_ref(G_OBJECT(window), weakly_retired, &fixture.window_finalized);
    g_object_weak_ref(G_OBJECT(sequence), weakly_retired, &fixture.sequence_finalized);
    g_assert_true(maybe_activate(&activation, window, identifier));
    g_assert_true(fixture.window_finalized);
    g_assert_true(fixture.sequence_finalized);
    g_assert_cmpuint(events[fixture.count - 2], ==, (uint64_t) COMPLETE << 32);
    g_assert_cmpuint(events[fixture.count - 1], ==, (uint64_t) SIGNAL << 32);
    g_hash_table_destroy(activation.tokens);
}
"#;
