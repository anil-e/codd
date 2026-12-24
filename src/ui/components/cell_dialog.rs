use gettextrs::gettext;
use libadwaita as adw;
use libadwaita::prelude::*;
use relm4::gtk::{self, gdk, glib};

use crate::models::table_browser::TableCell;

pub(super) fn preview(value: &str, limit: usize) -> std::borrow::Cow<'_, str> {
    let Some((end, _)) = value.char_indices().nth(limit) else {
        return value.into();
    };

    format!("{}\u{2026}", &value[..end]).into()
}

pub(super) fn connect_enter(label: &gtk::Label, open: impl Fn() + 'static) {
    let keys = gtk::EventControllerKey::new();

    keys.connect_key_pressed(move |_, key, _, modifiers| {
        if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
            && !modifiers.intersects(gtk::accelerator_get_default_mod_mask())
        {
            open();
            return glib::Propagation::Stop;
        }

        glib::Propagation::Proceed
    });

    label.add_controller(keys);
}

pub fn show_table_cell_dialog(
    anchor: &impl IsA<gtk::Widget>,
    cell: &TableCell,
    json_column: Option<&str>,
) -> adw::Dialog {
    if let Some(column) = json_column.filter(|_| !cell.is_null) {
        let text = crate::models::json::pretty(&cell.value);
        return show_cell_value_dialog(anchor, &text, Some(column));
    }

    show_cell_value_dialog(anchor, &cell.value, None)
}

pub fn show_cell_value_dialog(
    anchor: &impl IsA<gtk::Widget>,
    value: &str,
    json_column: Option<&str>,
) -> adw::Dialog {
    let dialog = adw::Dialog::builder()
        .title(gettext("Cell value"))
        .content_width(720)
        .content_height(520)
        .build();

    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    toolbar.add_top_bar(&header);
    dialog.set_child(Some(&toolbar));

    if let Some(column) = json_column {
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .build();

        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        content.append(&controls);
        toolbar.set_content(Some(&content));

        super::json_viewer::append(&dialog, &content, &controls, value, column, false);
    } else {
        let text = gtk::TextView::builder()
            .editable(false)
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(16)
            .bottom_margin(16)
            .left_margin(16)
            .right_margin(16)
            .build();

        text.buffer().set_text(value);

        let scrolled = gtk::ScrolledWindow::builder().child(&text).build();
        toolbar.set_content(Some(&scrolled));
        dialog.set_focus(Some(&text));
    }

    dialog.present(Some(anchor));
    dialog
}
