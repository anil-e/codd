use std::collections::HashSet;

use sqlx::{PgPool, Postgres, Transaction};

use super::editing::validate_update_input;
use super::page_sql::{ROW_VERSION_SQL, primary_key_columns, primary_key_predicate};
use crate::models::database_object::{DatabaseObject, quote_identifier};
use crate::models::table_browser::{TableColumn, TableRowEdit};
use crate::models::table_structure::TableForeignKey;

#[derive(Debug)]
pub enum TableEditError {
    Conflict { row_index: usize },
    Failed(String),
    CommitUnknown(String),
}

impl std::fmt::Display for TableEditError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict { row_index } => write!(
                formatter,
                "Row {} has changed. Reload before saving.",
                row_index.saturating_add(1)
            ),
            Self::Failed(message) => formatter.write_str(message),
            Self::CommitUnknown(message) => write!(
                formatter,
                "The commit outcome is unknown. Reload before retrying: {message}"
            ),
        }
    }
}

impl std::error::Error for TableEditError {}

impl From<sqlx::Error> for TableEditError {
    fn from(error: sqlx::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

pub async fn apply_table_edits(
    pool: &PgPool,
    object: &DatabaseObject,
    columns: &[TableColumn],
    foreign_keys: &[TableForeignKey],
    edits: &[TableRowEdit],
) -> Result<(), TableEditError> {
    validate_edits(object, columns, edits)?;

    if edits.is_empty() {
        return Ok(());
    }

    let mut transaction = pool.begin().await?;
    let result = apply_locked_edits(&mut transaction, object, columns, foreign_keys, edits).await;

    if let Err(error) = result {
        transaction.rollback().await?;

        return Err(error);
    }

    transaction.commit().await.map_err(|error| match &error {
        sqlx::Error::Database(database)
            if database
                .code()
                .is_some_and(|code| code.starts_with("23") || code.starts_with("40")) =>
        {
            TableEditError::Failed(error.to_string())
        }
        _ => TableEditError::CommitUnknown(error.to_string()),
    })?;

    Ok(())
}

fn validate_edits(
    object: &DatabaseObject,
    columns: &[TableColumn],
    edits: &[TableRowEdit],
) -> Result<(), TableEditError> {
    if edits.len() > 500 || columns.len() > 1600 {
        return Err(TableEditError::Failed("Too many staged edits.".to_string()));
    }

    let mut identities = HashSet::new();
    let mut row_indices = HashSet::new();
    let primary_key_columns = primary_key_columns(columns);

    for edit in edits {
        if edit.version.is_empty() || edit.changes.is_empty() || edit.changes.len() > columns.len()
        {
            return Err(TableEditError::Failed("Invalid staged row.".to_string()));
        }

        let mut changed_columns = HashSet::new();

        for change in &edit.changes {
            validate_update_input(object, columns, &edit.original_row, change.column_index)
                .map_err(|error| TableEditError::Failed(error.to_string()))?;

            if !changed_columns.insert(change.column_index)
                || (change.value.is_null && !columns[change.column_index].is_nullable)
            {
                return Err(TableEditError::Failed("Invalid staged cell.".to_string()));
            }
        }

        let identity = primary_key_columns
            .iter()
            .map(|(index, _)| &edit.original_row[*index])
            .map(|cell| (!cell.is_null).then_some(cell.value.as_str()))
            .collect::<Vec<_>>();

        if identity.iter().any(Option::is_none)
            || !identities.insert(identity)
            || !row_indices.insert(edit.row_index)
        {
            return Err(TableEditError::Failed(
                "Duplicate or invalid row identity.".to_string(),
            ));
        }
    }

    Ok(())
}

#[derive(sqlx::FromRow)]
struct ColumnMetadata {
    name: String,
    display_type: String,
    is_primary_key: bool,
    is_nullable: bool,
    is_identity: bool,
    is_generated: bool,
    ordinal_position: i32,
}

pub(super) fn written_foreign_keys<'a>(
    foreign_keys: &'a [TableForeignKey],
    columns: impl Iterator<Item = &'a TableColumn>,
) -> Vec<&'a TableForeignKey> {
    if foreign_keys.is_empty() {
        return Vec::new();
    }

    let written: HashSet<_> = columns.map(|column| column.name.as_str()).collect();

    foreign_keys
        .iter()
        .filter(|key| {
            key.columns
                .iter()
                .any(|name| written.contains(name.as_str()))
        })
        .collect()
}

