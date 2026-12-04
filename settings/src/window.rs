use crate::preferences::{Layout, Store, Values};
use adw::prelude::*;
use gtk::{Orientation::*, accessible::Property};
use std::{cell::RefCell, rc::Rc};

// Two groups share these actions. Their access keys must be unique window-wide.
const ACTIONS: [(&str, [&str; 2]); 7] = [
    ("toggle-maximize", ["_Toggle maximize", "To_ggle maximize"]),
    (
        "toggle-maximize-horizontally",
        ["Toggle full _width", "Toggle _full width"],
    ),
    (
        "toggle-maximize-vertically",
        ["Toggle full _height", "Toggle full h_eight"],
    ),
    ("minimize", ["M_inimize", "Minimi_ze"]),
    ("menu", ["Open window men_u", "O_pen window menu"]),
    ("lower", ["_Send to back", "Send to bac_k"]),
    ("none", ["N_o action", "No a_ction"]),
];
const LEFT: &str = "_Left";
const RIGHT: &str = "_Right";
const MINIMIZE: &str = "Mi_nimize Button";
const MAXIMIZE: &str = "Ma_ximize Button";
const CLICKS: [&str; 2] = ["Dou_ble Click", "_Middle Click"];
const APPLY: &str = "_Apply";
const DISCARD: &str = "_Discard";

struct Choices {
    row: adw::ExpanderRow,
    buttons: Vec<gtk::CheckButton>,
}

impl Choices {
    fn new(i: usize) -> Self {
        let row = adw::ExpanderRow::builder()
            .title(CLICKS[i])
            .use_underline(true)
            .use_markup(false)
            .build();
        let mut buttons = Vec::new();
        for (_, labels) in ACTIONS {
            let button = gtk::CheckButton::new();
            if let Some(first) = buttons.first() {
                button.set_group(Some(first));
            }
            let choice = adw::ActionRow::builder()
                .title(labels[i])
                .use_underline(true)
                .activatable_widget(&button)
                .build();
            choice.add_prefix(&button);
            row.add_row(&choice);
            buttons.push(button);
        }
        Self { row, buttons }
    }
}

struct Editor {
    store: Rc<Store>,
    original: RefCell<Values>,
    left: gtk::ToggleButton,
    right: gtk::ToggleButton,
    minimize: adw::SwitchRow,
    maximize: adw::SwitchRow,
    clicks: [Choices; 2],
    preview: gtk::CenterBox,
    message: gtk::Label,
    apply: gtk::Button,
    discard: gtk::Button,
}

impl Editor {
    fn reload(&self) {
        let values = self.store.read();
        self.original.replace(values.clone());
        let layout = Layout::parse(&values[0]);
        self.left.set_active(layout.is_some_and(|l| l.left));
        self.right.set_active(layout.is_some_and(|l| !l.left));
        self.minimize.set_active(layout.is_some_and(|l| l.minimize));
        self.maximize.set_active(layout.is_some_and(|l| l.maximize));
        let editable = layout.is_some() && self.store.writable(0);
        self.left.set_sensitive(editable);
        self.right.set_sensitive(editable);
        self.minimize.set_sensitive(editable);
        self.maximize.set_sensitive(editable);
        for (i, choices) in self.clicks.iter().enumerate() {
            let index = ACTIONS.iter().position(|(key, _)| *key == values[i + 1]);
            choices
                .row
                .set_sensitive(index.is_some() && self.store.writable(i + 1));
            if let Some(index) = index {
                choices.buttons[index].set_active(true);
            } else {
                choices.row.set_expanded(false);
            }
        }
        self.refresh();
    }

    fn values(&self) -> Values {
        let mut values = self.original.borrow().clone();
        if let Some(mut layout) = Layout::parse(&values[0]) {
            layout.left = self.left.is_active();
            layout.minimize = self.minimize.is_active();
            layout.maximize = self.maximize.is_active();
            values[0] = layout.encode();
        }
        for (i, choices) in self.clicks.iter().enumerate() {
            if choices.row.is_sensitive()
                && let Some(index) = choices.buttons.iter().position(|b| b.is_active())
            {
                values[i + 1] = ACTIONS[index].0.into();
            }
        }
        values
    }

    fn refresh(&self) {
        let values = self.values();
        let dirty = values != *self.original.borrow();
        self.apply.set_sensitive(dirty);
        self.discard.set_sensitive(dirty);
        self.message
            .set_label(if dirty { "Unapplied changes" } else { "" });
        for (i, choices) in self.clicks.iter().enumerate() {
            let value = &values[i + 1];
            let label = ACTIONS.iter().find(|a| a.0 == value).map_or_else(
                || format!("Read-only · {value}"),
                |a| a.1[i].replace('_', ""),
            );
            choices.row.set_subtitle(&label);
        }

        self.preview.set_start_widget(gtk::Widget::NONE);
        self.preview.set_end_widget(gtk::Widget::NONE);
        if let Some(layout) = Layout::parse(&values[0]) {
            let title = gtk::Label::new(Some("Preview"));
            title.add_css_class("heading");
            title.set_ellipsize(gtk::pango::EllipsizeMode::End);
            self.preview.set_center_widget(Some(&title));
            let icons = gtk::Box::new(Horizontal, 6);
            for button in layout.buttons() {
                let icon = gtk::Image::from_icon_name(&format!("window-{button}-symbolic"));
                icon.add_css_class("preview-icon");
                icon.update_property(&[Property::Label(button)]);
                icons.append(&icon);
            }
            if layout.left {
                self.preview.set_start_widget(Some(&icons));
            } else {
                self.preview.set_end_widget(Some(&icons));
            }
        } else {
            let label = gtk::Label::new(Some(&format!("Custom layout (read-only)\n{}", values[0])));
            label.set_wrap(true);
            label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            label.set_selectable(true);
            self.preview.set_center_widget(Some(&label));
        }
    }

