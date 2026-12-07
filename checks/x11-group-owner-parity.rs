// SPDX-License-Identifier: GPL-2.0-or-later

//! Compare the archived X11 group owner and native adapter effects against GR8.

use std::ffi::{CString, c_char, c_int, c_void};
use std::{fs, path::Path, process::Command};

const PIN: &str = "9134e3a5869ce232bf95b77519005865747ba603";
const MAX_EVENTS: usize = 96;

// SAFETY: Linux dynamic loader signatures.
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

type Run = unsafe extern "C" fn(c_int, c_int, c_int, c_int, c_int, *mut i32) -> usize;

fn archive(path: &str) -> String {
    let source = Command::new("git")
        .args(["show", &format!("{PIN}:{path}")])
        .output()
        .expect("read archived Mutter");
    assert!(source.status.success());
    String::from_utf8(source.stdout).expect("UTF-8 C source")
}

fn suite(prefix: &str, load: impl Fn(&str) -> String) -> String {
    let mut fixtures = String::new();
    for (path, signatures) in [
        (
            "meta-x11-group.c",
            &[
                ("MetaGroup *", "meta_group_new"),
                ("void", "meta_group_unref"),
                ("GSList *", "meta_group_list_windows"),
                ("const char *", "meta_group_get_startup_id"),
            ][..],
        ),
        (
            "group-props.c",
            &[
                ("void", "reload_wm_client_machine"),
                ("void", "reload_net_startup_id"),
            ],
        ),
        (
            "window-x11.c",
            &[
                ("void", "meta_window_x11_compute_group"),
                ("void", "remove_window_from_group"),
            ],
        ),
    ] {
        let source = load(path);
        for (result, name) in signatures {
            let signature = format!("\n{name} (");
            let (parameters, body) = source
                .split(signature.as_str())
                .skip(1)
                .filter_map(|function| function.split_once(')'))
                .find(|(_, body)| body.starts_with("\n{"))
                .unwrap_or_else(|| panic!("missing {prefix} {name}"));
            let (body, _) = body.split_once("\n}\n").expect("end of C function");
            let body = body
                .replace("meta_group_new (", &format!("{prefix}_meta_group_new ("))
                .replace(
                    "meta_group_unref (",
                    &format!("{prefix}_meta_group_unref ("),
                );
            fixtures.push_str(&format!(
                "static {result}\n{prefix}_{name} ({parameters}){body}\n}}\n"
            ));
        }
        fixtures.push_str("#undef N_INITIAL_PROPS\n");
    }
    fixtures
}

fn build_fixture() -> CString {
    let archived = suite("archived", |path| archive(&format!("src/x11/{path}")));
    let current = suite("current", |path| {
        fs::read_to_string(format!("mutter/src/x11/{path}")).expect("read native adapter")
    });
    let directory = Path::new("build/x11-group-owner-parity");
    fs::create_dir_all(directory).expect("create fixture directory");
    let source = directory.join("fixture.c");
    let library = directory.join("fixture.so");
    fs::write(
        &source,
        format!("{HEADER}\n{archived}\n{current}\n{DRIVER}"),
    )
    .expect("write comparison fixture");

    let glib = Command::new("pkg-config")
        .args(["--cflags", "--libs", "gobject-2.0"])
        .output()
        .expect("query GLib");
    assert!(glib.status.success());
    let flags = std::str::from_utf8(&glib.stdout).expect("UTF-8 GLib flags");
    let compiler = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    let object = std::env::var_os("GR8_PLACEMENT_OBJECT")
        .unwrap_or_else(|| "build/mutter/src/gr8-placement.o".into());
    assert!(
        Command::new(compiler)
            .args([
                "-std=c17",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fPIC",
                "-shared",
                "-Wl,-z,defs,--wrap=g_free,--wrap=g_malloc",
            ])
            .arg(&source)
            .arg(object)
            .args(flags.split_whitespace())
            .arg("-lm")
            .arg("-o")
            .arg(&library)
            .status()
            .expect("compile archived and current X11 group adapters")
            .success()
    );
    CString::new(library.as_os_str().as_encoded_bytes()).expect("fixture pathname")
}

