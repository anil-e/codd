use super::editing::TableRowDeleteError;
use super::{delete_table_row, load_table_page};
use crate::models::database_object::{DatabaseObject, DatabaseObjectKind};
use crate::models::table_browser::TablePage;
use sqlx::{Connection, PgConnection, PgPool};

async fn delete_displayed_row(
    pool: &PgPool,
    page: &TablePage,
    index: usize,
) -> Result<(), TableRowDeleteError> {
    delete_table_row(
        pool,
        &page.object,
        &page.columns,
        &page.rows[index],
        &page.row_versions[index],
    )
    .await
}

#[tokio::test]
#[ignore = "requires DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn delete_requires_the_displayed_row_version() -> Result<(), sqlx::Error> {
    let url = std::env::var("DATABASE_URL").unwrap();
    let pool = PgPool::connect(&url).await?;
    let mut other = PgConnection::connect(&url).await?;

    let object = DatabaseObject {
        schema: "public".into(),
        name: format!("delete_{}", uuid::Uuid::new_v4().simple()),
        kind: DatabaseObjectKind::Table,
    };

    let table = object.qualified_name();

    sqlx::raw_sql(&format!(
        "CREATE TABLE {table} (id int PRIMARY KEY, note text);
         INSERT INTO {table} VALUES (1, 'original')"
    ))
    .execute(&pool)
    .await?;

    let original = load_table_page(&pool, &object, 0, 10, &[], None).await?;

    sqlx::query(&format!("UPDATE {table} SET note = 'changed' WHERE id = 1"))
        .execute(&mut other)
        .await?;

    assert!(matches!(
        delete_displayed_row(&pool, &original, 0).await,
        Err(TableRowDeleteError::Conflict)
    ));

    let current = load_table_page(&pool, &object, 0, 10, &[], None).await?;
    assert_eq!(current.rows[0][1].value, "changed");
    delete_displayed_row(&pool, &current, 0).await.unwrap();

    let count: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
        .fetch_one(&mut other)
        .await?;

    assert_eq!(count, 0);

    assert!(matches!(
        delete_displayed_row(&pool, &current, 0).await,
        Err(TableRowDeleteError::Conflict)
    ));

    sqlx::query(&format!("INSERT INTO {table} VALUES (1, 'changed')"))
        .execute(&mut other)
        .await?;

    assert!(matches!(
        delete_displayed_row(&pool, &current, 0).await,
        Err(TableRowDeleteError::Conflict)
    ));

    let replacement = load_table_page(&pool, &object, 0, 10, &[], None).await?;
    assert_eq!(replacement.rows, current.rows);

    sqlx::query(&format!("DROP TABLE {table}"))
        .execute(&pool)
        .await?;

    Ok(())
}

#[tokio::test]
#[ignore = "requires DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn delete_preserves_the_inherited_composite_key_sibling() -> Result<(), sqlx::Error> {
    let pool = PgPool::connect(&std::env::var("DATABASE_URL").unwrap()).await?;
    let schema = format!("delete_{}", uuid::Uuid::new_v4().simple());

    let object = DatabaseObject {
        schema: schema.clone(),
        name: "parent".into(),
        kind: DatabaseObjectKind::Table,
    };

    sqlx::raw_sql(&format!(
        "CREATE SCHEMA {schema};
         CREATE TABLE {schema}.parent (tenant int, id int, note text, PRIMARY KEY (tenant, id));
         CREATE TABLE {schema}.child () INHERITS ({schema}.parent);
         INSERT INTO {schema}.parent VALUES (1, 2, 'parent');
         INSERT INTO {schema}.child VALUES (1, 2, 'child')"
    ))
    .execute(&pool)
    .await?;

    let page = load_table_page(&pool, &object, 0, 10, &[], None).await?;

    let child = page
        .rows
        .iter()
        .position(|row| row[2].value == "child")
        .unwrap();

    delete_displayed_row(&pool, &page, child).await.unwrap();

    let remaining = load_table_page(&pool, &object, 0, 10, &[], None).await?;
    assert_eq!(remaining.rows.len(), 1);
    assert_eq!(remaining.rows[0][2].value, "parent");

    sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
        .execute(&pool)
        .await?;

    Ok(())
}
