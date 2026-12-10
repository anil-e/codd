mod picker_pane;

use std::cell::Cell;

use futures_util::future::{AbortHandle, Abortable};
use gettextrs::gettext;
use libadwaita as adw;
use libadwaita::prelude::*;
use relm4::gtk::{self, glib};
use sqlx::PgPool;

pub(super) use picker_pane::picker;

use crate::db::browser::references;
use crate::models::table_structure::TableForeignKey;

pub(super) fn relationship_button<T: 'static>(
    mut targets: Vec<(TableForeignKey, T)>,
    icon: &str,
    label: &str,
    activate: impl Fn(&gtk::Widget, &TableForeignKey, &T) + Clone + 'static,
) -> gtk::Widget {
    if targets.len() == 1 {
        let (key, value) = targets.pop().unwrap();
        let button = gtk::Button::from_icon_name(icon);
        let hint = format!(
            "{label}: {}.{}",
            key.referenced_schema, key.referenced_table
        );
        button.set_tooltip_text(Some(&hint));
        button.update_property(&[gtk::accessible::Property::Label(&hint)]);
        button.add_css_class("flat");
        button.connect_clicked(move |button| activate(button.upcast_ref(), &key, &value));

        return button.upcast();
    }

    let menu = gtk::MenuButton::builder()
        .icon_name(icon)
        .tooltip_text(label)
        .build();
    let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let popover = gtk::Popover::builder().child(&list).build();
    menu.set_popover(Some(&popover));
    menu.add_css_class("flat");
    menu.update_property(&[gtk::accessible::Property::Label(label)]);

    for (key, value) in targets {
        let button = gtk::Button::with_label(&format!(
            "{} ({}.{})",
            key.name, key.referenced_schema, key.referenced_table
        ));
        let menu = menu.downgrade();
        let activate = activate.clone();
        button.add_css_class("flat");

        button.connect_clicked(move |_| {
            if let Some(menu) = menu.upgrade() {
                menu.popdown();
                activate(menu.upcast_ref(), &key, &value);
            }
        });

        list.append(&button);
    }

    menu.upcast()
}

fn preview(text: &str, limit: usize) -> String {
    let mut chars = text.chars();

    let mut result: String = chars
        .by_ref()
        .take(limit)
        .map(|c| match c {
            '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}' => ' ',
            '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => '\u{fffd}',
            c if c.is_control() => '\u{fffd}',
            c => c,
        })
        .collect();

    if chars.next().is_some() {
        result.push('\u{2026}');
    }

    result
}

fn dialog_content(title: &str, fk: &TableForeignKey) -> (adw::Dialog, gtk::Box) {
    let dialog = adw::Dialog::builder()
        .title(title)
        .content_width(480)
        .content_height(480)
        .build();

    let table = format!(
        "{}.{}",
        preview(&fk.referenced_schema, 64),
        preview(&fk.referenced_table, 64)
    );

    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new(title, &table)));

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&content));
    dialog.set_child(Some(&toolbar));

    (dialog, content)
}

fn record_list(content: &gtk::Box) -> (gtk::ListBox, gtk::Label) {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .valign(gtk::Align::Start)
        .css_classes(["boxed-list"])
        .build();

    let status = gtk::Label::builder()
        .accessible_role(gtk::AccessibleRole::Status)
        .wrap(true)
        .margin_top(12)
        .margin_bottom(12)
        .build();

    list.set_placeholder(Some(&status));

    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&list)
        .build();

    content.append(&scroller);
    (list, status)
}

#[derive(Default)]
struct Load(Cell<Option<AbortHandle>>);

impl Load {
    fn cancel(&self) {
        if let Some(handle) = self.0.take() {
            handle.abort();
        }
    }