fn main() {
    let path = build_fixture();
    // SAFETY: The library implements the declared trace ABI. Each run receives
    // a writable MAX_EVENTS array, and the runner is used before dlclose.
    unsafe {
        let handle = dlopen(path.as_ptr(), 2);
        assert!(!handle.is_null());
        let symbol = dlsym(handle, c"run_case".as_ptr());
        assert!(!symbol.is_null());
        let run = std::mem::transmute::<*mut c_void, Run>(symbol);

        for attributes in 0..3 {
            for startup in 0..5 {
                for machine in 0..5 {
                    for removal in 0..3 {
                        let replay = |port| {
                            let mut events = [0; MAX_EVENTS];
                            let len = run(
                                port,
                                attributes,
                                startup,
                                machine,
                                removal,
                                events.as_mut_ptr(),
                            );
                            events[..len].to_vec()
                        };
                        assert_eq!(
                            replay(1),
                            replay(0),
                            "attributes={attributes}, startup={startup}, machine={machine}, removal={removal}",
                        );
                    }
                }
            }
        }
        assert_eq!(dlclose(handle), 0);
    }
    println!("225 archived X11 group lifecycle cases matched");
}

const HEADER: &str = r#"
#include <glib.h>
#include <stdarg.h>
#include <stdint.h>
#include <string.h>

typedef unsigned long Window;
typedef Window Atom;

typedef struct {
    void *xdisplay;
    GHashTable *groups_by_leader;
    Window indexed_leader;
    Atom atom_WM_CLIENT_MACHINE, atom__NET_WM_PID, atom__NET_STARTUP_ID;
} MetaX11Display;

typedef struct {
    MetaX11Display *x11_display;
    Window group_leader;
    GSList *windows;
    int refcount;
    char *wm_client_machine, *startup_id;
} MetaGroup;

typedef struct { MetaGroup *group; } MetaWindowX11Private;
typedef struct { MetaX11Display *x11_display; } Display;
typedef struct {
    Display *display;
    const char *desc;
    Window leader, xid;
    MetaWindowX11Private priv;
} MetaWindow;

typedef struct { int type; union { char *str; } v; } MetaPropValue;
typedef void xcb_connection_t;
typedef struct { int error; } xcb_generic_error_t;
typedef struct { uint32_t your_event_mask; } xcb_get_window_attributes_reply_t;

enum {
    None = 0, META_PROP_VALUE_INVALID = 0, META_DEBUG_X11 = 1,
    XCB_CW_EVENT_MASK = 2048, XCB_EVENT_MASK_PROPERTY_CHANGE = 4194304,
};
enum {
    ALLOCATE = 1, QUERY, SUBSCRIBE, REGISTER, RELOAD, CREATE, DESTROY,
    UNREGISTER, FREE_GROUP, FREE_MACHINE, FREE_STARTUP, JOIN, LEAVE,
    MACHINE = 20, STARTUP = 30, MEMBERSHIP = 40,
};

static struct {
    int port, attributes;
    int *trace;
    size_t count;
    MetaGroup *allocated;
    const char *machine, *startup;
} fixture;

static const char property_bytes[] = { 'x', (char) 0xff, 0 };
static const char *values[] = { NULL, NULL, "", "class", property_bytes };

static void record(int event)
{
    g_assert(fixture.count < 96);
    fixture.trace[fixture.count++] = event;
}

static int string_tag(const char *text)
{
    if (!text || strcmp(text, "unset") == 0)
        return 0;
    for (int tag = 2; tag < (int) G_N_ELEMENTS(values); tag++)
        if (strcmp(text, values[tag]) == 0)
            return tag;
    g_assert_not_reached();
}

void *__real_g_malloc(size_t size);
void __real_g_free(void *memory);

static void *track_allocation(void *memory)
{
    g_assert_null(fixture.allocated);
    fixture.allocated = memory;
    record(ALLOCATE);
    return memory;
}

void *__wrap_g_malloc(size_t size)
{
    return track_allocation(__real_g_malloc(size));
}

void __wrap_g_free(void *memory)
{
    if (memory && memory == fixture.allocated) {
        g_assert_null(fixture.machine);
        g_assert_null(fixture.startup);
        fixture.allocated = NULL;
        record(FREE_GROUP);
    } else if (memory && memory == fixture.machine) {
        fixture.machine = NULL;
        record(FREE_MACHINE);
    } else if (memory && memory == fixture.startup) {
        fixture.startup = NULL;
        record(FREE_STARTUP);
    }
    __real_g_free(memory);
}

#undef g_new0
#define g_new0(type, count) track_allocation(g_malloc0(sizeof(type) * (count)))

MetaGroup *gr8_x11_group_new(MetaX11Display *, Window);
void gr8_x11_group_free(MetaGroup *);
void gr8_x11_group_ref(MetaGroup *);
int gr8_x11_group_release(MetaGroup *);
MetaX11Display *gr8_x11_group_display(const MetaGroup *);
Window gr8_x11_group_leader(const MetaGroup *);
void gr8_x11_group_add_window(MetaGroup *, MetaWindow *);
void gr8_x11_group_remove_window(MetaGroup *, MetaWindow *);
GSList *gr8_x11_group_list_windows(const MetaGroup *);
const char *gr8_x11_group_startup_id(const MetaGroup *);
const char *gr8_x11_group_set_startup_id(MetaGroup *, const char *);
const char *gr8_x11_group_set_client_machine(MetaGroup *, const char *);
G_DEFINE_AUTOPTR_CLEANUP_FUNC(MetaGroup, gr8_x11_group_free)

