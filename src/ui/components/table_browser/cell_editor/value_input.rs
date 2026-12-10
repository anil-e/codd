use libadwaita::prelude::*;
use relm4::gtk::{self, glib};

use crate::models::table_browser::{ColumnTypeGroup, TableCell, TableColumn};

pub(super) enum ValueInput {
    Choice(gtk::DropDown),
    Text(gtk::TextView),
}

impl ValueInput {
    pub(super) fn append(content: &gtk::Box, column: &TableColumn, cell: &TableCell) -> Self {
        let current = (!cell.is_null).then_some(cell.value.as_str());

        if !column.is_array && !column.enum_values.is_empty() {
            let values: Vec<_> = column.enum_values.iter().map(String::as_str).collect();
            let selected = current.and_then(|s| values.iter().position(|v| *v == s));

            return Self::choice(content, &values, selected);
        }

        if !column.is_array && column.type_group == ColumnTypeGroup::Boolean {
            let selected = current.and_then(|s| match s.to_ascii_lowercase().as_str() {
                "false" | "f" => Some(0),
                "true" | "t" => Some(1),
                _ => None,
            });

            return Self::choice(content, &["FALSE", "TRUE"], selected);
        }

        let text = current.unwrap_or_default();
        let expanded = expanded_text(column.type_group, text);

        let view = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .accepts_tab(false)
            .top_margin(8)
            .bottom_margin(8)
            .left_margin(10)
            .right_margin(10)
            .build();

        view.buffer().set_text(text);

        let scroller = gtk::ScrolledWindow::builder()
            .has_frame(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .min_content_height(if expanded { 144 } else { 36 })
            .max_content_height(if expanded { 320 } else { 180 })
            .propagate_natural_height(true)
            .vexpand(expanded)
            .child(&view)
            .build();

        content.append(&scroller);
        Self::Text(view)
    }

    fn choice(content: &gtk::Box, values: &[&str], selected: Option<usize>) -> Self {
        let dropdown = gtk::DropDown::from_strings(values);
        dropdown.set_selected(selected.map_or(gtk::INVALID_LIST_POSITION, |i| i as u32));
        content.append(&dropdown);
        Self::Choice(dropdown)
    }

    pub(super) fn field(&self) -> &gtk::Widget {
        match self {
            Self::Choice(dropdown) => dropdown.upcast_ref(),
            Self::Text(view) => view.upcast_ref(),
        }
    }

    pub(super) fn enable_apply(&self, apply: &gtk::Button) {
        if let Self::Choice(dropdown) = self {
            apply.set_sensitive(dropdown.selected_item().is_some());

            dropdown.connect_selected_notify(glib::clone!(
                #[weak]
                apply,
                move |dropdown| apply.set_sensitive(dropdown.selected_item().is_some())
            ));
        }
    }

    pub(super) fn value(&self) -> Option<String> {
        match self {
            Self::Choice(dropdown) => dropdown
                .selected_item()
                .and_downcast::<gtk::StringObject>()
                .map(|item| item.string().to_string()),
            Self::Text(view) => {
                let buffer = view.buffer();
                let (start, end) = buffer.bounds();
                Some(buffer.text(&start, &end, true).to_string())
            }
        }
    }
}

fn expanded_text(group: ColumnTypeGroup, text: &str) -> bool {
    group == ColumnTypeGroup::Json || text.len() > 256 || text.contains(['\n', '\r'])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_fields_expand_for_structured_or_long_values() {
        use ColumnTypeGroup::{Json, Numeric, Text};

        assert!(!expanded_text(Numeric, "1234"));
        assert!(!expanded_text(Text, "short key"));
        assert!(expanded_text(Json, "{}"));
        assert!(expanded_text(Text, "a\nb"));
        assert!(expanded_text(Text, &"x".repeat(70_000)));
    }
}
