use gettextrs::gettext;
use libadwaita as adw;
use libadwaita::prelude::*;
use relm4::gtk;
use relm4::prelude::*;

use crate::db;
use crate::models::database_object::DatabaseObjectKind;
use crate::ui::components::table_browser::{
    DeleteRowResult, TableBrowser, TableBrowserCommandOutput, TableBrowserMsg,
};

impl TableBrowser {
    pub(super) fn open_delete_row_dialog(&self, root: &gtk::Box, sender: &ComponentSender<Self>) {
        if !self.can_delete_selected_row() {
            return;
        }

        let Some(row_index) = self.selected_row_index() else {
            return;
        };

        let Some(version) = self
            .page
            .as_ref()
            .and_then(|page| page.row_versions.get(row_index))
            .cloned()
        else {
            return;
        };

        let page_generation = self.page_generation;

        let dialog = adw::AlertDialog::builder()
            .heading(gettext("Delete Row?"))
            .body(gettext("This will permanently delete the selected row."))
            .close_response("cancel")
            .build();

        dialog.add_responses(&[
            ("cancel", &gettext("Cancel")),
            ("delete", &gettext("Delete")),
        ]);
        dialog.set_default_response(Some("cancel"));
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);

        let sender = sender.clone();
        let _ = sender
            .input_sender()
            .send(TableBrowserMsg::RefreshDialogChanged(true));
        dialog.choose(
            root.root().and_downcast::<gtk::Window>().as_ref(),
            None::<&gtk::gio::Cancellable>,
            move |response| {
                let _ = sender
                    .input_sender()
                    .send(TableBrowserMsg::RefreshDialogChanged(false));
                if response == "delete" {
                    let _ = sender
                        .input_sender()
                        .send(TableBrowserMsg::DeleteRowConfirmed {
                            page_generation,
                            row_index,
                            version,
                        });
                }
            },
        );
    }

    pub(super) fn delete_row(
        &mut self,
        page_generation: u64,
        row_index: usize,
        version: String,
        sender: &ComponentSender<Self>,
    ) {
        if self.page_generation != page_generation {
            return;
        }

        let Some(pool) = self.pool.clone() else {
            return;
        };
        let Some(page) = &self.page else {
            return;
        };
        if page.object.kind != DatabaseObjectKind::Table
            || page.row_versions.get(row_index) != Some(&version)
        {
            return;
        }
        let Some(row) = page.rows.get(row_index).cloned() else {
            return;
        };

        let object = page.object.clone();
        let columns = page.columns.clone();
        let previous_page = page.rows.len() == 1;

        self.close_context_menu();
        self.is_loading = true;
        self.context_busy.set(true);
        let id = self.allocate_request_id();
        self.active_delete_request_id = Some(id);

        sender.oneshot_command(async move {
            let result = match db::browser::delete_table_row(&pool, &object, &columns, &row, &version).await {
                Ok(()) => DeleteRowResult::Deleted { previous_page },
                Err(db::browser::TableRowDeleteError::Conflict) => DeleteRowResult::DeleteFailed(gettext("No row was deleted. Reload the table and review the row before trying again.")),
                Err(error) => DeleteRowResult::DeleteFailed(error.to_string()),
            };

            TableBrowserCommandOutput::RowDeleted { id, result }
        });
    }
}
