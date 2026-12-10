use crate::models::database_object::{DatabaseObject, DatabaseObjectKind, quote_identifier};
use crate::models::table_browser::{TableCell, TableColumn, TableInsertValue};
use crate::models::table_structure::TableForeignKey;
use sqlx::PgPool;

use super::page_sql::{primary_key_columns, primary_key_predicate};
use super::transaction::{foreign_keys_are_current, lock_write_table, written_foreign_keys};

pub async fn insert_table_row(
    pool: &PgPool,
    object: &DatabaseObject,
    columns: &[TableColumn],
    foreign_keys: &[TableForeignKey],
    values: &[TableInsertValue],
) -> Result<(), TableRowInsertError> {
    validate_insert_input(object, columns, values)?;

    let sql = insert_row_sql(object, columns, values)?;
    let mut query = sqlx::query(&sql);

    for value in values {
        match value {
            TableInsertValue::Default => {}
            TableInsertValue::Null => {
                query = query.bind(Option::<String>::None);
            }
            TableInsertValue::Value(value) => {
                query = query.bind(Some(value.clone()));
            }
        }
    }

    let expected = written_foreign_keys(
        foreign_keys,
        columns.iter().zip(values).filter_map(|(column, value)| {
            (!matches!(value, TableInsertValue::Default)).then_some(column)
        }),
    );

    if expected.is_empty() {
        query.execute(pool).await?;
    } else {
        let mut transaction = pool.begin().await?;

        lock_write_table(&mut transaction, object).await?;

        if !foreign_keys_are_current(&mut transaction, object, &expected).await? {
            return Err(TableRowInsertError::ForeignKeyChanged);
        }

        query.execute(&mut *transaction).await?;
        transaction.commit().await?;
    }

    Ok(())
}

pub async fn delete_table_row(
    pool: &PgPool,
    object: &DatabaseObject,
    columns: &[TableColumn],
    row: &[TableCell],
) -> Result<(), TableRowDeleteError> {
    validate_delete_input(object, columns, row)?;

    let sql = delete_row_sql(object, columns)?;
    let mut query = sqlx::query(&sql);

    for (index, _) in primary_key_columns(columns) {
        let cell = &row[index];
        let value = (!cell.is_null).then(|| cell.value.clone());

        query = query.bind(value);
    }

    let result = query
        .execute(pool)
        .await
        .map_err(TableRowDeleteError::Sqlx)?;

    if result.rows_affected() != 1 {
        return Err(TableRowDeleteError::InvalidRow);
    }

    Ok(())
}

#[derive(Debug)]
pub enum TableCellUpdateError {
    NotATable,
    MissingPrimaryKey,
    PrimaryKeyEditingUnsupported,
    UnsupportedPrimaryKeyType,
    UnsupportedColumnType,
    InvalidCell,
}

#[derive(Debug)]
pub enum TableRowInsertError {
    NotATable,
    ForeignKeyChanged,
    InvalidColumnValues,
    MissingRequiredValue(String),
    UnsupportedColumnType(String),
    Sqlx(sqlx::Error),
}

impl From<sqlx::Error> for TableRowInsertError {
    fn from(error: sqlx::Error) -> Self {
        Self::Sqlx(error)
    }
}

#[derive(Debug)]
pub enum TableRowDeleteError {
    NotATable,
    MissingPrimaryKey,
    UnsupportedPrimaryKeyType,
    InvalidRow,
    Sqlx(sqlx::Error),
}

impl std::fmt::Display for TableCellUpdateError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotATable => write!(formatter, "Only tables can be edited."),
            Self::MissingPrimaryKey => write!(formatter, "Editing requires a primary key."),
            Self::PrimaryKeyEditingUnsupported => {
                write!(formatter, "Primary key columns are read-only for now.")
            }
            Self::UnsupportedPrimaryKeyType => {
                write!(
                    formatter,
                    "Editing is not supported for this primary key type yet."
                )
            }
            Self::UnsupportedColumnType => {
                write!(formatter, "This column type is not editable yet.")
            }
            Self::InvalidCell => write!(formatter, "The selected cell is no longer available."),
        }
    }
}

