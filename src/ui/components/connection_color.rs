use crate::models::connection::ConnectionColor;
use gettextrs::gettext;
use libadwaita as adw;
use libadwaita::prelude::*;
use relm4::gtk;

const COLORS: [ConnectionColor; 6] = [
    ConnectionColor::None,
    ConnectionColor::Blue,
    ConnectionColor::Green,
    ConnectionColor::Orange,
    ConnectionColor::Red,
    ConnectionColor::Purple,
];

pub(super) fn color_row(color: ConnectionColor) -> adw::ComboRow {
    let labels = COLORS.map(|color| match color {
        ConnectionColor::None => gettext("No Color"),
        ConnectionColor::Blue => gettext("Blue"),
        ConnectionColor::Green => gettext("Green"),
        ConnectionColor::Orange => gettext("Orange"),
        ConnectionColor::Red => gettext("Red"),
        ConnectionColor::Purple => gettext("Purple"),
    });
    let model = gtk::StringList::new(&labels.each_ref().map(String::as_str));

    let row = adw::ComboRow::builder()
        .title(gettext("Color"))
        .model(&model)
        .selected(
            COLORS
                .iter()
                .position(|choice| *choice == color)
                .unwrap_or(0) as u32,
        )
        .build();

    let icon = gtk::Image::from_icon_name("network-server-symbolic");
    set_icon_color(&icon, color);
    row.add_prefix(&icon);
    row.connect_selected_notify(move |row| set_icon_color(&icon, selected_color(row)));

    row
}

pub(super) fn selected_color(row: &adw::ComboRow) -> ConnectionColor {
    COLORS
        .get(row.selected() as usize)
        .copied()
        .unwrap_or_default()
}

pub(super) fn set_icon_color(icon: &gtk::Image, color: ConnectionColor) {
    let classes: &[_] = match color {
        ConnectionColor::None => &[],
        ConnectionColor::Blue => &["connection-color", "connection-blue"],
        ConnectionColor::Green => &["connection-color", "connection-green"],
        ConnectionColor::Orange => &["connection-color", "connection-orange"],
        ConnectionColor::Red => &["connection-color", "connection-red"],
        ConnectionColor::Purple => &["connection-color", "connection-purple"],
    };

    icon.set_css_classes(classes);
}