    fn start<T: Send + 'static>(
        &self,
        query: impl Future<Output = Result<T, sqlx::Error>> + Send + 'static,
        finished: impl FnOnce(Result<T, String>) + 'static,
    ) {
        self.cancel();

        let (handle, registration) = AbortHandle::new_pair();
        self.0.set(Some(handle.clone()));

        let task = relm4::spawn(Abortable::new(query, registration));

        glib::spawn_future_local(async move {
            let result = task.await;

            if handle.is_aborted() {
                return;
            }

            match result {
                Ok(Ok(Ok(value))) => finished(Ok(value)),
                Ok(Ok(Err(sqlx::Error::Database(e)))) if e.code().as_deref() == Some("42501") => {
                    finished(Err(gettext("Permission denied for the referenced record.")));
                }
                Ok(Err(_)) => (),
                _ => finished(Err(gettext("Could not load referenced data."))),
            }
        });
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub(super) fn pick(
    parent: &gtk::Widget,
    pool: PgPool,
    fk: TableForeignKey,
    on_select: impl FnOnce(Vec<String>) + 'static,
) {
    let (dialog, content) = dialog_content(&gettext("Choose a Record"), &fk);
    let selection = Cell::new(Some(on_select));

    let (pane, entry) = picker_pane::picker_content(
        pool,
        vec![fk],
        glib::clone!(
            #[weak]
            dialog,
            move |_, keys| {
                if let Some(select) = selection.take() {
                    dialog.close();
                    select(keys);
                }
            }
        ),
    );

    content.append(&pane);
    dialog.set_focus(Some(&entry));

    entry.connect_stop_search(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
        }
    ));

    dialog.set_can_close(false);

    dialog.connect_close_attempt(move |dialog| {
        pane.set_visible(false);
        dialog.force_close();
    });

    dialog.present(Some(parent));
}

pub(super) fn show_record(
    parent: &gtk::Widget,
    pool: PgPool,
    fk: TableForeignKey,
    keys: Vec<String>,
) -> adw::Dialog {
    let (dialog, content) = dialog_content(&gettext("Referenced Record"), &fk);
    let (list, status) = record_list(&content);
    status.set_label(&gettext("Loading record…"));

    let load = Load::default();

    load.start(
        async move { references::resolve(&pool, &fk, &keys).await },
        move |result| match result {
            Ok(Some(fields)) => {
                if fields.is_empty() {
                    status.set_label(&gettext("No visible columns."));
                }

                for (name, value) in fields {
                    let text = match value {
                        Some(value) if value.len() > 256 || value.contains(['\n', '\r']) => {
                            list.append(&long_field(&name, &value));
                            continue;
                        }
                        Some(value) if value.is_empty() => gettext("Empty text"),
                        Some(value) => value,
                        None => gettext("NULL"),
                    };

                    let row = adw::ActionRow::builder()
                        .use_markup(false)
                        .css_classes(["property"])
                        .subtitle_selectable(true)
                        .activatable(false)
                        .build();

                    row.set_title(&preview(&name, 64));
                    row.set_subtitle(&text);

                    list.append(&row);
                }
            }
            Ok(None) => status.set_label(&gettext("Record not found or not visible.")),
            Err(message) => status.set_label(&message),
        },
    );

    dialog.connect_closed(move |_| load.cancel());
    dialog.present(Some(parent));
    dialog
}

fn long_field(name: &str, value: &str) -> gtk::ListBoxRow {
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_top(10)
        .margin_bottom(10)
        .margin_start(16)
        .margin_end(16)
        .build();

    let label = gtk::Label::builder()
        .label(preview(name, 64))
        .css_classes(["caption", "dim-label"])
        .xalign(0.0)
        .wrap(true)
        .build();

    let view = gtk::TextView::builder()
        .editable(false)
        .accepts_tab(false)
        .monospace(true)
        .wrap_mode(gtk::WrapMode::WordChar)
        .build();

    view.buffer().set_text(value);
    view.update_relation(&[gtk::accessible::Relation::LabelledBy(&[label.upcast_ref()])]);

    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .max_content_height(180)
        .propagate_natural_height(true)
        .child(&view)
        .build();

    content.append(&label);
    content.append(&scroller);

    gtk::ListBoxRow::builder()
        .activatable(false)
        .selectable(false)
        .child(&content)
        .build()
}
