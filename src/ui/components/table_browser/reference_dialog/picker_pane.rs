use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gettextrs::gettext;
use libadwaita as adw;
use libadwaita::prelude::*;
use relm4::gtk::{self, glib};
use sqlx::PgPool;

use super::{Load, preview, record_list};
use crate::db::browser::references::{self, PAGE_SIZE, ReferenceChoice};
use crate::models::table_structure::TableForeignKey;

fn choice_labels(columns: &[String], choice: &ReferenceChoice) -> (String, String) {
    let field = |name: &str, value: &str| format!("{}: {}", preview(name, 64), preview(value, 96));

    let mut fields: Vec<_> = columns
        .iter()
        .zip(&choice.keys)
        .map(|(name, value)| field(name, value))
        .collect();

    let mut title = None;

    for (i, (name, value)) in choice.details.iter().enumerate() {
        if columns.contains(name) || choice.details[..i].iter().any(|(other, _)| other == name) {
            continue;
        }

        let label = preview(value, 96);

        if title.is_none() && !label.trim().is_empty() {
            title = Some(label);
        } else {
            fields.push(field(name, value));
        }
    }

    (
        title.unwrap_or_else(|| gettext("Referenced Record")),
        fields.join(" · "),
    )
}

struct Picker<F> {
    pool: PgPool,
    relationships: Vec<TableForeignKey>,
    selected: Cell<usize>,
    active: Cell<bool>,
    on_select: F,
    load: Load,
    entry: gtk::SearchEntry,
    list: gtk::ListBox,
    status: gtk::Label,
    feedback: gtk::Label,
    previous: gtk::Button,
    next: gtk::Button,
    page: gtk::Label,
    offset: Cell<u32>,
    keys: RefCell<Vec<Vec<String>>>,
}

impl<F: Fn(&TableForeignKey, Vec<String>) + 'static> Picker<F> {
    fn search(self: &Rc<Self>, offset: u32, typing: bool) {
        if !self.active.get() {
            return;
        }

        self.load.cancel();
        self.feedback.set_visible(false);
        self.list.set_sensitive(true);
        self.keys.borrow_mut().clear();

        while let Some(row) = self.list.row_at_index(0) {
            self.list.remove(&row);
        }

        self.offset.set(offset);
        self.previous.set_sensitive(offset != 0);
        self.next.set_sensitive(false);

        self.page.set_label(
            &gettext("Page {page}").replace("{page}", &(offset / PAGE_SIZE + 1).to_string()),
        );

        let Some(fk) = self.relationships.get(self.selected.get()).cloned() else {
            self.status
                .set_label(&gettext("No relationships available."));

            return;
        };

        let query = self.entry.text();

        if query.chars().nth(512).is_some() {
            self.status.set_label(&gettext("Search text is too long."));
            return;
        }

        self.status.set_label(&gettext("Loading records…"));

        let pool = self.pool.clone();
        let picker = Rc::downgrade(self);

        self.load.start(
            async move {
                if typing {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }

                references::search(&pool, &fk, query.as_str(), offset).await
            },
            move |result| {
                let Some(picker) = picker.upgrade() else {
                    return;
                };

                match result {
                    Ok((choices, more)) => {
                        if choices.is_empty() {
                            picker.status.set_label(&gettext("No matching records."));
                        }

                        picker
                            .next
                            .set_sensitive(more && offset.checked_add(PAGE_SIZE).is_some());

                        let fk = &picker.relationships[picker.selected.get()];

                        for choice in choices {
                            let (title, subtitle) = choice_labels(&fk.referenced_columns, &choice);

                            let row = adw::ActionRow::builder()
                                .use_markup(false)
                                .title_lines(2)
                                .subtitle_lines(3)
                                .activatable(true)
                                .build();

                            row.set_title(&title);
                            row.set_subtitle(&subtitle);

                            picker.keys.borrow_mut().push(choice.keys);
                            picker.list.append(&row);
                        }
                    }
                    Err(message) => picker.status.set_label(&message),
                }
            },
        );
    }
}

pub(in crate::ui::components::table_browser) fn picker(
    pool: PgPool,
    keys: Vec<TableForeignKey>,
    on_select: impl Fn(&TableForeignKey, Vec<String>) + 'static,
) -> gtk::Widget {
    picker_content(pool, keys, on_select).0.upcast()
}

