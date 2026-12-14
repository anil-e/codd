use crate::models::connection::{ConnectionColor, SavedConnection};
use crate::state::{connection_store, credential_store};
use gettextrs::gettext;
use libadwaita as adw;
use libadwaita::prelude::*;
use relm4::gtk;
use relm4::prelude::*;

use super::connection_color::{color_row, selected_color, set_icon_color};

pub struct StartScreen {
    connections: Vec<SavedConnection>,
}

#[derive(Debug)]
pub enum StartScreenMsg {
    SetConnections(Vec<SavedConnection>),
    NewConnection,
    OpenConnection(SavedConnection),
    RequestEditAppearance(SavedConnection),
    RequestRemove(SavedConnection),
    AppearanceConfirmed {
        id: String,
        name: String,
        color: ConnectionColor,
    },
    RemoveConfirmed(SavedConnection),
}

#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum StartScreenOutput {
    NewConnection,
    OpenConnection(SavedConnection),
    ConnectionsChanged(Vec<SavedConnection>),
}

#[relm4::component(pub)]
impl Component for StartScreen {
    type Init = Vec<SavedConnection>;
    type Input = StartScreenMsg;
    type Output = StartScreenOutput;
    type CommandOutput = StartScreenCommandOutput;

    view! {
        adw::ToastOverlay {
            #[wrap(Some)]
            #[name = "stack"]
            set_child = &gtk::Stack {
                add_named[Some("empty")] = &adw::StatusPage {
                    set_icon_name: Some("network-server-symbolic"),
                    set_title: &gettext("Welcome to Codd"),
                    set_description: Some(&gettext("Add a PostgreSQL connection to get started")),

                    #[wrap(Some)]
                    set_child = &gtk::Button {
                        set_label: &gettext("Add Connection..."),
                        set_halign: gtk::Align::Center,
                        set_hexpand: false,
                        add_css_class: "pill",
                        add_css_class: "suggested-action",
                        connect_clicked => StartScreenMsg::NewConnection,
                    },
                },

                add_named[Some("list")] = &gtk::ScrolledWindow {
                    set_vexpand: true,

                    adw::Clamp {
                        set_maximum_size: 720,
                        set_margin_top: 24,
                        set_margin_bottom: 24,

                        gtk::Box {
                            set_orientation: gtk::Orientation::Vertical,
                            set_spacing: 10,

                            gtk::Box {
                                set_orientation: gtk::Orientation::Horizontal,
                                set_spacing: 6,

                                gtk::Label {
                                    set_label: &gettext("Connections"),
                                    add_css_class: "title-4",
                                    set_halign: gtk::Align::Start,
                                    set_hexpand: true,
                                },

                                gtk::Button {
                                    set_icon_name: "list-add-symbolic",
                                    set_tooltip_text: Some(&gettext("Add Connection...")),
                                    add_css_class: "flat",
                                    connect_clicked => StartScreenMsg::NewConnection,
                                },
                            },

                            #[name = "connection_list"]
                            gtk::ListBox {
                                set_selection_mode: gtk::SelectionMode::None,
                                add_css_class: "boxed-list",
                            },

                        },
                    },
                },
            },
        }
    }

    fn init(
        connections: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let model = StartScreen { connections };
        let widgets = view_output!();

        model.render(&widgets, &sender);

        ComponentParts { model, widgets }
    }

    fn update_with_view(
        &mut self,
        widgets: &mut Self::Widgets,
        msg: Self::Input,
        sender: ComponentSender<Self>,
        root: &Self::Root,
    ) {
        match msg {
            StartScreenMsg::SetConnections(connections) => {
                self.connections = connections;
                self.render(widgets, &sender);
            }

            StartScreenMsg::NewConnection => {
                let _ = sender.output(StartScreenOutput::NewConnection);
            }

            StartScreenMsg::OpenConnection(connection) => {
                let _ = sender.output(StartScreenOutput::OpenConnection(connection));
            }

            StartScreenMsg::RequestEditAppearance(connection) => {
                show_edit_appearance_dialog(root, &sender, &connection);
            }

            StartScreenMsg::RequestRemove(connection) => {
                show_remove_dialog(root, &sender, &connection);
            }

            StartScreenMsg::AppearanceConfirmed { id, name, color } => {
                let name = name.trim();

                if name.is_empty() {
                    return;
                }

                match connection_store::update_connection_appearance(&id, name, color) {
                    Ok(connections) => {
                        self.connections.clone_from(&connections);
                        self.render(widgets, &sender);
                        let _ = sender.output(StartScreenOutput::ConnectionsChanged(connections));
                    }
                    Err(error) => {
                        show_error_toast(
                            root,
                            format!(
                                "{}: {error}",
                                gettext("Saving the connection appearance failed")
                            ),
                        );
                    }
                }
            }

            StartScreenMsg::RemoveConfirmed(connection) => {
                match connection_store::remove_connection(&connection.id) {
                    Ok(connections) => {
                        self.connections.clone_from(&connections);
                        self.render(widgets, &sender);
                        let _ = sender.output(StartScreenOutput::ConnectionsChanged(connections));

                        if connection.save_password
                            || connection
                                .ssh_tunnel
                                .as_ref()
                                .is_some_and(|config| config.save_secret)
                        {
                            sender.oneshot_command(async move {
                                let result = async {
                                    credential_store::delete_password(&connection.id).await?;
                                    credential_store::delete_ssh_password(&connection.id).await?;
                                    credential_store::delete_ssh_key_passphrase(&connection.id)
                                        .await?;

                                    Ok::<(), credential_store::CredentialError>(())
                                }
                                .await
                                .map_err(|error| error.to_string());

                                StartScreenCommandOutput::PasswordDeleteFinished(result)
                            });
                        }
                    }
                    Err(error) => {
                        show_error_toast(
                            root,
                            format!("{}: {error}", gettext("Removing the connection failed")),
                        );
                    }
                }
            }
        }

        self.update_view(widgets, sender);
    }

