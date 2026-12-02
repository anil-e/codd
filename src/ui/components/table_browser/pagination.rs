use std::ops::ControlFlow;

use gettextrs::gettext;
use relm4::gtk;
use relm4::prelude::*;

use super::{TableBrowser, TableBrowserWidgets};

#[derive(Debug)]
pub enum PaginationAction {
    First,
    Previous,
    Next,
    Last,
    PageSizeChanged(u32),
    LastPageOffsetLoaded {
        id: u64,
        result: Result<u32, String>,
    },
}

impl TableBrowser {
    pub(super) fn handle_pagination_action(
        &mut self,
        action: PaginationAction,
        root: &gtk::Box,
        widgets: &TableBrowserWidgets,
        sender: &ComponentSender<Self>,
    ) -> ControlFlow<()> {
        match action {
            PaginationAction::First => {
                if self.can_go_previous() {
                    self.clear_selection();
                    self.offset = 0;
                    self.load_page(widgets, sender);
                }
            }
            PaginationAction::Previous => {
                self.clear_selection();
                self.offset = self.offset.saturating_sub(self.page_size);
                self.load_page(widgets, sender);
            }
            PaginationAction::Next => {
                if self.can_go_next() {
                    self.clear_selection();
                    self.offset = self.offset.saturating_add(self.page_size);
                    self.load_page(widgets, sender);
                }
            }
            PaginationAction::Last => {
                if self.can_go_next() {
                    self.load_last_page_offset(sender);
                }
            }
            PaginationAction::PageSizeChanged(page_size) => {
                if self.page_size == page_size {
                    return ControlFlow::Break(());
                }

                self.close_context_menu();
                self.clear_selection();
                self.page_size = page_size;
                self.offset = 0;
                self.load_page(widgets, sender);
            }
            PaginationAction::LastPageOffsetLoaded { id, result } => {
                if self.active_last_page_request_id != Some(id) {
                    return ControlFlow::Break(());
                }

                self.active_last_page_request_id = None;
                self.active_abort_handle = None;
                self.is_loading = false;

                match result {
                    Ok(offset) => {
                        self.offset = offset;
                        self.load_page(widgets, sender);
                    }
                    Err(error) => {
                        self.context_busy.set(false);
                        self.show_warning(root, &gettext("Loading last page failed"), &error);
                    }
                }
            }
        }

        ControlFlow::Continue(())
    }

    pub(super) fn can_go_previous(&self) -> bool {
        !self.input_locked() && !self.has_pending_edits() && self.offset > 0
    }

    pub(super) fn can_go_next(&self) -> bool {
        !self.input_locked()
            && !self.has_pending_edits()
            && self.page.as_ref().is_some_and(|page| page.has_next_page)
    }
}

pub(super) fn last_page_offset(row_count: i64, page_size: u32) -> u32 {
    if row_count <= 0 || page_size == 0 {
        return 0;
    }

    let row_count = row_count as u64;
    let page_size = u64::from(page_size);
    let offset = ((row_count - 1) / page_size) * page_size;

    u32::try_from(offset).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::last_page_offset;

    #[test]
    fn last_page_offset_handles_empty_pages() {
        assert_eq!(last_page_offset(0, 100), 0);
        assert_eq!(last_page_offset(-1, 100), 0);
        assert_eq!(last_page_offset(100, 0), 0);
    }

    #[test]
    fn last_page_offset_points_to_first_row_of_last_page() {
        assert_eq!(last_page_offset(1, 100), 0);
        assert_eq!(last_page_offset(100, 100), 0);
        assert_eq!(last_page_offset(101, 100), 100);
        assert_eq!(last_page_offset(250, 100), 200);
    }
}
