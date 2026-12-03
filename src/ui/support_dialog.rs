use gettextrs::gettext;
use libadwaita as adw;
use libadwaita::prelude::*;
use relm4::gtk;

pub(crate) fn show(parent: &gtk::Window) {
    let dialog = adw::Dialog::builder()
        .title(gettext("Support Codd"))
        .content_width(480)
        .build();

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(24)
        .margin_top(12)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .build();

    let heart = gtk::Image::builder()
        .icon_name("heart-symbolic")
        .pixel_size(64)
        .halign(gtk::Align::Center)
        .margin_top(12)
        .build();

    heart.add_css_class("support-heart");
    content.append(&heart);

    let introduction = gtk::Label::builder()
        .label(gettext("Codd is free and open source, independently developed in my spare time. If you enjoy using Codd, consider supporting its development."))
        .wrap(true)
        .xalign(0.0)
        .build();

    content.append(&introduction);

    let financial_support = adw::PreferencesGroup::builder()
        .title(gettext("Financial Support"))
        .build();

    financial_support.add(&link_row("Ko-fi", "https://ko-fi.com/anilee"));

    financial_support.add(&link_row(
        "GitHub Sponsors",
        "https://github.com/sponsors/anil-e",
    ));

    content.append(&financial_support);

    let translations = adw::PreferencesGroup::builder()
        .title(gettext("Translations"))
        .description(gettext("Help translate Codd into your language."))
        .build();

    translations.add(&link_row(
        "Weblate",
        "https://hosted.weblate.org/engage/codd/",
    ));

    content.append(&translations);

    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(&content)
        .build();

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&scroller));

    dialog.set_child(Some(&toolbar));
    dialog.present(Some(parent));
}

fn link_row(title: &str, uri: &str) -> adw::ActionRow {
    let link = gtk::LinkButton::builder()
        .uri(uri)
        .child(&gtk::Image::from_icon_name("adw-external-link-symbolic"))
        .valign(gtk::Align::Center)
        .tooltip_text(uri)
        .build();

    link.remove_css_class("link");
    link.add_css_class("flat");
    link.update_property(&[gtk::accessible::Property::Label(title)]);

    let row = adw::ActionRow::builder()
        .title(title)
        .activatable_widget(&link)
        .build();

    row.add_suffix(&link);
    row
}