    fn update_cmd(
        &mut self,
        msg: Self::CommandOutput,
        _sender: ComponentSender<Self>,
        root: &Self::Root,
    ) {
        match msg {
            StartScreenCommandOutput::PasswordDeleteFinished(Ok(())) => {}
            StartScreenCommandOutput::PasswordDeleteFinished(Err(error)) => {
                show_error_toast(
                    root,
                    format!("{}: {error}", gettext("Removing the saved password failed")),
                );
            }
        }
    }
}

#[derive(Debug)]
pub enum StartScreenCommandOutput {
    PasswordDeleteFinished(Result<(), String>),
}

impl StartScreen {
    fn render(&self, widgets: &StartScreenWidgets, sender: &ComponentSender<Self>) {
        clear_list(&widgets.connection_list);

        widgets
            .stack
            .set_visible_child_name(if self.connections.is_empty() {
                "empty"
            } else {
                "list"
            });

        for connection in &self.connections {
            let row = adw::ActionRow::builder()
                .title(&connection.name)
                .subtitle(format!(
                    "{}@{}:{} - {}: {}",
                    connection.username,
                    connection.host,
                    connection.port,
                    gettext("Default database"),
                    connection.database
                ))
                .activatable(true)
                .build();

            let icon = gtk::Image::from_icon_name("network-server-symbolic");
            set_icon_color(&icon, connection.color);

            if connection.color == ConnectionColor::None {
                icon.add_css_class("dim-label");
            }

            row.add_prefix(&icon);

            let edit_button = gtk::Button::builder()
                .icon_name("edit-symbolic")
                .tooltip_text(gettext("Edit Name and Color"))
                .css_classes(["flat"])
                .valign(gtk::Align::Center)
                .build();
            let delete_button = gtk::Button::builder()
                .icon_name("user-trash-symbolic")
                .tooltip_text(gettext("Remove connection"))
                .css_classes(["flat"])
                .valign(gtk::Align::Center)
                .build();

            let edit_target = connection.clone();
            let edit_sender = sender.clone();
            edit_button.connect_clicked(move |_| {
                edit_sender.input(StartScreenMsg::RequestEditAppearance(edit_target.clone()));
            });

            let delete_target = connection.clone();
            let delete_sender = sender.clone();
            delete_button.connect_clicked(move |_| {
                delete_sender.input(StartScreenMsg::RequestRemove(delete_target.clone()));
            });

            row.add_suffix(&edit_button);
            row.add_suffix(&delete_button);
            row.add_suffix(
                &gtk::Image::builder()
                    .icon_name("go-next-symbolic")
                    .css_classes(["dim-label"])
                    .build(),
            );

            let selected = connection.clone();
            let sender = sender.clone();
            row.connect_activated(move |_| {
                sender.input(StartScreenMsg::OpenConnection(selected.clone()));
            });

            widgets.connection_list.append(&row);
        }
    }
}

fn clear_list(list: &gtk::ListBox) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
}

fn show_edit_appearance_dialog(
    root: &adw::ToastOverlay,
    sender: &ComponentSender<StartScreen>,
    connection: &SavedConnection,
) {
    let entry = adw::EntryRow::builder()
        .title(gettext("Name"))
        .text(&connection.name)
        .activates_default(true)
        .build();

    let color = color_row(connection.color);
    let group = adw::PreferencesGroup::new();
    group.add(&entry);
    group.add(&color);

    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Edit Name and Color"))
        .extra_child(&group)
        .build();

    dialog.add_responses(&[("cancel", &gettext("Cancel")), ("save", &gettext("Save"))]);
    dialog.set_default_response(Some("save"));
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("save", !entry.text().trim().is_empty());

    entry.connect_changed({
        let dialog = dialog.downgrade();

        move |entry| {
            if let Some(dialog) = dialog.upgrade() {
                dialog.set_response_enabled("save", !entry.text().trim().is_empty());
            }
        }
    });

    let sender = sender.clone();
    let id = connection.id.clone();
    dialog.choose(
        root.root().as_ref(),
        None::<&gtk::gio::Cancellable>,
        move |response| {
            if response == "save" {
                sender.input(StartScreenMsg::AppearanceConfirmed {
                    id,
                    name: entry.text().to_string(),
                    color: selected_color(&color),
                });
            }
        },
    );
}

fn show_remove_dialog(
    root: &adw::ToastOverlay,
    sender: &ComponentSender<StartScreen>,
    connection: &SavedConnection,
) {
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Remove Connection"))
        .body(format!(
            "{} “{}”?",
            gettext("Remove the saved connection"),
            connection.name
        ))
        .build();
    dialog.add_responses(&[
        ("cancel", &gettext("Cancel")),
        ("remove", &gettext("Remove")),
    ]);
    dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);

    let sender = sender.clone();
    let connection = connection.clone();
    dialog.choose(
        root.root().as_ref(),
        None::<&gtk::gio::Cancellable>,
        move |response| {
            if response == "remove" {
                sender.input(StartScreenMsg::RemoveConfirmed(connection));
            }
        },
    );
}

fn show_error_toast(root: &adw::ToastOverlay, message: String) {
    root.add_toast(adw::Toast::new(&message));
}
