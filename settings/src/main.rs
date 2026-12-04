mod preferences;
mod window;

use gtk::{gio, glib, prelude::*};
use preferences::Store;

const USAGE: &str = "Usage: gr8-settings [--live]\n\
    Default: use a private, temporary GSettings profile.\n\
    --live: Apply writes window preferences to the current user's GSettings backend.";

fn main() -> glib::ExitCode {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let live = match args.as_slice() {
        [] => false,
        [flag] if flag == "--live" => true,
        [flag] if flag == "--help" => {
            println!("{USAGE}");
            return glib::ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("{USAGE}");
            return glib::ExitCode::FAILURE;
        }
    };
    let store = match Store::open(live) {
        Ok(store) => std::rc::Rc::new(store),
        Err(error) => {
            eprintln!("{error}");
            return glib::ExitCode::FAILURE;
        }
    };
    // A demo launch must never activate another instance in live mode.
    let app = adw::Application::builder()
        .application_id("io.github.pluseight8.GR8.Settings")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.set_accels_for_action("window.close", &["<Control>w"]);
    app.add_action_entries([gio::ActionEntry::builder("quit")
        .activate(|app: &adw::Application, _, _| app.quit())
        .build()]);
    app.set_accels_for_action("app.quit", &["<Control>q"]);
    app.connect_activate(move |app| window::show(app, store.clone()));
    app.run_with_args(&["gr8-settings"])
}