static xcb_connection_t *XGetXCBConnection(void *display) { return display; }

static Window xcb_get_window_attributes(xcb_connection_t *connection, Window leader)
{
    g_assert_nonnull(connection);
    g_assert_cmpuint(leader, ==, 91);
    record(QUERY);
    return leader;
}

static xcb_get_window_attributes_reply_t *xcb_get_window_attributes_reply(
    xcb_connection_t *connection, Window cookie, xcb_generic_error_t **error)
{
    g_assert_nonnull(connection);
    g_assert_cmpuint(cookie, ==, 91);
    if (fixture.attributes == 1)
        *error = g_malloc0(sizeof **error);
    if (fixture.attributes != 0)
        return NULL;
    xcb_get_window_attributes_reply_t *result = g_malloc0(sizeof *result);
    result->your_event_mask = 17;
    return result;
}

static void xcb_change_window_attributes(xcb_connection_t *connection,
                                         Window leader, int kind,
                                         const uint32_t *events)
{
    g_assert_nonnull(connection);
    g_assert_cmpuint(leader, ==, 91);
    g_assert_cmpint(kind, ==, XCB_CW_EVENT_MASK);
    g_assert_cmpuint(events[0], ==, 17 | XCB_EVENT_MASK_PROPERTY_CHANGE);
    record(SUBSCRIBE);
}

static guint meta_unsigned_long_hash(gconstpointer p) { return *(const Window *) p; }
static gboolean meta_unsigned_long_equal(gconstpointer a, gconstpointer b)
{
    return *(const Window *) a == *(const Window *) b;
}

static gboolean register_group(GHashTable *table, Window *key, MetaGroup *group)
{
    g_assert_cmpuint(*key, ==, 91);
    g_assert_true(group == fixture.allocated);
    record(REGISTER);
    return g_hash_table_insert(table, key, group);
}

static gboolean unregister_group(GHashTable *table, Window *key)
{
    g_assert_cmpuint(*key, ==, 91);
    g_assert_true(g_hash_table_lookup(table, key) == fixture.allocated);
    record(UNREGISTER);
    return g_hash_table_remove(table, key);
}

static void meta_x11_display_register_group(MetaX11Display *display,
                                            Window leader, MetaGroup *group)
{
    g_assert_true(display == gr8_x11_group_display(group));
    g_assert_cmpuint(leader, ==, gr8_x11_group_leader(group));
    g_assert_null(display->groups_by_leader);
    display->indexed_leader = leader;
    display->groups_by_leader = g_hash_table_new(meta_unsigned_long_hash,
                                                 meta_unsigned_long_equal);
    g_assert_true(register_group(display->groups_by_leader, &display->indexed_leader, group));
}

static void meta_x11_display_unregister_group(MetaX11Display *display, Window leader)
{
    g_assert_true(unregister_group(display->groups_by_leader, &leader));
    g_clear_pointer(&display->groups_by_leader, g_hash_table_destroy);
}

#define g_hash_table_insert register_group
#define g_hash_table_remove unregister_group

static gboolean meta_x11_display_has_groups(MetaX11Display *display)
{
    return display->groups_by_leader != NULL;
}

static MetaGroup *meta_x11_display_lookup_group(MetaX11Display *display, Window leader)
{
    return g_hash_table_lookup(display->groups_by_leader, &leader);
}

#define META_WINDOW_X11(window) (window)
static MetaWindow *meta_window_find_root_ancestor(MetaWindow *window) { return window; }
static Window meta_window_x11_get_xgroup_leader(MetaWindow *window) { return window->leader; }
static Window meta_window_x11_get_xwindow(MetaWindow *window) { return window->xid; }
static MetaGroup *meta_window_x11_get_group(MetaWindow *window) { return window->priv.group; }
static MetaWindowX11Private *meta_window_x11_get_private(MetaWindow *window)
{
    return &window->priv;
}

static void meta_group_reload_properties(MetaGroup *group, Atom *properties, int count);

