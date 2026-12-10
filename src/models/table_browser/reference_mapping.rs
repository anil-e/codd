use super::{ColumnTypeGroup, TableColumn};
use crate::models::table_structure::TableForeignKey;

pub(crate) fn reference_columns(
    fk: &TableForeignKey,
    columns: &[TableColumn],
    column_index: usize,
    writable: fn(&TableColumn) -> bool,
) -> Option<Vec<usize>> {
    if fk.columns.len() != fk.referenced_columns.len() {
        return None;
    }

    let mut indices = Vec::with_capacity(fk.columns.len());

    for name in &fk.columns {
        let index = columns.iter().position(|column| &column.name == name)?;

        if !writable(&columns[index]) || indices.contains(&index) {
            return None;
        }

        indices.push(index);
    }

    indices.contains(&column_index).then_some(indices)
}

pub(crate) fn reference_values(
    fk: &TableForeignKey,
    columns: &[TableColumn],
    column_index: usize,
    writable: fn(&TableColumn) -> bool,
    values: Vec<String>,
) -> Option<Vec<(usize, String)>> {
    let indices = reference_columns(fk, columns, column_index, writable)?;

    if values.len() != indices.len() {
        return None;
    }

    indices
        .into_iter()
        .zip(values)
        .map(|(index, value)| {
            let column = &columns[index];

            if !column.enum_values.is_empty() && !column.enum_values.contains(&value) {
                return None;
            }

            if column.type_group == ColumnTypeGroup::Boolean && !column.is_array {
                return match value.to_ascii_lowercase().as_str() {
                    "t" | "true" => Some((index, "true".into())),
                    "f" | "false" => Some((index, "false".into())),
                    _ => None,
                };
            }

            Some((index, value))
        })
        .collect()
}