impl std::fmt::Display for TableRowInsertError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotATable => write!(formatter, "Only tables can be edited."),
            Self::InvalidColumnValues => write!(formatter, "The submitted row is no longer valid."),
            Self::ForeignKeyChanged => write!(
                formatter,
                "The foreign key has changed. Reload before inserting."
            ),
            Self::MissingRequiredValue(column) => {
                write!(formatter, "Missing value for required column {column}.")
            }
            Self::UnsupportedColumnType(column) => {
                write!(
                    formatter,
                    "Column {column} cannot be inserted from this form."
                )
            }
            Self::Sqlx(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::fmt::Display for TableRowDeleteError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotATable => write!(formatter, "Only tables can be edited."),
            Self::MissingPrimaryKey => write!(formatter, "Deleting requires a primary key."),
            Self::UnsupportedPrimaryKeyType => {
                write!(
                    formatter,
                    "Deleting is not supported for this primary key type yet."
                )
            }
            Self::InvalidRow => write!(formatter, "The selected row is no longer available."),
            Self::Sqlx(error) => write!(formatter, "{error}"),
        }
    }
}

pub(super) fn insert_row_sql(
    object: &DatabaseObject,
    columns: &[TableColumn],
    values: &[TableInsertValue],
) -> Result<String, TableRowInsertError> {
    validate_insert_input(object, columns, values)?;

    let mut insert_columns = Vec::new();
    let mut insert_values = Vec::new();
    let mut bind_index = 1;

    for (column, value) in columns.iter().zip(values) {
        if matches!(value, TableInsertValue::Default) {
            continue;
        }

        insert_columns.push(quote_identifier(&column.name));
        insert_values.push(format!("${bind_index}::{}", column.display_type));
        bind_index += 1;
    }

    if insert_columns.is_empty() {
        return Ok(format!(
            "INSERT INTO {} DEFAULT VALUES",
            object.qualified_name()
        ));
    }

    Ok(format!(
        "INSERT INTO {} ({}) VALUES ({})",
        object.qualified_name(),
        insert_columns.join(", "),
        insert_values.join(", ")
    ))
}

pub(super) fn delete_row_sql(
    object: &DatabaseObject,
    columns: &[TableColumn],
) -> Result<String, TableRowDeleteError> {
    if object.kind != DatabaseObjectKind::Table {
        return Err(TableRowDeleteError::NotATable);
    }

    let primary_key_columns = primary_key_columns(columns);

    if primary_key_columns.is_empty() {
        return Err(TableRowDeleteError::MissingPrimaryKey);
    }

    if primary_key_columns
        .iter()
        .any(|(_, column)| !column.is_editable_value_type())
    {
        return Err(TableRowDeleteError::UnsupportedPrimaryKeyType);
    }

    let where_clause = primary_key_predicate(&primary_key_columns, 1);

    Ok(format!(
        "DELETE FROM {} WHERE {where_clause}",
        object.qualified_name()
    ))
}

pub(super) fn validate_update_input(
    object: &DatabaseObject,
    columns: &[TableColumn],
    row: &[TableCell],
    column_index: usize,
) -> Result<(), TableCellUpdateError> {
    if object.kind != DatabaseObjectKind::Table {
        return Err(TableCellUpdateError::NotATable);
    }

    let Some(column) = columns.get(column_index) else {
        return Err(TableCellUpdateError::InvalidCell);
    };

    if row.len() != columns.len() {
        return Err(TableCellUpdateError::InvalidCell);
    }

    if column.is_primary_key {
        return Err(TableCellUpdateError::PrimaryKeyEditingUnsupported);
    }

    if !column.is_editable() {
        return Err(TableCellUpdateError::UnsupportedColumnType);
    }

    let primary_key_columns = primary_key_columns(columns);

    if primary_key_columns.is_empty() {
        return Err(TableCellUpdateError::MissingPrimaryKey);
    }

    if primary_key_columns
        .iter()
        .any(|(_, column)| !column.is_editable_value_type())
    {
        return Err(TableCellUpdateError::UnsupportedPrimaryKeyType);
    }

    Ok(())
}

pub(super) fn validate_insert_input(
    object: &DatabaseObject,
    columns: &[TableColumn],
    values: &[TableInsertValue],
) -> Result<(), TableRowInsertError> {
    if object.kind != DatabaseObjectKind::Table {
        return Err(TableRowInsertError::NotATable);
    }

    if columns.len() != values.len() {
        return Err(TableRowInsertError::InvalidColumnValues);
    }

    for (column, value) in columns.iter().zip(values) {
        match value {
            TableInsertValue::Default => {
                if column.is_required_for_insert() {
                    return Err(TableRowInsertError::MissingRequiredValue(
                        column.name.clone(),
                    ));
                }
            }
            TableInsertValue::Null => {
                if !column.is_insertable() {
                    return Err(TableRowInsertError::UnsupportedColumnType(
                        column.name.clone(),
                    ));
                }

                if !column.is_nullable {
                    return Err(TableRowInsertError::MissingRequiredValue(
                        column.name.clone(),
                    ));
                }
            }
            TableInsertValue::Value(_) => {
                if !column.is_insertable() {
                    return Err(TableRowInsertError::UnsupportedColumnType(
                        column.name.clone(),
                    ));
                }
            }
        }
    }

    Ok(())
}