static void meta_topic(int kind, const char *format, ...)
{
    g_assert_cmpint(kind, ==, META_DEBUG_X11);
    va_list arguments;
    va_start(arguments, format);
    if (g_str_has_prefix(format, "Group has")) {
        gboolean machine = g_str_has_prefix(format, "Group has client");
        const char *value = va_arg(arguments, const char *);
        int tag = string_tag(value);
        const char **slot = machine ? &fixture.machine : &fixture.startup;
        g_assert_null(*slot);
        if (tag != 0)
            *slot = value;
        record((machine ? MACHINE : STARTUP) + tag);
    } else {
        if (g_str_has_prefix(format, "Adding")) {
            record(JOIN + 100 * (va_arg(arguments, const char *)[0] - '1'));
        } else if (g_str_has_prefix(format, "Removing")) {
            record(LEAVE + 100 * (va_arg(arguments, const char *)[0] - '1'));
        } else {
            record(g_str_has_prefix(format, "Created") ? CREATE : DESTROY);
        }
        g_assert_cmpuint(va_arg(arguments, Window), ==, 91);
    }
    va_end(arguments);
}
"#;

const DRIVER: &str = r#"
static void reload(MetaGroup *group, gboolean machine, int tag)
{
    MetaPropValue value = {
        .type = tag == 0 ? META_PROP_VALUE_INVALID : 1,
        .v.str = (char *) (tag == 0 ? values[4] : values[tag]),
    };
    if (machine) {
        if (fixture.port)
            current_reload_wm_client_machine(group, &value);
        else
            archived_reload_wm_client_machine(group, &value);
    } else {
        if (fixture.port)
            current_reload_net_startup_id(group, &value);
        else
            archived_reload_net_startup_id(group, &value);
    }
}

static void meta_group_reload_properties(MetaGroup *group, Atom *properties, int count)
{
    g_assert_cmpint(count, ==, 3);
    g_assert_cmpuint(properties[0], ==, 71);
    g_assert_cmpuint(properties[1], ==, 72);
    g_assert_cmpuint(properties[2], ==, 73);
    record(RELOAD);
    reload(group, TRUE, 3);
    reload(group, FALSE, 4);
}

static void observe(GSList *rows)
{
    int order = 0;
    for (GSList *row = rows; row; row = row->next) {
        MetaWindow *window = row->data;
        order = order * 10 + window->desc[0] - '0';
    }
    record(MEMBERSHIP + 1000 * order);
}

size_t run_case(int port, int attributes, int startup, int machine,
                int removal, int events[96])
{
    g_assert_null(fixture.allocated);
    fixture.port = port;
    fixture.attributes = attributes;
    fixture.trace = events;
    fixture.count = 0;
    void (*compute)(MetaWindow *) = port ? current_meta_window_x11_compute_group
                                       : archived_meta_window_x11_compute_group;
    void (*remove)(MetaWindow *) = port ? current_remove_window_from_group
                                      : archived_remove_window_from_group;
    GSList *(*list)(MetaGroup *) = port ? current_meta_group_list_windows
                                      : archived_meta_group_list_windows;
    const char *(*get_startup)(MetaGroup *) = port ? current_meta_group_get_startup_id
                                                  : archived_meta_group_get_startup_id;
    MetaX11Display x11 = {
        .xdisplay = &x11,
        .atom_WM_CLIENT_MACHINE = 71,
        .atom__NET_WM_PID = 72,
        .atom__NET_STARTUP_ID = 73,
    };
    Display display = { &x11 };
    MetaWindow windows[] = {
        { &display, "1", 91, 101, { NULL } },
        { &display, "2", 91, 102, { NULL } },
        { &display, "3", 91, 103, { NULL } },
    };
    compute(&windows[0]);
    if (attributes != 0) {
        g_assert_null(windows[0].priv.group);
        g_assert_null(x11.groups_by_leader);
        g_assert_null(fixture.allocated);
        return fixture.count;
    }

    MetaGroup *group = windows[0].priv.group;
    g_assert_nonnull(group);
    g_assert_cmpint(string_tag(get_startup(group)), ==, 4);
    for (int i = 1; i < 3; i++) {
        compute(&windows[i]);
        g_assert_true(windows[i].priv.group == group);
    }
    reload(group, FALSE, startup);
    reload(group, TRUE, machine);
    g_assert_cmpint(string_tag(get_startup(group)), ==, startup < 2 ? 0 : startup);

    GSList *saved = list(group);
    observe(saved);
    for (int i = 0; i < 3; i++) {
        remove(&windows[(i + removal) % 3]);
        if (i < 2) {
            g_assert_true(meta_x11_display_lookup_group(&x11, 91) == group);
            GSList *current = list(group);
            observe(current);
            g_slist_free(current);
        }
    }
    observe(saved);
    g_slist_free(saved);
    g_assert_null(x11.groups_by_leader);
    g_assert_null(fixture.allocated);
    return fixture.count;
}
"#;
