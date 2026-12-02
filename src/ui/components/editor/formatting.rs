use crate::sql_format::selection_has_token_boundaries;
use sourceview5::Buffer;
use sourceview5::prelude::*;

#[derive(Debug)]
pub(super) struct FormatTarget {
    start: i32,
    end: i32,
    cursor: i32,
    selected: bool,
}

pub(super) fn capture(buffer: &Buffer) -> Result<Option<(FormatTarget, String)>, ()> {
    let selection = buffer.selection_bounds();
    let (start, end) = selection.unwrap_or_else(|| buffer.bounds());

    if selection.is_some() {
        let sql = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);

        if !selection_has_token_boundaries(&sql, start.offset() as usize, end.offset() as usize) {
            return Err(());
        }
    }

    let text = buffer.text(&start, &end, true);

    if text.trim().is_empty() {
        return Ok(None);
    }

    let target = FormatTarget {
        start: start.offset(),
        end: end.offset(),
        cursor: buffer.cursor_position(),
        selected: selection.is_some(),
    };

    Ok(Some((target, text.to_string())))
}

impl FormatTarget {
    pub(super) fn apply(&self, buffer: &Buffer, formatted: &str) {
        let mut start = buffer.iter_at_offset(self.start);
        let mut end = buffer.iter_at_offset(self.end);

        if buffer.text(&start, &end, true).as_str() == formatted {
            return;
        }

        buffer.begin_user_action();
        buffer.delete(&mut start, &mut end);
        buffer.insert(&mut start, formatted);

        if self.selected {
            let first = buffer.iter_at_offset(self.start);

            if self.cursor == self.start {
                buffer.select_range(&first, &start);
            } else {
                buffer.select_range(&start, &first);
            }
        } else {
            buffer.place_cursor(&buffer.iter_at_offset(self.cursor.min(start.offset())));
        }

        buffer.end_user_action();
    }
}