    fn connect(self: &Rc<Self>) {
        for switch in [&self.minimize, &self.maximize] {
            let weak = Rc::downgrade(self);
            switch.connect_active_notify(move |_| {
                if let Some(e) = weak.upgrade() {
                    e.refresh();
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.left.connect_toggled(move |_| {
            if let Some(e) = weak.upgrade() {
                e.refresh();
            }
        });
        for choices in &self.clicks {
            for button in &choices.buttons {
                let weak = Rc::downgrade(self);
                button.connect_toggled(move |button| {
                    if button.is_active()
                        && let Some(e) = weak.upgrade()
                    {
                        e.refresh();
                    }
                });
            }
        }
        let weak = Rc::downgrade(self);
        self.discard.connect_clicked(move |_| {
            if let Some(e) = weak.upgrade() {
                e.reload();
                e.message.set_label("Changes discarded");
            }
        });
        let weak = Rc::downgrade(self);
        self.apply.connect_clicked(move |_| {
            if let Some(e) = weak.upgrade() {
                let result = e.store.apply(&e.original.borrow(), &e.values());
                match result {
                    Ok(()) => {
                        e.reload();
                        e.message.set_label(if e.store.is_live() {
                            "Changes applied"
                        } else {
                            "Applied in demo"
                        });
                    }
                    Err(error) => e.message.set_label(&error),
                }
            }
        });
    }

    fn page(&self) -> adw::PreferencesPage {
        let page = adw::PreferencesPage::new();
        let intro = adw::PreferencesGroup::builder()
            .description(if self.store.is_live() {
                "Apply updates this desktop’s window settings."
            } else {
                "Changes last until this window closes."
            })
            .build();
        self.preview.add_css_class("card");
        self.preview.add_css_class("preview");
        self.preview.set_direction(gtk::TextDirection::Ltr);
        let canvas = gtk::Box::new(Vertical, 0);
        canvas.add_css_class("preview-canvas");
        canvas.append(&self.preview);
        intro.add(&canvas);
        page.add(&intro);

        let buttons = adw::PreferencesGroup::builder()
            .title("Title Bar Buttons")
            .build();
        let position = adw::ActionRow::builder().title("Position").build();
        let side = gtk::Box::new(Horizontal, 0);
        side.add_css_class("linked");
        side.set_valign(gtk::Align::Center);
        self.right.set_group(Some(&self.left));
        side.append(&self.left);
        side.append(&self.right);
        position.add_suffix(&side);
        buttons.add(&position);
        buttons.add(&self.minimize);
        buttons.add(&self.maximize);
        page.add(&buttons);

        let actions = adw::PreferencesGroup::builder()
            .title("Title Bar Actions")
            .build();
        for choices in &self.clicks {
            actions.add(&choices.row);
        }
        let hint = gtk::Label::new(Some("Some apps use their own window controls."));
        hint.set_wrap(true);
        hint.set_xalign(0.0);
        hint.set_margin_top(12);
        actions.add(&hint);
        page.add(&actions);
        page
    }
}

pub fn show(app: &adw::Application, store: Rc<Store>) {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("GR8 Settings")
        .default_width(580)
        .default_height(680)
        .build();
    window.add_css_class("gr8-editor");
    let css = gtk::CssProvider::new();
    css.load_from_string(include_str!("window.css"));
    gtk::style_context_add_provider_for_display(
        &gtk::prelude::WidgetExt::display(&window),
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let toolbar = adw::ToolbarView::new();
    window.set_content(Some(&toolbar));
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new(
        "Window Controls",
        if store.is_live() {
            "GR8 Settings · Live Mode"
        } else {
            "GR8 Settings · Demo Mode"
        },
    )));
    toolbar.add_top_bar(&header);

    let switch = |title: &str| {
        adw::SwitchRow::builder()
            .title(title)
            .use_underline(true)
            .build()
    };
    let editor = Rc::new(Editor {
        original: RefCell::new(store.read()),
        store,
        left: gtk::ToggleButton::with_mnemonic(LEFT),
        right: gtk::ToggleButton::with_mnemonic(RIGHT),
        minimize: switch(MINIMIZE),
        maximize: switch(MAXIMIZE),
        clicks: std::array::from_fn(Choices::new),
        preview: gtk::CenterBox::new(),
        message: gtk::Label::builder()
            .hexpand(true)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .accessible_role(gtk::AccessibleRole::Status)
            .build(),
        apply: gtk::Button::with_mnemonic(APPLY),
        discard: gtk::Button::with_mnemonic(DISCARD),
    });
    toolbar.set_content(Some(&editor.page()));
    let footer = gtk::Box::new(Horizontal, 12);
    footer.add_css_class("toolbar");
    footer.append(&editor.discard);
    footer.append(&editor.message);
    footer.append(&editor.apply);
    editor.apply.add_css_class("suggested-action");
    editor.discard.add_css_class("raised");
    toolbar.add_bottom_bar(&footer);
    editor.connect();
    // The window owns the editor, and child signal handlers only borrow it.
    window.connect_realize(move |_| editor.reload());
    window.present();
}

#[test]
fn access_keys_are_unique() {
    let mut used = std::collections::HashSet::new();
    for label in [LEFT, RIGHT, MINIMIZE, MAXIMIZE, APPLY, DISCARD]
        .into_iter()
        .chain(CLICKS)
        .chain(ACTIONS.into_iter().flat_map(|(_, labels)| labels))
    {
        let (_, marked) = label.split_once('_').unwrap();
        assert!(
            used.insert(marked.chars().next().unwrap().to_ascii_lowercase()),
            "{label}"
        );
    }
}
