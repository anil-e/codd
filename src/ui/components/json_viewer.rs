use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gettextrs::gettext;
use libadwaita as adw;
use libadwaita::prelude::*;
use relm4::gtk::{self, gdk, gio, glib};
use sourceview5::prelude::*;

use crate::models::json::{self, Node};

pub(super) fn append(
    dialog: &adw::Dialog,
    content: &gtk::Box,
    controls: &gtk::Box,
    value: &str,
    column: &str,
    editable: bool,
) -> gtk::TextView {
    let modes = adw::ToggleGroup::builder()
        .homogeneous(true)
        .halign(gtk::Align::Start)
        .hexpand(true)
        .build();

    modes.add(adw::Toggle::builder().label(gettext("Tree")).build());
    modes.add(adw::Toggle::builder().label("JSON").build());
    modes.set_active(u32::from(editable));
    controls.append(&modes);

    let buffer = sourceview5::Buffer::new(None);
    let language = sourceview5::LanguageManager::default().language("json");
    buffer.set_language(language.as_ref());
    buffer.set_highlight_syntax(true);
    buffer.set_highlight_matching_brackets(true);
    buffer.set_text(value);
    buffer.place_cursor(&buffer.start_iter());

    let style = adw::StyleManager::default();

    style
        .bind_property("dark", &buffer, "style-scheme")
        .transform_to(|_, dark: bool| {
            let name = if dark { "Adwaita-dark" } else { "Adwaita" };
            sourceview5::StyleSchemeManager::default().scheme(name)
        })
        .sync_create()
        .build();

    let view = sourceview5::View::builder()
        .buffer(&buffer)
        .editable(editable)
        .accepts_tab(false)
        .monospace(true)
        .show_line_numbers(true)
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(12)
        .bottom_margin(12)
        .left_margin(12)
        .right_margin(12)
        .build();

    view.upcast_ref::<gtk::Widget>()
        .update_property(&[gtk::accessible::Property::Label("JSON")]);

    let format = gtk::Button::builder()
        .icon_name("code-symbolic")
        .tooltip_text(gettext("Format JSON"))
        .css_classes(["flat"])
        .build();

    let search = gtk::ToggleButton::builder()
        .icon_name("system-search-symbolic")
        .tooltip_text(gettext("Search JSON"))
        .css_classes(["flat"])
        .build();

    let copy = gtk::MenuButton::builder()
        .icon_name("edit-copy-symbolic")
        .tooltip_text(gettext("Copy Path"))
        .css_classes(["flat"])
        .build();

    controls.append(&format);
    controls.append(&copy);
    controls.append(&search);

    let bar = gtk::SearchBar::new();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let entry = gtk::SearchEntry::new();
    entry.set_placeholder_text(Some(&gettext("Search JSON")));
    entry.set_hexpand(true);
    entry.set_width_chars(8);
    row.append(&entry);

    let matches = gtk::Label::builder()
        .accessible_role(gtk::AccessibleRole::Status)
        .css_classes(["caption", "dim-label"])
        .build();

    row.append(&matches);

    let navigation = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let previous = gtk::Button::from_icon_name("go-up-symbolic");
    let next = gtk::Button::from_icon_name("go-down-symbolic");
    previous.set_tooltip_text(Some(&gettext("Previous Match")));
    next.set_tooltip_text(Some(&gettext("Next Match")));
    navigation.add_css_class("linked");
    navigation.set_sensitive(false);
    navigation.append(&previous);
    navigation.append(&next);
    row.append(&navigation);
    bar.set_child(Some(&row));
    bar.connect_entry(&entry);
    content.append(&bar);

    search
        .bind_property("active", &bar, "search-mode-enabled")
        .bidirectional()
        .build();

    let status = gtk::Label::builder()
        .accessible_role(gtk::AccessibleRole::Status)
        .wrap(true)
        .visible(false)
        .css_classes(["caption", "error"])
        .build();

    content.append(&status);

    let stack = gtk::Stack::builder().vexpand(true).build();
    let tree = gtk::ScrolledWindow::builder().has_frame(true).build();

    let source = gtk::ScrolledWindow::builder()
        .has_frame(true)
        .child(&view)
        .build();

    stack.add_named(&tree, Some("tree"));
    stack.add_named(&source, Some("json"));

    let overlay = adw::ToastOverlay::new();
    overlay.set_child(Some(&stack));
    overlay.set_vexpand(true);
    content.append(&overlay);

    let paths = Rc::new(PathMenu {
        button: copy,
        column: column.to_string(),
        overlay: overlay.downgrade(),
    });

    let settings = sourceview5::SearchSettings::builder()
        .wrap_around(true)
        .build();

    let context = sourceview5::SearchContext::new(&buffer, Some(&settings));
    let first_match = Rc::new(Cell::new(false));

    context.connect_occurrences_count_notify(glib::clone!(
        #[weak]
        view,
        #[weak]
        matches,
        #[weak]
        navigation,
        #[strong]
        first_match,
        move |context| {
            let count = context.occurrences_count();
            navigation.set_sensitive(count > 0);

            if count < 0 || context.settings().search_text().is_none() {
                matches.set_label("");
            } else if count == 0 {
                matches.set_label(&gettext("No matches"));
            } else {
                matches.set_label(&count.to_string());

                if first_match.replace(false) {
                    let buffer = context.buffer();
                    buffer.place_cursor(&buffer.start_iter());
                    find(context, &view, false);
                }
            }
        }
    ));

    let tree_query = Rc::new(RefCell::new(None::<String>));

    let jump = glib::clone!(
        #[weak]
        modes,
        #[weak]
        view,
        #[strong]
        first_match,
        move |node: &Node| {
            modes.set_active(1);
            first_match.set(false);
            view.grab_focus();

            let range = node.selection();
            let buffer = view.buffer();
            let start = buffer.iter_at_offset(range.start);
            let end = buffer.iter_at_offset(range.end);

            buffer.select_range(&start, &end);
            view.scroll_to_mark(&buffer.get_insert(), 0.1, true, 0.0, 0.4);
        }
    );

    let refresh = {
        let tree_query = tree_query.clone();
        let stack = stack.clone();
        let format = format.clone();
        let tree = tree.clone();
        let buffer = buffer.clone();
        let status = status.clone();

        move |text_mode: bool, query: &str| {
            status.set_visible(false);
            stack.set_visible_child_name(if text_mode { "json" } else { "tree" });
            navigation.set_visible(text_mode);
            format.set_visible(text_mode);
            paths.button.set_visible(!text_mode);
            matches.set_visible(text_mode && !query.is_empty());
            first_match.set(text_mode && !query.is_empty());
            settings.set_search_text((text_mode && !query.is_empty()).then_some(query));

            if !text_mode && tree_query.borrow().as_deref() != Some(query) {
                tree_query.replace(Some(query.to_string()));
                show_tree(&tree, &buffer, query, paths.clone(), jump.clone());
            }
        }
    };

    refresh(editable, "");

    modes.connect_active_notify(glib::clone!(
        #[weak]
        entry,
        #[strong]
        refresh,
        move |modes| refresh(modes.active() == 1, &entry.text())
    ));

    entry.connect_search_changed(glib::clone!(
        #[weak]
        modes,
        move |entry| refresh(modes.active() == 1, &entry.text())
    ));

    for (button, backwards) in [(&previous, true), (&next, false)] {
        let context = context.clone();
        let view = view.clone();

        button.connect_clicked(move |_| find(&context, &view, backwards));
    }

    entry.connect_activate(move |_| {
        if next.is_sensitive() {
            next.emit_clicked();
        }
    });

    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);

    keys.connect_key_pressed(move |_, key, _, state| {
        if state.contains(gdk::ModifierType::CONTROL_MASK) && key == gdk::Key::f {
            bar.set_search_mode(true);
            entry.grab_focus();
            entry.select_region(0, -1);
        } else if key == gdk::Key::Escape && bar.is_search_mode() {
            bar.set_search_mode(false);
        } else if bar.is_search_mode()
            && matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
            && state.contains(gdk::ModifierType::SHIFT_MASK)
            && previous.is_sensitive()
            && entry
                .root()
                .and_then(|root| root.focus())
                .is_some_and(|focus| focus.is_ancestor(&entry))
        {
            previous.emit_clicked();
        } else {
            return glib::Propagation::Proceed;
        }

        glib::Propagation::Stop
    });

    dialog.add_controller(keys);

    buffer.connect_changed(glib::clone!(
        #[weak]
        status,
        move |_| {
            tree_query.take();
            status.set_visible(false);
        }
    ));

    format.connect_clicked(move |_| {
        let (start, end) = buffer.bounds();
        let text = buffer.text(&start, &end, true);

        match serde_json::from_str(&text) {
            Ok(value) => {
                let pretty = json::format_json(value, true);

                if pretty != text.as_str() {
                    buffer.begin_user_action();
                    buffer.delete(&mut buffer.start_iter(), &mut buffer.end_iter());
                    buffer.insert(&mut buffer.start_iter(), &pretty);
                    buffer.place_cursor(&buffer.start_iter());
                    buffer.end_user_action();
                }
            }
            Err(error) => {
                status.set_label(&format!("{}: {error}", gettext("Invalid JSON")));
                status.set_visible(true);
            }
        }
    });

    view.upcast()
}