pub(super) async fn lock_write_table(
    transaction: &mut Transaction<'_, Postgres>,
    object: &DatabaseObject,
) -> Result<(), sqlx::Error> {
    sqlx::query(&format!(
        "LOCK TABLE {} IN ROW EXCLUSIVE MODE",
        object.qualified_name()
    ))
    .execute(&mut **transaction)
    .await?;

    Ok(())
}

pub(super) async fn foreign_keys_are_current(
    transaction: &mut Transaction<'_, Postgres>,
    object: &DatabaseObject,
    expected: &[&TableForeignKey],
) -> Result<bool, sqlx::Error> {
    if expected.is_empty() {
        return Ok(true);
    }

    let actual = super::load_foreign_keys(&mut **transaction, object, false).await?;

    Ok(expected.iter().all(|key| {
        actual.iter().any(|current| {
            current.constraint_oid == key.constraint_oid && current.columns == key.columns
        })
    }))
}

async fn apply_locked_edits(
    transaction: &mut Transaction<'_, Postgres>,
    object: &DatabaseObject,
    columns: &[TableColumn],
    foreign_keys: &[TableForeignKey],
    edits: &[TableRowEdit],
) -> Result<(), TableEditError> {
    sqlx::query("SET LOCAL lock_timeout = '5s'")
        .execute(&mut **transaction)
        .await?;

    sqlx::query("SET LOCAL statement_timeout = '30s'")
        .execute(&mut **transaction)
        .await?;

    lock_write_table(transaction, object).await?;

    let metadata = sqlx::query_as::<_, ColumnMetadata>(
        "SELECT a.attname AS name, format_type(a.atttypid, a.atttypmod) AS display_type,
         EXISTS (SELECT 1 FROM pg_constraint c WHERE c.conrelid = a.attrelid
             AND c.contype = 'p' AND a.attnum = ANY(c.conkey)) AS is_primary_key,
         NOT a.attnotnull AS is_nullable, a.attidentity <> '' AS is_identity,
         a.attgenerated <> '' AS is_generated, a.attnum::int4 AS ordinal_position
         FROM pg_attribute a WHERE a.attrelid = to_regclass($1)
             AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum",
    )
    .bind(object.qualified_name())
    .fetch_all(&mut **transaction)
    .await?;

    let expected = written_foreign_keys(
        foreign_keys,
        edits.iter().flat_map(|edit| {
            edit.changes
                .iter()
                .map(|change| &columns[change.column_index])
        }),
    );

    if metadata.len() != columns.len()
        || metadata.iter().zip(columns).any(|(actual, expected)| {
            actual.name != expected.name
                || actual.display_type != expected.display_type
                || actual.is_primary_key != expected.is_primary_key
                || actual.is_nullable != expected.is_nullable
                || actual.is_identity != expected.is_identity
                || actual.is_generated != expected.is_generated
                || actual.ordinal_position != expected.ordinal_position
        })
        || !foreign_keys_are_current(transaction, object, &expected).await?
    {
        return Err(TableEditError::Failed(
            "The table definition has changed. Reload before saving.".to_string(),
        ));
    }

    let primary_key_columns = primary_key_columns(columns);
    let predicate = primary_key_predicate(&primary_key_columns, 1);
    let lock_sql = format!(
        "SELECT {ROW_VERSION_SQL} FROM {} WHERE {predicate} LIMIT 2 FOR UPDATE",
        object.qualified_name()
    );
    let mut locked_versions = HashSet::new();

    for edit in edits {
        let mut query = sqlx::query_scalar::<_, String>(&lock_sql);

        for (index, _) in &primary_key_columns {
            query = query.bind(&edit.original_row[*index].value);
        }

        let versions = query.fetch_all(&mut **transaction).await?;

        if versions.len() != 1 || versions[0] != edit.version {
            return Err(TableEditError::Conflict {
                row_index: edit.row_index,
            });
        }

        if !locked_versions.insert(versions[0].clone()) {
            return Err(TableEditError::Failed(
                "Duplicate row identity.".to_string(),
            ));
        }
    }

    for edit in edits {
        let assignments = edit
            .changes
            .iter()
            .enumerate()
            .map(|(index, change)| {
                let column = &columns[change.column_index];

                format!(
                    "{} = ${}::{}",
                    quote_identifier(&column.name),
                    index + 1,
                    column.display_type
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let key_predicate = primary_key_predicate(&primary_key_columns, edit.changes.len() + 1);
        let sql = format!(
            "UPDATE {} SET {assignments} WHERE {key_predicate} AND {ROW_VERSION_SQL} = ${}::text",
            object.qualified_name(),
            edit.changes.len() + primary_key_columns.len() + 1
        );
        let mut query = sqlx::query(&sql);

        for change in &edit.changes {
            query = query.bind((!change.value.is_null).then_some(change.value.value.as_str()));
        }

        for (index, _) in &primary_key_columns {
            query = query.bind(&edit.original_row[*index].value);
        }

        let result = query
            .bind(&edit.version)
            .execute(&mut **transaction)
            .await?;

        if result.rows_affected() != 1 {
            return Err(TableEditError::Conflict {
                row_index: edit.row_index,
            });
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::browser::load_table_page;
    use crate::models::database_object::DatabaseObjectKind;
    use crate::models::table_browser::{TableCell, TableCellChange, TablePage};

    async fn save(
        pool: &PgPool,
        page: &TablePage,
        edits: &[TableRowEdit],
    ) -> Result<(), TableEditError> {
        apply_table_edits(pool, &page.object, &page.columns, &page.foreign_keys, edits).await
    }

    fn edit(page: &TablePage, row_index: usize, values: &[(usize, &str)]) -> TableRowEdit {
        TableRowEdit {
            row_index,
            original_row: page.rows[row_index].clone(),
            version: page.row_versions[row_index].clone(),
            changes: values
                .iter()
                .map(|(column_index, value)| TableCellChange {
                    column_index: *column_index,
                    value: TableCell::new((*value).to_string()),
                })
                .collect(),
        }
    }

    #[test]
    fn staged_edit_validation_rejects_invalid_edits() {
        let object = DatabaseObject {
            schema: "public".to_string(),
            name: "rows".to_string(),
            kind: DatabaseObjectKind::Table,
        };
        let columns = vec![
            super::super::tests::column("id", true),
            super::super::tests::column("value", false),
        ];
        let valid = TableRowEdit {
            row_index: 0,
            original_row: vec![
                TableCell::new("1".to_string()),
                TableCell::new("old".to_string()),
            ],
            version: "version".to_string(),
            changes: vec![TableCellChange {
                column_index: 1,
                value: TableCell::new("new".to_string()),
            }],
        };

        assert!(validate_edits(&object, &columns, std::slice::from_ref(&valid)).is_ok());
        assert!(validate_edits(&object, &columns, &[valid.clone(), valid.clone()]).is_err());

        let mut duplicate_cell = valid.clone();
        duplicate_cell
            .changes
            .push(duplicate_cell.changes[0].clone());

        assert!(validate_edits(&object, &columns, &[duplicate_cell]).is_err());

        let mut primary_key = valid.clone();
        primary_key.changes[0].column_index = 0;

        assert!(validate_edits(&object, &columns, &[primary_key]).is_err());

        let mut generated_columns = columns.clone();
        generated_columns[1].is_generated = true;

        assert!(validate_edits(&object, &generated_columns, std::slice::from_ref(&valid)).is_err());

        generated_columns[1].is_generated = false;
        generated_columns[1].is_identity = true;

        assert!(validate_edits(&object, &generated_columns, std::slice::from_ref(&valid)).is_err());
        assert!(validate_edits(&object, &columns, &vec![valid.clone(); 501]).is_err());
        assert!(validate_edits(&object, &vec![columns[0].clone(); 1601], &[valid]).is_err());
    }

    #[test]
    fn commit_errors_are_not_implicitly_retryable() {
        let error = TableEditError::CommitUnknown("connection lost".to_string());

        assert!(error.to_string().contains("Reload before retrying"));
        assert!(
            TableEditError::Conflict { row_index: 0 }
                .to_string()
                .starts_with("Row 1 ")
        );
    }

    #[tokio::test]
    #[ignore = "requires DATABASE_URL pointing to a disposable PostgreSQL database with CREATEROLE"]
    async fn column_select_grants_allow_read_only_browsing() {
        let url = std::env::var("DATABASE_URL").unwrap();
        let pool = PgPool::connect(&url).await.unwrap();
        let schema = format!("column_grants_{}", uuid::Uuid::new_v4().simple());
        let role = format!("reader_{}", uuid::Uuid::new_v4().simple());
        let quoted_role = quote_identifier(&role);
        let object = DatabaseObject {
            schema: schema.clone(),
            name: "rows".to_string(),
            kind: DatabaseObjectKind::Table,
        };
        let table = object.qualified_name();

        sqlx::query(&format!("CREATE ROLE {quoted_role}"))
            .execute(&pool)
            .await
            .unwrap();

        sqlx::query(&format!("CREATE SCHEMA {}", quote_identifier(&schema)))
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(&format!(
            "CREATE TABLE {table} (id integer PRIMARY KEY, value text)"
        ))
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(&format!(
            "INSERT INTO {table} VALUES (1, 'first'), (2, 'second'), (3, 'third')"
        ))
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(&format!(
            "GRANT USAGE ON SCHEMA {} TO {quoted_role}",
            quote_identifier(&schema)
        ))
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(&format!(
            "GRANT SELECT (id, value) ON {table} TO {quoted_role}"
        ))
        .execute(&pool)
        .await
        .unwrap();

        let set_role = format!("SET ROLE {quoted_role}");
        let reader = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .after_connect(move |connection, _| {
                let set_role = set_role.clone();
                Box::pin(async move {
                    sqlx::query(&set_role).execute(connection).await?;

                    Ok(())
                })
            })
            .connect(&url)
            .await
            .unwrap();

        let error = sqlx::query(&format!("SELECT {ROW_VERSION_SQL}, id, value FROM {table}"))
            .fetch_all(&reader)
            .await
            .unwrap_err();

        assert_eq!(
            error.as_database_error().unwrap().code().as_deref(),
            Some("42501")
        );

        let filters = [crate::models::table_browser::TableFilter::column(
            "id".to_string(),
            crate::models::table_browser::FilterOperator::GreaterThan,
            Some("1".to_string()),
        )];

        let page = load_table_page(&reader, &object, 0, 1, &filters, None)
            .await
            .unwrap();

        assert_eq!(
            page.rows,
            vec![vec![
                TableCell::new("2".to_string()),
                TableCell::new("second".to_string())
            ]]
        );
        assert!(page.has_next_page);
        assert!(page.row_versions.is_empty());

        let staged = TableRowEdit {
            row_index: 0,
            original_row: page.rows[0].clone(),
            version: String::new(),
            changes: vec![TableCellChange {
                column_index: 1,
                value: TableCell::new("changed".to_string()),
            }],
        };

        assert!(matches!(
            save(&reader, &page, &[staged]).await,
            Err(TableEditError::Failed(_))
        ));

        sqlx::query(&format!(
            "REVOKE SELECT (value) ON {table} FROM {quoted_role}"
        ))
        .execute(&pool)
        .await
        .unwrap();

        let error = load_table_page(&reader, &object, 0, 1, &filters, None)
            .await
            .unwrap_err();

        assert_eq!(
            error.as_database_error().unwrap().code().as_deref(),
            Some("42501")
        );

        reader.close().await;

        sqlx::query(&format!(
            "DROP SCHEMA {} CASCADE",
            quote_identifier(&schema)
        ))
        .execute(&pool)
        .await
        .unwrap();

        sqlx::query(&format!("DROP ROLE {quoted_role}"))
            .execute(&pool)
            .await
            .unwrap();

        pool.close().await;
    }

    #[test]
    fn version_projection_does_not_change_visible_columns() {
        let object = DatabaseObject {
            schema: "public".to_string(),
            name: "rows".to_string(),
            kind: DatabaseObjectKind::Table,
        };

        let query = super::super::page_sql::table_page_sql_with_filters(
            &object,
            &[],
            0,
            10,
            &[],
            None,
            true,
        )
        .unwrap();

        assert_eq!(
            query.sql,
            format!(
                "SELECT {ROW_VERSION_SQL}, * FROM \"public\".\"rows\" ORDER BY ctid LIMIT 11 OFFSET 0"
            )
        );
    }

    #[tokio::test]
    #[ignore = "requires DATABASE_URL pointing to a disposable PostgreSQL database"]
    async fn stale_fk_retarget_blocks_only_writes_to_the_key() {
        use super::super::editing::{TableRowInsertError, insert_table_row};
        use crate::models::table_browser::TableInsertValue::{Default, Value};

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
             CREATE TABLE {table} (id int PRIMARY KEY, parent int CONSTRAINT fk REFERENCES {schema}.first_parent, note text);
             INSERT INTO {table} VALUES (1, 1, 'original')"
        )).execute(&pool).await.unwrap();

        let page = load_table_page(&pool, &object, 0, 10, &[], None)
            .await
            .unwrap();

        sqlx::raw_sql(&format!(
            "ALTER TABLE {table} DROP CONSTRAINT fk;
             ALTER TABLE {table} ADD CONSTRAINT fk FOREIGN KEY (parent) REFERENCES {schema}.second_parent"
        )).execute(&pool).await.unwrap();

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
        assert_eq!(page.row_versions, current.row_versions);

        assert!(matches!(
            save(&pool, &page, &[edit(&page, 0, &[(1, "2")])]).await,
            Err(TableEditError::Failed(message)) if message == "The table definition has changed. Reload before saving."
        ));

        let values = [Value("2".into()), Value("2".into()), Default];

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

        save(&pool, &page, &[edit(&page, 0, &[(2, "unrelated")])])
            .await
            .unwrap();

        insert_table_row(
            &pool,
            &object,
            &page.columns,
            &page.foreign_keys,
            &[Value("3".into()), Default, Default],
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

        let page = load_table_page(&pool, &object, 0, 10, &[], None)
            .await
            .unwrap();

        save(&pool, &page, &[edit(&page, 0, &[(1, "2")])])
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
            insert_table_row(&pool, &object, &page.columns, &page.foreign_keys, &values).await,
            Err(TableRowInsertError::ForeignKeyChanged)
        ));

        sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
            .execute(&pool)
            .await
            .unwrap();
    }

    #[tokio::test]
    #[ignore = "requires DATABASE_URL pointing to a disposable PostgreSQL database"]
    async fn staged_updates_are_atomic_and_detect_conflicts() {
        let pool = PgPool::connect(&std::env::var("DATABASE_URL").unwrap())
            .await
            .unwrap();
        let schema = format!("staged_{}", uuid::Uuid::new_v4().simple());
        let object = DatabaseObject {
            schema: schema.clone(),
            name: "quoted \" rows".to_string(),
            kind: DatabaseObjectKind::Table,
        };

        sqlx::query(&format!("CREATE SCHEMA {}", quote_identifier(&schema)))
            .execute(&pool)
            .await
            .unwrap();

        let table = object.qualified_name();

        sqlx::query(&format!("CREATE TABLE {table} (\"tenant id\" integer, \"key\" integer, a integer, b integer, PRIMARY KEY (\"tenant id\", \"key\"), CHECK (a <= b), UNIQUE (a) DEFERRABLE INITIALLY DEFERRED, UNIQUE (b))"))
            .execute(&pool).await.unwrap();
        sqlx::query(&format!(
            "INSERT INTO {table} VALUES (1, 1, 1, 2), (1, 2, 3, 4)"
        ))
        .execute(&pool)
        .await
        .unwrap();

        let page = load_table_page(&pool, &object, 0, 100, &[], None)
            .await
            .unwrap();

        assert_eq!(page.rows[0].len(), 4);
        assert_eq!(page.row_versions.len(), 2);

        let valid = edit(&page, 0, &[(2, "5"), (3, "6")]);
        let invalid = edit(&page, 1, &[(2, "9")]);

        assert!(matches!(
            save(&pool, &page, &[valid.clone(), invalid]).await,
            Err(TableEditError::Failed(_))
        ));
        assert_eq!(
            load_table_page(&pool, &object, 0, 100, &[], None)
                .await
                .unwrap()
                .rows,
            page.rows
        );
        assert!(
            save(&pool, &page, &[valid.clone(), valid.clone()])
                .await
                .is_err()
        );

        save(&pool, &page, std::slice::from_ref(&valid))
            .await
            .unwrap();

        assert!(matches!(
            save(&pool, &page, &[valid]).await,
            Err(TableEditError::Conflict { row_index: 0 })
        ));

        let page = load_table_page(&pool, &object, 0, 100, &[], None)
            .await
            .unwrap();
        let deferred = edit(&page, 1, &[(2, "5"), (3, "7")]);

        assert!(matches!(
            save(&pool, &page, &[deferred]).await,
            Err(TableEditError::Failed(_))
        ));

        let unique = edit(&page, 1, &[(3, "6")]);

        assert!(matches!(
            save(&pool, &page, &[unique]).await,
            Err(TableEditError::Failed(_))
        ));
        assert_eq!(
            load_table_page(&pool, &object, 0, 100, &[], None)
                .await
                .unwrap()
                .rows,
            page.rows
        );

        sqlx::query(&format!("UPDATE {table} SET b = 8 WHERE \"key\" = 2"))
            .execute(&pool)
            .await
            .unwrap();
        let external = edit(&page, 1, &[(3, "9")]);

        assert!(matches!(
            save(&pool, &page, &[external]).await,
            Err(TableEditError::Conflict { row_index: 1 })
        ));

        let page = load_table_page(&pool, &object, 0, 100, &[], None)
            .await
            .unwrap();

        sqlx::query(&format!("DELETE FROM {table} WHERE \"key\" = 2"))
            .execute(&pool)
            .await
            .unwrap();

        let deleted = edit(&page, 1, &[(3, "9")]);

        assert!(matches!(
            save(&pool, &page, std::slice::from_ref(&deleted)).await,
            Err(TableEditError::Conflict { row_index: 1 })
        ));

        sqlx::query(&format!("INSERT INTO {table} VALUES (1, 2, 3, 8)"))
            .execute(&pool)
            .await
            .unwrap();

        assert!(matches!(
            save(&pool, &page, &[deleted]).await,
            Err(TableEditError::Conflict { row_index: 1 })
        ));

        sqlx::query(&format!("CREATE FUNCTION {}.suppress_update() RETURNS trigger LANGUAGE plpgsql AS 'BEGIN RETURN NULL; END'", quote_identifier(&schema)))
            .execute(&pool).await.unwrap();
        sqlx::query(&format!("CREATE TRIGGER suppress_update BEFORE UPDATE ON {table} FOR EACH ROW WHEN (OLD.\"key\" = 2) EXECUTE FUNCTION {}.suppress_update()", quote_identifier(&schema)))
            .execute(&pool).await.unwrap();
        let current = load_table_page(&pool, &object, 0, 100, &[], None)
            .await
            .unwrap();

        assert!(matches!(
            save(
                &pool,
                &current,
                &[
                    edit(&current, 0, &[(3, "10")]),
                    edit(&current, 1, &[(3, "11")]),
                ]
            )
            .await,
            Err(TableEditError::Conflict { row_index: 1 })
        ));
        assert_eq!(
            load_table_page(&pool, &object, 0, 100, &[], None)
                .await
                .unwrap()
                .rows,
            current.rows
        );

        let partitioned = DatabaseObject {
            name: "partitioned".to_string(),
            ..object.clone()
        };
        let parent = partitioned.qualified_name();

        sqlx::query(&format!(
            "CREATE TABLE {parent} (id integer PRIMARY KEY, value text) PARTITION BY RANGE (id)"
        ))
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(&format!(
            "CREATE TABLE {}.part1 PARTITION OF {parent} FOR VALUES FROM (0) TO (10)",
            quote_identifier(&schema)
        ))
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(&format!("INSERT INTO {parent} VALUES (1, 'original')"))
            .execute(&pool)
            .await
            .unwrap();
        let partition_page = load_table_page(&pool, &partitioned, 0, 100, &[], None)
            .await
            .unwrap();

        sqlx::query(&format!(
            "ALTER TABLE {parent} DETACH PARTITION {}.part1",
            quote_identifier(&schema)
        ))
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(&format!(
            "CREATE TABLE {}.part2 PARTITION OF {parent} FOR VALUES FROM (0) TO (10)",
            quote_identifier(&schema)
        ))
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(&format!("INSERT INTO {parent} VALUES (1, 'original')"))
            .execute(&pool)
            .await
            .unwrap();

        assert!(matches!(
            save(
                &pool,
                &partition_page,
                &[edit(&partition_page, 0, &[(1, "changed")])]
            )
            .await,
            Err(TableEditError::Conflict { row_index: 0 })
        ));

        sqlx::query(&format!(
            "CREATE VIEW {}.visible AS SELECT * FROM {table}",
            quote_identifier(&schema)
        ))
        .execute(&pool)
        .await
        .unwrap();
        let view = DatabaseObject {
            name: "visible".to_string(),
            kind: DatabaseObjectKind::View,
            ..object.clone()
        };

        assert!(
            load_table_page(&pool, &view, 0, 1, &[], None)
                .await
                .unwrap()
                .row_versions
                .is_empty()
        );

        sqlx::query(&format!("ALTER TABLE {table} ADD COLUMN extra text"))
            .execute(&pool)
            .await
            .unwrap();

        assert!(matches!(
            save(&pool, &page, &[edit(&page, 0, &[(3, "10")])]).await,
            Err(TableEditError::Failed(_))
        ));

        sqlx::query(&format!(
            "DROP SCHEMA {} CASCADE",
            quote_identifier(&schema)
        ))
        .execute(&pool)
        .await
        .unwrap();

        pool.close().await;
    }
}
