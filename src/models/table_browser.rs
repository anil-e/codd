pub(crate) mod reference_mapping;

use crate::models::database_object::DatabaseObject;
use crate::models::table_structure::TableForeignKey;

pub const DEFAULT_PAGE_SIZE: u32 = 100;
pub const PAGE_SIZE_OPTIONS: &[u32] = &[50, 100, 250, 500];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnTypeGroup {
    Boolean,
    Binary,
    DateTime,
    Json,
    Numeric,
    Text,
    Other,
}

impl ColumnTypeGroup {
    pub fn from_postgres_type(type_name: &str) -> Self {
        match type_name.to_ascii_lowercase().as_str() {
            "bool" | "boolean" => Self::Boolean,
            "bytea" => Self::Binary,
            "date" | "time" | "timetz" | "timestamp" | "timestamptz" => Self::DateTime,
            "json" | "jsonb" => Self::Json,
            "int2" | "int4" | "int8" | "float4" | "float8" | "numeric" | "money" | "oid" => {
                Self::Numeric
            }
            "bpchar" | "char" | "citext" | "name" | "text" | "varchar" => Self::Text,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableColumn {
    pub name: String,
    pub display_type: String,
    pub type_name: String,
    pub enum_values: Vec<String>,
    pub type_group: ColumnTypeGroup,
    pub is_array: bool,
    pub is_range: bool,
    pub is_nullable: bool,
    pub is_primary_key: bool,
    pub has_default: bool,
    pub is_identity: bool,
    pub is_generated: bool,
    pub ordinal_position: i32,
}

impl TableColumn {
    pub fn is_json(&self) -> bool {
        self.type_group == ColumnTypeGroup::Json && !self.is_array
    }

    pub fn is_editable(&self) -> bool {
        !self.is_primary_key
            && !self.is_identity
            && !self.is_generated
            && self.is_editable_value_type()
    }

    pub fn is_editable_value_type(&self) -> bool {
        self.type_group != ColumnTypeGroup::Binary
    }

    pub fn is_insertable(&self) -> bool {
        !self.is_identity && !self.is_generated && self.is_editable_value_type()
    }

    pub fn is_required_for_insert(&self) -> bool {
        !self.is_nullable && !self.has_default && !self.is_identity && !self.is_generated
    }

    pub fn uses_text_display(&self) -> bool {
        self.is_array
            || self.is_range
            || matches!(self.type_group, ColumnTypeGroup::Json)
            || matches!(
                self.type_name.to_ascii_lowercase().as_str(),
                "numeric" | "decimal" | "money" | "inet" | "cidr" | "macaddr" | "macaddr8"
            )
            || self.type_name.eq_ignore_ascii_case("uuid")
            || !self.enum_values.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableCell {
    pub value: String,
    pub is_null: bool,
}

impl TableCell {
    pub fn null() -> Self {
        Self {
            value: "NULL".to_string(),
            is_null: true,
        }
    }

    pub fn new(value: String) -> Self {
        Self {
            value,
            is_null: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TableInsertValue {
    Default,
    Null,
    Value(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TablePage {
    pub object: DatabaseObject,
    pub columns: Vec<TableColumn>,
    pub foreign_keys: Vec<TableForeignKey>,
    pub rows: Vec<Vec<TableCell>>,
    pub row_versions: Vec<String>,
    pub offset: u32,
    pub page_size: u32,
    pub has_next_page: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableCellChange {
    pub column_index: usize,
    pub value: TableCell,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableRowEdit {
    pub row_index: usize,
    pub original_row: Vec<TableCell>,
    pub version: String,
    pub changes: Vec<TableCellChange>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableSort {
    pub column_name: String,
    pub direction: SortDirection,
}

impl TableSort {
    pub fn new(column_name: String, direction: SortDirection) -> Self {
        Self {
            column_name,
            direction,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Ascending,
    Descending,
}

impl SortDirection {
    pub fn sql(self) -> &'static str {
        match self {
            Self::Ascending => "ASC",
            Self::Descending => "DESC",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TableFilter {
    Column {
        column_name: String,
        operator: FilterOperator,
        value: Option<String>,
    },
    CustomSql {
        expression: String,
    },
}

impl TableFilter {
    pub fn column(column_name: String, operator: FilterOperator, value: Option<String>) -> Self {
        Self::Column {
            column_name,
            operator,
            value,
        }
    }

    pub fn custom_sql(expression: impl Into<String>) -> Self {
        Self::CustomSql {
            expression: expression.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterOperator {
    Equal,
    NotEqual,
    GreaterThan,
    GreaterThanOrEqual,
    LessThan,
    LessThanOrEqual,
    Like,
    ILike,
    IsNull,
    IsNotNull,
}

impl FilterOperator {
    pub fn label(self) -> &'static str {
        match self {
            Self::Equal => "=",
            Self::NotEqual => "!=",
            Self::GreaterThan => ">",
            Self::GreaterThanOrEqual => ">=",
            Self::LessThan => "<",
            Self::LessThanOrEqual => "<=",
            Self::Like => "LIKE",
            Self::ILike => "ILIKE",
            Self::IsNull => "IS NULL",
            Self::IsNotNull => "IS NOT NULL",
        }
    }

    pub fn needs_value(self) -> bool {
        !matches!(self, Self::IsNull | Self::IsNotNull)
    }

    pub fn for_column(column: &TableColumn) -> &'static [Self] {
        match column.type_group {
            ColumnTypeGroup::Boolean => {
                &[Self::Equal, Self::NotEqual, Self::IsNull, Self::IsNotNull]
            }
            ColumnTypeGroup::DateTime | ColumnTypeGroup::Numeric => &[
                Self::Equal,
                Self::NotEqual,
                Self::GreaterThan,
                Self::GreaterThanOrEqual,
                Self::LessThan,
                Self::LessThanOrEqual,
                Self::IsNull,
                Self::IsNotNull,
            ],
            ColumnTypeGroup::Text => &[
                Self::Equal,
                Self::NotEqual,
                Self::Like,
                Self::ILike,
                Self::IsNull,
                Self::IsNotNull,
            ],
            ColumnTypeGroup::Binary | ColumnTypeGroup::Json => &[Self::IsNull, Self::IsNotNull],
            ColumnTypeGroup::Other if column.uses_text_display() => &[
                Self::Equal,
                Self::NotEqual,
                Self::Like,
                Self::ILike,
                Self::IsNull,
                Self::IsNotNull,
            ],
            ColumnTypeGroup::Other => &[Self::Equal, Self::NotEqual, Self::IsNull, Self::IsNotNull],
        }
    }

    pub fn is_supported_for(self, column: &TableColumn) -> bool {
        Self::for_column(column).contains(&self)
    }
}

#[cfg(test)]
mod tests {
    use super::reference_mapping::reference_values;
    use super::{ColumnTypeGroup, TableColumn};
    use crate::models::table_structure::{ForeignKeyAction, TableForeignKey};

    fn foreign_key() -> TableForeignKey {
        TableForeignKey {
            constraint_oid: 5,
            name: "category_fk".into(),
            columns: vec!["category".into(), "enabled".into()],
            referenced_schema: "public".into(),
            referenced_table: "categories".into(),
            referenced_columns: vec!["name".into(), "active".into()],
            on_update: ForeignKeyAction::NoAction,
            on_delete: ForeignKeyAction::NoAction,
            is_deferrable: false,
            is_initially_deferred: false,
        }
    }

    #[test]
    fn picked_values_follow_constraint_order_without_coercing_enum_labels() {
        let mut enabled = column("bool");
        enabled.name = "enabled".into();
        let mut category = column("category");
        category.name = "category".into();
        category.enum_values = vec!["NULL".into(), "".into()];
        let columns = [enabled, category];

        let changes = |values| {
            reference_values(
                &foreign_key(),
                &columns,
                0,
                TableColumn::is_editable,
                values,
            )
        };

        assert_eq!(
            changes(vec!["NULL".into(), "t".into()]),
            Some(vec![(1, "NULL".into()), (0, "true".into())])
        );

        assert_eq!(
            changes(vec!["".into(), "f".into()]),
            Some(vec![(1, "".into()), (0, "false".into())])
        );

        assert_eq!(changes(vec!["NULL".into()]), None);
        assert_eq!(changes(vec!["NULL".into(), "unknown".into()]), None);
        assert_eq!(changes(vec!["unknown".into(), "t".into()]), None);
    }

    #[test]
    fn composite_picker_requires_every_column_to_be_writable_for_its_workflow() {
        let mut category = column("text");
        category.name = "category".into();
        let mut enabled = column("bool");
        enabled.name = "enabled".into();
        enabled.is_primary_key = true;
        let mut columns = [category, enabled, column("text")];

        let pick = |columns: &[TableColumn], index, writable| {
            reference_values(
                &foreign_key(),
                columns,
                index,
                writable,
                vec!["A".into(), "true".into()],
            )
        };

        assert!(pick(&columns, 0, TableColumn::is_insertable).is_some());
        assert!(pick(&columns, 0, TableColumn::is_editable).is_none());
        assert!(pick(&columns, 2, TableColumn::is_insertable).is_none());
        assert!(pick(&columns[..1], 0, TableColumn::is_insertable).is_none());

        columns[1].is_generated = true;
        assert!(pick(&columns, 0, TableColumn::is_insertable).is_none());
    }

    #[test]
    fn generated_identity_and_primary_key_columns_are_read_only() {
        let mut value = column("text");

        assert!(value.is_editable());

        value.is_generated = true;

        assert!(!value.is_editable());

        value.is_generated = false;
        value.is_identity = true;

        assert!(!value.is_editable());

        value.is_identity = false;
        value.is_primary_key = true;

        assert!(!value.is_editable());
        assert!(value.is_insertable());
    }

    #[test]
    fn groups_common_postgres_types() {
        assert_eq!(
            ColumnTypeGroup::from_postgres_type("BOOL"),
            ColumnTypeGroup::Boolean
        );
        assert_eq!(
            ColumnTypeGroup::from_postgres_type("int8"),
            ColumnTypeGroup::Numeric
        );
        assert_eq!(
            ColumnTypeGroup::from_postgres_type("VARCHAR"),
            ColumnTypeGroup::Text
        );
        assert_eq!(
            ColumnTypeGroup::from_postgres_type("timestamptz"),
            ColumnTypeGroup::DateTime
        );
        assert_eq!(
            ColumnTypeGroup::from_postgres_type("jsonb"),
            ColumnTypeGroup::Json
        );
        assert_eq!(
            ColumnTypeGroup::from_postgres_type("uuid"),
            ColumnTypeGroup::Other
        );
    }

    #[test]
    fn uses_text_display_for_types_that_need_stable_postgres_formatting() {
        assert!(column("numeric").uses_text_display());
        assert!(column("decimal").uses_text_display());
        assert!(column("money").uses_text_display());
        assert!(column("uuid").uses_text_display());
        assert!(column("inet").uses_text_display());
        assert!(column("cidr").uses_text_display());
        assert!(column("macaddr").uses_text_display());
        assert!(column("macaddr8").uses_text_display());
    }

    #[test]
    fn uses_text_display_for_postgres_special_types() {
        let mut column = column("jsonb");
        column.type_group = ColumnTypeGroup::Json;

        assert!(column.uses_text_display());
    }

    #[test]
    fn keeps_native_display_for_datetime_types() {
        assert!(!column("date").uses_text_display());
        assert!(!column("timetz").uses_text_display());
    }

    #[test]
    fn uses_text_display_for_arrays_and_ranges() {
        let mut array = column("_int4");
        array.is_array = true;
        let mut range = column("daterange");
        range.is_range = true;

        assert!(array.uses_text_display());
        assert!(range.uses_text_display());
    }

    #[test]
    fn keeps_native_display_for_unrecognized_postgres_types() {
        assert!(!column("custom_type").uses_text_display());
    }

    #[test]
    fn keeps_native_display_for_basic_numeric_types() {
        assert!(!column("int8").uses_text_display());
        assert!(!column("float8").uses_text_display());
    }

    fn column(type_name: &str) -> TableColumn {
        TableColumn {
            name: "value".to_string(),
            display_type: type_name.to_string(),
            type_name: type_name.to_string(),
            enum_values: Vec::new(),
            type_group: ColumnTypeGroup::from_postgres_type(type_name),
            is_array: false,
            is_range: false,
            is_nullable: false,
            is_primary_key: false,
            has_default: false,
            is_identity: false,
            is_generated: false,
            ordinal_position: 1,
        }
    }
}