pub(super) fn validate_delete_input(
    object: &DatabaseObject,
    columns: &[TableColumn],
    row: &[TableCell],
) -> Result<(), TableRowDeleteError> {
    if row.len() != columns.len() {
        return Err(TableRowDeleteError::InvalidRow);
    }

    delete_row_sql(object, columns).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::browser::load_table_page;
    use crate::models::table_browser::TableInsertValue::{Default, Value};

    #[tokio::test]
    #[ignore = "requires DATABASE_URL pointing to a disposable PostgreSQL database"]
    async fn stale_fk_retarget_blocks_only_inserts_writing_the_key() {
        let pool = PgPool::connect(&std::env::var("DATABASE_URL").unwrap())
            .await
            .unwrap();

        let schema = format!("retarget_{}", uuid::Uuid::new_v4().simple());

        let object = DatabaseObject {
            schema: schema.clone(),
            name: "child".into(),
            kind: DatabaseObjectKind::Table,
        };

        let table = object.qualified_name();

        sqlx::raw_sql(&format!(
            "CREATE SCHEMA {schema};
             CREATE TABLE {schema}.first_parent (id int PRIMARY KEY);
             CREATE TABLE {schema}.second_parent (id int PRIMARY KEY);
             INSERT INTO {schema}.first_parent VALUES (1), (2);
             INSERT INTO {schema}.second_parent VALUES (1), (2);
             CREATE TABLE {table} (id int PRIMARY KEY, parent int CONSTRAINT fk REFERENCES {schema}.first_parent);
             INSERT INTO {table} VALUES (1, 1)"
        ))
        .execute(&pool)
        .await
        .unwrap();

        let page = load_table_page(&pool, &object, 0, 10, &[], None)
            .await
            .unwrap();

        sqlx::raw_sql(&format!(
            "ALTER TABLE {table} DROP CONSTRAINT fk;
             ALTER TABLE {table} ADD CONSTRAINT fk FOREIGN KEY (parent) REFERENCES {schema}.second_parent"
        ))
        .execute(&pool)
        .await
        .unwrap();

        let current = load_table_page(&pool, &object, 0, 10, &[], None)
            .await
            .unwrap();

        let old = &page.foreign_keys[0];
        let new = &current.foreign_keys[0];

        assert_eq!(old.referenced_table, "first_parent");
        assert_eq!(new.referenced_table, "second_parent");
        assert_eq!(old.name, new.name);
        assert_ne!(old.constraint_oid, new.constraint_oid);
        assert_eq!(page.columns, current.columns);

        let values = [Value("2".into()), Value("2".into())];

        assert!(matches!(
            insert_table_row(&pool, &object, &page.columns, &page.foreign_keys, &values).await,
            Err(TableRowInsertError::ForeignKeyChanged)
        ));

        assert_eq!(
            load_table_page(&pool, &object, 0, 10, &[], None)
                .await
                .unwrap()
                .rows,
            page.rows
        );

        insert_table_row(
            &pool,
            &object,
            &page.columns,
            &page.foreign_keys,
            &[Value("3".into()), Default],
        )
        .await
        .unwrap();

        insert_table_row(
            &pool,
            &object,
            &current.columns,
            &current.foreign_keys,
            &values,
        )
        .await
        .unwrap();

        sqlx::raw_sql(&format!(
            "ALTER TABLE {table} RENAME TO old_child;
             CREATE TABLE {table} (LIKE {schema}.old_child INCLUDING ALL)"
        ))
        .execute(&pool)
        .await
        .unwrap();

        assert!(matches!(
            insert_table_row(
                &pool,
                &object,
                &current.columns,
                &current.foreign_keys,
                &values,
            )
            .await,
            Err(TableRowInsertError::ForeignKeyChanged)
        ));

        sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
            .execute(&pool)
            .await
            .unwrap();
    }
}
