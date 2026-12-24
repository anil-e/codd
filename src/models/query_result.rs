pub const DEFAULT_QUERY_RESULT_ROW_LIMIT: usize = 1_000;
pub const MIN_QUERY_RESULT_ROW_LIMIT: usize = 1;
pub const MAX_QUERY_RESULT_ROW_LIMIT: usize = 50_000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub json_columns: Vec<bool>,
    pub rows: Vec<Vec<String>>,
    pub row_limit: Option<usize>,
    pub row_limit_reached: bool,
}

impl QueryResult {
    pub fn cell_detail(&self, row: usize, column: usize) -> Option<(&str, bool)> {
        let value = self.rows.get(row)?.get(column)?;
        let json = self.json_columns.get(column) == Some(&true) && value != "NULL";

        Some((value, json))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryExecutionResult {
    Rows(QueryResult),
    AffectedRows(u64),
}

#[cfg(test)]
mod tests {
    use super::QueryResult;

    #[test]
    fn json_details_require_a_typed_non_null_cell() {
        let result = QueryResult {
            columns: vec!["payload".into(), "payload".into()],
            json_columns: vec![true, false],
            rows: vec![
                vec!["null".into(), "{}".into()],
                vec!["NULL".into(), "null".into()],
            ],
            ..QueryResult::default()
        };

        assert_eq!(result.cell_detail(0, 0), Some(("null", true)));
        assert_eq!(result.cell_detail(0, 1), Some(("{}", false)));
        assert_eq!(result.cell_detail(1, 0), Some(("NULL", false)));
        assert_eq!(result.cell_detail(2, 0), None);
    }
}
