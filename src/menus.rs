use gettextrs::gettext;
use relm4::gtk;

pub(crate) fn start_menu() -> gtk::gio::Menu {
    let menu = gtk::gio::Menu::new();

    menu.append_section(None, &window_menu_section());

    let connection_section = gtk::gio::Menu::new();

    connection_section.append(
        Some(&gettext("_New Connection")),
        Some("win.new-connection"),
    );

    menu.append_section(None, &connection_section);

    menu.append_section(None, &app_menu_section());
    menu.append_section(None, &support_menu_section());
    menu.append_section(None, &quit_menu_section());

    menu
}

pub(crate) fn workspace_menu() -> gtk::gio::Menu {
    let menu = gtk::gio::Menu::new();

    let files = gtk::gio::Menu::new();

    files.append(
        Some(&gettext("_Open SQL Files...")),
        Some("win.open-sql-file"),
    );

    files.append(Some(&gettext("_Save")), Some("win.save-sql-file"));
    files.append(Some(&gettext("Save _As...")), Some("win.save-sql-file-as"));
    menu.append_section(None, &files);

    menu.append_section(None, &window_menu_section());
    menu.append_section(None, &app_menu_section());
    menu.append_section(None, &support_menu_section());
    menu.append_section(None, &quit_menu_section());

    menu
}

fn window_menu_section() -> gtk::gio::Menu {
    let section = gtk::gio::Menu::new();
    section.append(Some(&gettext("_New Window")), Some("app.new-window"));
    section
}

fn app_menu_section() -> gtk::gio::Menu {
    let section = gtk::gio::Menu::new();

    section.append(Some(&gettext("Compact Mode")), Some("app.compact-mode"));
    section.append(Some(&gettext("_Keyboard Shortcuts")), Some("app.shortcuts"));

    section
}

fn support_menu_section() -> gtk::gio::Menu {
    let section = gtk::gio::Menu::new();

    section.append(Some(&gettext("_About Codd")), Some("app.about"));
    section.append(Some(&gettext("_Support Codd")), Some("app.support"));

    section
}

fn quit_menu_section() -> gtk::gio::Menu {
    let section = gtk::gio::Menu::new();

    section.append(Some(&gettext("_Quit")), Some("app.quit"));

    section
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::gio::prelude::*;

    #[test]
    fn both_menus_group_about_and_support_separately() {
        for menu in [start_menu(), workspace_menu()] {
            let sections: Vec<Vec<String>> = (0..menu.n_items())
                .map(|index| {
                    let section = menu.item_link(index, "section").unwrap();

                    (0..section.n_items())
                        .map(|item| {
                            section
                                .item_attribute_value(item, "action", None)
                                .unwrap()
                                .get()
                                .unwrap()
                        })
                        .collect()
                })
                .collect();

            assert_eq!(
                sections
                    .iter()
                    .filter(|section| section.iter().any(|action| action == "app.support"))
                    .count(),
                1
            );

            assert!(sections.contains(&vec!["app.about".into(), "app.support".into()]));
            assert_eq!(sections.last().unwrap(), &vec!["app.quit"]);
        }
    }
}