pub(super) fn picker_content(
    pool: PgPool,
    relationships: Vec<TableForeignKey>,
    on_select: impl Fn(&TableForeignKey, Vec<String>) + 'static,
) -> (gtk::Box, gtk::SearchEntry) {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);

    let dropdown = (relationships.len() > 1).then(|| {
        let model = gtk::StringList::new(&[]);

        for fk in &relationships {
            model.append(&format!(
                "{} ({}.{})",
                preview(&fk.name, 64),
                preview(&fk.referenced_schema, 64),
                preview(&fk.referenced_table, 64)
            ));
        }

        let dropdown = gtk::DropDown::builder().model(&model).selected(0).build();
        dropdown.update_property(&[gtk::accessible::Property::Label(&gettext("Relationship"))]);
        content.append(&dropdown);
        dropdown
    });

    let search_label = gettext("Search records");
    let entry = gtk::SearchEntry::new();
    entry.set_placeholder_text(Some(&search_label));
    entry.update_property(&[gtk::accessible::Property::Label(&search_label)]);
    content.append(&entry);

    let feedback = gtk::Label::builder()
        .accessible_role(gtk::AccessibleRole::Status)
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .build();

    content.append(&feedback);

    let (list, status) = record_list(&content);
    let previous = gtk::Button::from_icon_name("go-previous-symbolic");
    let next = gtk::Button::from_icon_name("go-next-symbolic");
    let page = gtk::Label::new(None);
    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 6);

    for (button, label) in [
        (&previous, gettext("Previous page")),
        (&next, gettext("Next page")),
    ] {
        button.set_tooltip_text(Some(&label));
        button.update_property(&[gtk::accessible::Property::Label(&label)]);
    }

    page.set_hexpand(true);
    page.set_wrap(true);
    footer.append(&previous);
    footer.append(&page);
    footer.append(&next);
    content.append(&footer);

    let picker = Rc::new(Picker {
        pool,
        relationships,
        selected: Cell::new(0),
        active: Cell::new(false),
        on_select,
        load: Load::default(),
        entry: entry.clone(),
        list,
        status,
        feedback,
        previous,
        next,
        page,
        offset: Cell::new(0),
        keys: RefCell::default(),
    });

    picker.entry.connect_changed(glib::clone!(
        #[weak]
        picker,
        move |_| picker.search(0, true)
    ));

    if let Some(dropdown) = dropdown {
        dropdown.connect_selected_notify(glib::clone!(
            #[weak]
            picker,
            move |dropdown| {
                picker.selected.set(dropdown.selected() as usize);
                picker.search(0, false);
            }
        ));
    }

    picker.previous.connect_clicked(glib::clone!(
        #[weak]
        picker,
        move |_| {
            picker.search(picker.offset.get().saturating_sub(PAGE_SIZE), false);
        }
    ));

    picker.next.connect_clicked(glib::clone!(
        #[weak]
        picker,
        move |_| {
            if let Some(offset) = picker.offset.get().checked_add(PAGE_SIZE) {
                picker.search(offset, false);
            }
        }
    ));

    picker.list.connect_row_activated(glib::clone!(
        #[weak]
        picker,
        move |list, row| {
            if !picker.active.get() || !list.is_sensitive() {
                return;
            }

            let Some(keys) = picker.keys.borrow().get(row.index() as usize).cloned() else {
                return;
            };

            list.set_sensitive(false);
            picker.feedback.set_label(&gettext("Checking record…"));
            picker.feedback.set_visible(true);

            let pool = picker.pool.clone();
            let fk = picker.relationships[picker.selected.get()].clone();

            picker.load.start(
                async move {
                    match references::validate_choice(&pool, &fk, &keys).await {
                        Ok(valid) => Ok(valid.then_some((fk, keys))),
                        Err(sqlx::Error::Database(e)) if e.code().as_deref().is_some_and(|code| {
                            code.starts_with("22") || matches!(code, "23514" | "42804" | "42846")
                        }) => Ok(None),
                        Err(error) => Err(error),
                    }
                },
                glib::clone!(#[weak] picker, move |result| {
                    picker.list.set_sensitive(true);

                    let message = match result {
                        Ok(Some((fk, keys))) => {
                            picker.feedback.set_visible(false);
                            (picker.on_select)(&fk, keys);
                            return;
                        }
                        Ok(None) => gettext("This record is no longer visible or its key cannot be stored in the source field."),
                        Err(message) => message,
                    };

                    picker.feedback.set_label(&message);
                }),
            );
        }
    ));

    content.connect_map(glib::clone!(
        #[weak]
        picker,
        move |_| {
            picker.active.set(true);
            picker.search(0, false);
        }
    ));

    content.connect_unmap(move |_| {
        picker.active.set(false);
        picker.load.cancel();
    });

    (content, entry)
}
