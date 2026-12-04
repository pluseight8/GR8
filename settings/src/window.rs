use crate::preferences::{ACTIONS, Layout, Store, Values};
use gtk::{Orientation::*, accessible::Property, prelude::*};
use std::{cell::RefCell, rc::Rc};

struct Editor {
    store: Rc<Store>,
    original: RefCell<Values>,
    position: gtk::DropDown,
    minimize: gtk::Switch,
    maximize: gtk::Switch,
    clicks: [gtk::DropDown; 2],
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
        self.position
            .set_selected(layout.map_or(gtk::INVALID_LIST_POSITION, |l| u32::from(!l.left)));
        self.minimize.set_active(layout.is_some_and(|l| l.minimize));
        self.maximize.set_active(layout.is_some_and(|l| l.maximize));
        let editable = layout.is_some() && self.store.writable(0);
        self.position.set_sensitive(editable);
        self.minimize.set_sensitive(editable);
        self.maximize.set_sensitive(editable);
        for (i, dropdown) in self.clicks.iter().enumerate() {
            let index = ACTIONS.iter().position(|(key, _)| *key == values[i + 1]);
            if let Some(index) = index {
                dropdown.set_model(Some(&gtk::StringList::new(&ACTIONS.map(|a| a.1))));
                dropdown.set_selected(index as u32);
            } else {
                dropdown.set_model(Some(&gtk::StringList::new(&[&values[i + 1]])));
                dropdown.set_selected(0);
            }
            dropdown.set_sensitive(index.is_some() && self.store.writable(i + 1));
        }
        self.refresh();
    }

    fn values(&self) -> Values {
        let mut values = self.original.borrow().clone();
        if let Some(mut layout) = Layout::parse(&values[0]) {
            layout.left = self.position.selected() == 0;
            layout.minimize = self.minimize.is_active();
            layout.maximize = self.maximize.is_active();
            values[0] = layout.encode();
        }
        for (i, dropdown) in self.clicks.iter().enumerate() {
            if dropdown.is_sensitive()
                && let Some(action) = ACTIONS.get(dropdown.selected() as usize)
            {
                values[i + 1] = action.0.into();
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

        self.preview.set_start_widget(gtk::Widget::NONE);
        self.preview.set_end_widget(gtk::Widget::NONE);
        if let Some(layout) = Layout::parse(&values[0]) {
            self.preview
                .set_center_widget(Some(&gtk::Label::new(Some("Preview"))));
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
}

fn text(page: &gtk::Box, caption: &str, class: &str) {
    let label = gtk::Label::new(Some(caption));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.add_css_class(class);
    page.append(&label);
}

fn group(page: &gtk::Box, title: &str) -> gtk::Box {
    text(page, title, "section");
    let card = gtk::Box::new(Vertical, 0);
    card.add_css_class("settings-card");
    page.append(&card);
    card
}

fn row(card: &gtk::Box, title: &str, control: &impl IsA<gtk::Widget>) {
    if card.first_child().is_some() {
        card.append(&gtk::Separator::new(Horizontal));
    }
    let line = gtk::Box::new(Horizontal, 12);
    line.add_css_class("setting");
    let label = gtk::Label::with_mnemonic(title);
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_wrap(true);
    label.set_mnemonic_widget(Some(control));
    control
        .upcast_ref::<gtk::Widget>()
        .update_property(&[Property::Label(&label.text())]);
    control.set_valign(gtk::Align::Center);
    line.append(&label);
    line.append(control);
    card.append(&line);
}

pub fn show(app: &gtk::Application, store: Rc<Store>) {
    let live = store.is_live();
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("GR8 Settings")
        .default_width(560)
        .default_height(690)
        .build();
    window.set_titlebar(Some(&gtk::HeaderBar::new()));
    let css = gtk::CssProvider::new();
    css.load_from_string(include_str!("window.css"));
    gtk::style_context_add_provider_for_display(
        &gtk::prelude::WidgetExt::display(&window),
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let root = gtk::Box::new(Vertical, 0);
    window.set_child(Some(&root));
    let page = gtk::Box::new(Vertical, 8);
    page.add_css_class("settings-page");
    root.append(
        &gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&page)
            .build(),
    );
    text(&page, "Window controls", "page-title");
    text(
        &page,
        if live {
            "Live mode · Apply changes your desktop settings."
        } else {
            "Demo mode · Changes last until you close this window."
        },
        "mode",
    );

    let editor = Rc::new(Editor {
        original: RefCell::new(store.read()),
        store,
        position: gtk::DropDown::from_strings(&["Left", "Right"]),
        minimize: gtk::Switch::new(),
        maximize: gtk::Switch::new(),
        clicks: std::array::from_fn(|_| gtk::DropDown::from_strings(&[])),
        preview: gtk::CenterBox::new(),
        message: gtk::Label::builder()
            .hexpand(true)
            .xalign(0.0)
            .wrap(true)
            .accessible_role(gtk::AccessibleRole::Status)
            .build(),
        apply: gtk::Button::with_mnemonic("_Apply"),
        discard: gtk::Button::with_mnemonic("_Discard"),
    });
    let canvas = gtk::Box::new(Vertical, 0);
    canvas.add_css_class("preview-canvas");
    editor.preview.add_css_class("preview");
    editor.preview.set_direction(gtk::TextDirection::Ltr);
    canvas.append(&editor.preview);
    page.append(&canvas);
    let buttons = group(&page, "Title bar buttons");
    row(&buttons, "_Position", &editor.position);
    row(&buttons, "Show mi_nimize", &editor.minimize);
    row(&buttons, "Show ma_ximize", &editor.maximize);
    let actions = group(&page, "Title bar actions");
    row(&actions, "Dou_ble click", &editor.clicks[0]);
    row(&actions, "_Middle click", &editor.clicks[1]);
    text(&page, "Some apps use their own window controls.", "hint");
    let footer = gtk::Box::new(Horizontal, 8);
    footer.add_css_class("footer");
    footer.append(&editor.message);
    footer.append(&editor.discard);
    footer.append(&editor.apply);
    editor.apply.add_css_class("suggested-action");
    root.append(&footer);

    for switch in [&editor.minimize, &editor.maximize] {
        let weak = Rc::downgrade(&editor);
        switch.connect_active_notify(move |_| {
            if let Some(e) = weak.upgrade() {
                e.refresh();
            }
        });
    }
    for dropdown in [&editor.position, &editor.clicks[0], &editor.clicks[1]] {
        let weak = Rc::downgrade(&editor);
        dropdown.connect_selected_notify(move |_| {
            if let Some(e) = weak.upgrade() {
                e.refresh();
            }
        });
    }
    let weak = Rc::downgrade(&editor);
    editor.discard.connect_clicked(move |_| {
        if let Some(e) = weak.upgrade() {
            e.reload();
        }
    });
    let weak = Rc::downgrade(&editor);
    editor.apply.connect_clicked(move |_| {
        if let Some(e) = weak.upgrade() {
            let result = e.store.apply(&e.original.borrow(), &e.values());
            match result {
                Ok(()) => {
                    e.reload();
                    e.message.set_label(if live {
                        "Changes applied"
                    } else {
                        "Applied in demo"
                    });
                }
                Err(error) => e.message.set_label(&error),
            }
        }
    });
    // The window owns the editor, and child signal handlers only borrow it.
    window.connect_realize(move |_| editor.reload());
    window.present();
}