fn find(context: &sourceview5::SearchContext, view: &sourceview5::View, backwards: bool) {
    let buffer = context.buffer();
    let cursor = buffer.iter_at_mark(&buffer.get_insert());
    let (start, end) = buffer.selection_bounds().unwrap_or((cursor, cursor));

    let found = if backwards {
        context.backward(&start)
    } else {
        context.forward(&end)
    };

    if let Some((mut start, end, _)) = found {
        buffer.select_range(&start, &end);
        view.scroll_to_iter(&mut start, 0.1, false, 0.0, 0.0);
    }
}

fn show_tree(
    scroller: &gtk::ScrolledWindow,
    buffer: &sourceview5::Buffer,
    query: &str,
    paths: Rc<PathMenu>,
    jump: impl Fn(&Node) + 'static,
) {
    let spinner = gtk::Spinner::builder()
        .spinning(true)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build();

    scroller.set_child(Some(&spinner));
    paths.button.set_sensitive(false);

    let (start, end) = buffer.bounds();
    let text = buffer.text(&start, &end, true).to_string();
    let query = query.to_string();
    let scroller = scroller.downgrade();
    let spinner = spinner.downgrade();

    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(move || {
            let nodes = json::tree(&text)?;
            let matching = (!query.is_empty()).then(|| json::matching_branches(&nodes, &query));

            Ok::<_, serde_json::Error>((nodes, matching))
        })
        .await;

        let Some(scroller) = scroller.upgrade().filter(|_| spinner.upgrade().is_some()) else {
            return;
        };

        let message = match result {
            Ok(Ok((nodes, matching)))
                if matching.as_ref().is_none_or(|m| m.first() == Some(&true)) =>
            {
                scroller.set_child(Some(&tree_view(nodes, matching, paths, jump)));
                return;
            }
            Ok(Ok(_)) => gettext("No matches"),
            Ok(Err(error)) => format!("{}: {error}", gettext("Invalid JSON")),
            Err(_) => gettext("Could not display the JSON tree."),
        };

        let status = gtk::Label::builder()
            .label(&message)
            .wrap(true)
            .margin_start(12)
            .margin_end(12)
            .css_classes(["dim-label"])
            .build();

        scroller.set_child(Some(&status));
    });
}

