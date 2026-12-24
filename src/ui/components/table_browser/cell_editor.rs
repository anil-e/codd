mod value_input;

use std::cell::Cell;
use std::rc::Rc;

use gettextrs::gettext;
use libadwaita as adw;
use libadwaita::prelude::*;
use relm4::gtk::{self, glib};
use sqlx::PgPool;

use crate::models::table_browser::reference_mapping::reference_columns;
use crate::models::table_browser::{TableCell, TableColumn, TablePage};
use crate::models::table_structure::TableForeignKey;
use value_input::ValueInput;

#[derive(Debug)]
pub enum CellEditValue {
    Manual(Option<String>),
    Reference {
        key: TableForeignKey,
        values: Vec<String>,
    },
}

pub(super) fn cell_dialog(
    column: &TableColumn,
    cell: &TableCell,
    references: Option<(PgPool, Vec<TableForeignKey>)>,
    submit: impl Fn(&adw::Dialog, CellEditValue) + 'static,
) -> adw::Dialog {
    let references = references.filter(|(_, keys)| !keys.is_empty());
    let title = gettext("Edit Value");
    let json = column.is_json();

    let dialog = adw::Dialog::builder()
        .title(&title)
        .content_width(if json { 720 } else { 480 })
        .content_height(if json || references.is_some() {
            560
        } else {
            -1
        })
        .can_close(false)
        .build();

    let header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .build();

    let subtitle = format!("{} ({})", column.name, column.display_type);
    let cancel = gtk::Button::with_label(&gettext("Cancel"));
    header.set_title_widget(Some(&adw::WindowTitle::new(&title, &subtitle)));
    header.pack_start(&cancel);

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();

    let label = if cell.is_null {
        gettext("Value (currently NULL)")
    } else {
        gettext("Value")
    };

    let value_header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    content.append(&value_header);

    let initial_json = json.then(|| {
        let value = if cell.is_null { "" } else { &cell.value };
        crate::models::json::pretty(value).into_owned()
    });

    let editor = if let Some(value) = &initial_json {
        ValueInput::Text(crate::ui::components::json_viewer::append(
            &dialog,
            &content,
            &value_header,
            value,
            &column.name,
            true,
        ))
    } else {
        let value_label = gtk::Label::builder()
            .label(&label)
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .build();

        value_header.append(&value_label);
        let editor = ValueInput::append(&content, column, cell);
        value_label.set_mnemonic_widget(Some(editor.field()));
        editor
            .field()
            .update_property(&[gtk::accessible::Property::Label(&label)]);
        editor
    };

    let field = editor.field();

    let value_hint = gtk::Label::builder()
        .label(if json && cell.is_null {
            gettext("Value (currently NULL)")
        } else if json {
            gettext("Edit the value in JSON view.")
        } else if column.is_nullable {
            gettext("Use Set NULL to store a database NULL. Empty text is saved as empty text.")
        } else {
            gettext("This column is not nullable.")
        })
        .xalign(0.0)
        .wrap(true)
        .build();

    value_hint.add_css_class("caption");
    value_hint.add_css_class("dim-label");
    content.append(&value_hint);

    let callback = Rc::new(Cell::new(Some(submit)));

    let submit = glib::clone!(
        #[weak]
        dialog,
        #[strong]
        callback,
        move |value| {
            if let Some(callback) = callback.take() {
                callback(&dialog, value);
            }
        }
    );

    if column.is_nullable {
        let null = gtk::Button::with_label(&gettext("Set NULL"));
        let submit = submit.clone();
        null.add_css_class("flat");
        null.connect_clicked(move |_| submit(CellEditValue::Manual(None)));
        value_header.append(&null);
    }

    let apply = gtk::Button::with_label(&gettext("Apply"));
    apply.add_css_class("suggested-action");
    editor.enable_apply(&apply);

    header.pack_end(&apply);

    if let Some((pool, keys)) = references {
        let submit = submit.clone();
        let heading = gettext("Choose referenced record");

        let label = gtk::Label::builder()
            .label(match keys.as_slice() {
                [key] => format!(
                    "{heading}: {}.{}",
                    key.referenced_schema, key.referenced_table
                ),
                _ => heading,
            })
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .build();

        let picker = super::reference_dialog::picker(
            pool,
            keys,
            move |key: &TableForeignKey, values: Vec<String>| {
                submit(CellEditValue::Reference {
                    key: key.clone(),
                    values,
                });
            },
        );

        picker.set_vexpand(true);
        content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        content.append(&label);
        content.append(&picker);
    }

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&content));
    dialog.set_child(Some(&toolbar));
    dialog.set_focus(Some(field));

    apply.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            if let Some(value) = editor.value() {
                if initial_json.as_ref() == Some(&value) {
                    dialog.close();
                } else {
                    submit(CellEditValue::Manual(Some(value)));
                }
            }
        }
    ));

    cancel.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
        }
    ));

    let escape = gtk::ShortcutController::new();
    escape.set_propagation_phase(if json {
        gtk::PropagationPhase::Bubble
    } else {
        gtk::PropagationPhase::Capture
    });

    escape.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("Escape"),
        Some(gtk::CallbackAction::new(|widget, _| {
            if let Some(dialog) = widget.downcast_ref::<adw::Dialog>() {
                dialog.close();
            }

            glib::Propagation::Stop
        })),
    ));

    dialog.add_controller(escape);

    dialog.connect_close_attempt(glib::clone!(
        #[strong]
        callback,
        move |dialog| {
            callback.take();
            dialog.force_close();
        }
    ));

    dialog.connect_closed(move |_| {
        callback.take();
    });

    dialog
}

pub(super) fn reference_control(
    pool: &PgPool,
    page: &TablePage,
    column_index: usize,
    writable: fn(&TableColumn) -> bool,
    selected: impl Fn(&gtk::Widget, &TableForeignKey, Vec<String>) + Clone + 'static,
) -> Option<gtk::Widget> {
    let keys: Vec<_> = page
        .foreign_keys
        .iter()
        .filter(|fk| reference_columns(fk, &page.columns, column_index, writable).is_some())
        .map(|fk| (fk.clone(), ()))
        .collect();

    if keys.is_empty() {
        return None;
    }

    let pool = pool.clone();

    let pick = move |parent: &gtk::Widget, fk: &TableForeignKey, _: &()| {
        let origin = parent.downgrade();
        let key = fk.clone();
        let selected = selected.clone();

        super::reference_dialog::pick(parent, pool.clone(), fk.clone(), move |values| {
            if let Some(origin) = origin.upgrade().filter(|widget| widget.root().is_some()) {
                selected(&origin, &key, values);
            }
        });
    };

    Some(super::reference_dialog::relationship_button(
        keys,
        "system-search-symbolic",
        &gettext("Choose referenced record"),
        pick,
    ))
}