struct PathMenu {
    button: gtk::MenuButton,
    column: String,
    overlay: glib::WeakRef<adw::ToastOverlay>,
}

impl PathMenu {
    fn popover(&self, nodes: &[Node], index: usize) -> gtk::PopoverMenu {
        let (path, expression) = json::paths(nodes, index, &self.column);
        let menu = gio::Menu::new();
        let actions = gio::SimpleActionGroup::new();

        for (name, label, text) in [
            ("copy-path", gettext("Copy JSON Path"), Some(path)),
            (
                "copy-expression",
                gettext("Copy PostgreSQL Expression"),
                expression,
            ),
        ] {
            let Some(text) = text else {
                continue;
            };

            let action = gio::SimpleAction::new(name, None);
            let clipboard = self.button.display().clipboard();
            let overlay = self.overlay.clone();

            action.connect_activate(move |_, _| {
                clipboard.set_text(&text);

                if let Some(overlay) = overlay.upgrade() {
                    overlay.add_toast(adw::Toast::new(&gettext("Path copied.")));
                }
            });

            actions.add_action(&action);
            menu.append(Some(&label), Some(&format!("json.{name}")));
        }

        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        popover.insert_action_group("json", Some(&actions));

        popover
    }
}

fn tree_view(
    nodes: Vec<Node>,
    matching: Option<Vec<bool>>,
    paths: Rc<PathMenu>,
    jump: impl Fn(&Node) + 'static,
) -> gtk::ListView {
    let nodes = Rc::new(nodes);
    let root = gio::ListStore::new::<glib::BoxedAnyObject>();
    root.append(&glib::BoxedAnyObject::new(0usize));

    let model = gtk::TreeListModel::new(root, false, matching.is_some(), {
        let nodes = nodes.clone();

        move |item| {
            let index = *item
                .downcast_ref::<glib::BoxedAnyObject>()?
                .borrow::<usize>();
            let children = &nodes[index].children;

            if children.is_empty() {
                return None;
            }

            let items = gio::ListStore::new::<glib::BoxedAnyObject>();

            for &child in children {
                if matching.as_ref().is_none_or(|matches| matches[child]) {
                    items.append(&glib::BoxedAnyObject::new(child));
                }
            }

            (items.n_items() > 0).then(|| items.upcast())
        }
    });

    if let Some(row) = model.row(0) {
        row.set_expanded(true);
    }

    let selection = gtk::SingleSelection::new(Some(model.clone()));
    let factory = gtk::SignalListItemFactory::new();
    let list = gtk::ListView::new(Some(selection.clone()), Some(factory.clone()));

    let update_menu = glib::clone!(
        #[strong]
        paths,
        #[strong]
        nodes,
        move |selection: &gtk::SingleSelection| {
            let row = selection.selected_item().and_downcast::<gtk::TreeListRow>();

            let index = row
                .and_then(|row| row.item())
                .and_downcast::<glib::BoxedAnyObject>();

            paths.button.set_sensitive(index.is_some());

            if let Some(index) = index {
                let popover = paths.popover(&nodes, *index.borrow::<usize>());
                paths.button.set_popover(Some(&popover));
            }
        }
    );

    update_menu(&selection);
    selection.connect_selected_item_notify(update_menu);

    list.connect_activate(glib::clone!(
        #[strong]
        nodes,
        move |_, position| {
            if let Some(index) = model
                .row(position)
                .and_then(|row| row.item())
                .and_downcast::<glib::BoxedAnyObject>()
            {
                jump(&nodes[*index.borrow::<usize>()]);
            }
        }
    ));

    factory.connect_bind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };

        let Some(row) = item.item().and_downcast::<gtk::TreeListRow>() else {
            return;
        };

        let Some(index) = row.item().and_downcast::<glib::BoxedAnyObject>() else {
            return;
        };

        let index = *index.borrow::<usize>();
        let node = &nodes[index];
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        line.set_margin_top(5);
        line.set_margin_bottom(5);
        line.set_margin_end(12);

        if !node.key.is_empty() {
            let label = gtk::Label::builder()
                .label(&node.key)
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::Char)
                .css_classes(["heading"])
                .build();

            line.append(&label);
        }

        let count = node.children.len();

        let value = match node.value.as_str() {
            "{" => format!("{} ({count})", gettext("Object")),
            "[" => format!("{} ({count})", gettext("Array")),
            _ => node.value.clone(),
        };

        let label = gtk::Label::builder()
            .label(value)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .css_classes(["monospace"])
            .build();

        label.add_css_class(match node.value.as_str() {
            "{" | "[" => "dim-label",
            "null" => "json-null",
            "true" | "false" => "json-boolean",
            text if text.starts_with('"') => "json-string",
            _ => "json-number",
        });

        line.append(&label);

        let expander = gtk::TreeExpander::new();
        expander.set_list_row(Some(&row));
        expander.set_child(Some(&line));

        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_SECONDARY);
        click.set_propagation_phase(gtk::PropagationPhase::Capture);

        click.connect_pressed({
            let paths = paths.clone();
            let nodes = nodes.clone();
            let selection = selection.clone();

            move |gesture, _, x, y| {
                let Some(anchor) = gesture.widget() else {
                    return;
                };

                gesture.set_state(gtk::EventSequenceState::Claimed);
                selection.set_selected(row.position());

                let popover = paths.popover(&nodes, index);
                popover.set_has_arrow(false);
                popover.set_parent(&anchor);
                popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                popover.connect_closed(|popover| {
                    let popover = popover.clone();
                    glib::idle_add_local_once(move || popover.unparent());
                });

                popover.popup();
            }
        });

        expander.add_controller(click);
        item.set_child(Some(&expander));
    });

    list.update_property(&[gtk::accessible::Property::Label(&gettext("JSON Tree"))]);
    list
}
