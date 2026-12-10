use super::resolve;
use crate::db::browser::{export_table_page, load_table_page};
use crate::db::structure::load_table_structure;
use crate::models::database_object::{DatabaseObject, DatabaseObjectKind, quote_identifier};
use sqlx::postgres::PgPoolOptions;

#[tokio::test]
#[ignore = "requires DATABASE_URL pointing to a disposable PostgreSQL database with citext available"]
async fn composite_source_keys_resolve_full_values() -> Result<(), sqlx::Error> {
    let url = std::env::var("DATABASE_URL").unwrap();

    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await?;

    let suffix = uuid::Uuid::new_v4().simple();
    let schema = quote_identifier(&format!("target \" {suffix}"));

    let object = DatabaseObject {
        schema: format!("source {suffix}"),
        name: "source rows".into(),
        kind: DatabaseObjectKind::Table,
    };

    let source_schema = quote_identifier(&object.schema);
    let source = object.qualified_name();
    let target = format!("{schema}.\"directory\"");

    sqlx::raw_sql(&format!(r#"
        CREATE SCHEMA {source_schema};
        CREATE SCHEMA {schema};
        CREATE EXTENSION citext WITH SCHEMA {schema};
        CREATE TABLE {target} (
            id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
            "Mixed Key" {schema}.citext, tenant integer, caption text, note text,
            document json, settings jsonb, missing jsonb,
            UNIQUE (tenant, "Mixed Key")
        );
        CREATE TABLE {source} (code {schema}.citext, tenant smallint, active boolean, payload bytea, day date,
            CONSTRAINT directory FOREIGN KEY (tenant, code) REFERENCES {target} (tenant, "Mixed Key"));
        CREATE TABLE {schema}.typed (active boolean, payload bytea, day date, PRIMARY KEY (active, payload, day));
        ALTER TABLE {source} ADD CONSTRAINT typed FOREIGN KEY (active, payload, day) REFERENCES {schema}.typed;
        SET DateStyle TO 'SQL, DMY';
        INSERT INTO {schema}.typed VALUES (true, '\x00ff', 'infinity'), (false, '\x00ff', DATE '2024-12-03');
        INSERT INTO {target} (tenant, "Mixed Key", caption) VALUES
            (1, 'code', 'ordinary'), (2, 'code', 'ordinary'), (1, repeat('Z', 1600), repeat(chr(9731), 1024));
        INSERT INTO {source} VALUES (repeat('z', 1600), 1, true, '\x00ff', 'infinity'), (NULL, 2, false, '\x00ff', DATE '2024-12-03');
    "#)).execute(&pool).await?;

    let payload = "<example>&".repeat(500);
    let document = format!("{{\n  \"data\" : \"{payload}\"\n}}");

    sqlx::query(&format!(
        "UPDATE {target} SET document = $1::json, settings = $1::jsonb WHERE id = 3"
    ))
    .bind(&document)
    .execute(&pool)
    .await?;

    let page = load_table_page(&pool, &object, 0, 10, &[], None).await?;

    assert_eq!(page.foreign_keys.len(), 2);
    assert!(page.rows[1][0].is_null);

    let fk = &page.foreign_keys[0];

    assert_eq!(fk.columns, ["tenant", "code"]);
    assert_eq!(fk.referenced_columns, ["tenant", "Mixed Key"]);

    let row = &page.rows[0];
    let keys = [row[1].value.clone(), row[0].value.clone()];
    let detail = resolve(&pool, fk, &keys).await?.unwrap();

    assert_eq!(keys[1], "z".repeat(1600));
    assert_eq!(detail[1], ("Mixed Key".into(), Some("Z".repeat(1600))));
    assert_eq!(detail[3], ("caption".into(), Some("\u{2603}".repeat(1024))));
    assert_eq!(detail[4], ("note".into(), None));
    assert_eq!(detail[5], ("document".into(), Some(document)));

    assert_eq!(
        detail[6],
        (
            "settings".into(),
            Some(format!("{{\"data\": \"{payload}\"}}"))
        )
    );

    assert_eq!(detail[7], ("missing".into(), None));

    assert!(
        resolve(&pool, fk, &["2".into(), keys[1].clone()])
            .await?
            .is_none()
    );

    assert!(resolve(&pool, fk, &[]).await.is_err());

    let typed = &page.foreign_keys[1];
    let keys = row[2..].iter().map(|c| c.value.clone()).collect::<Vec<_>>();

    assert_eq!(keys, ["true", r"\x00ff", "infinity"]);
    assert!(resolve(&pool, typed, &keys).await?.is_some());

    let keys = page.rows[1][2..]
        .iter()
        .map(|c| c.value.clone())
        .collect::<Vec<_>>();

    assert_eq!(keys, ["false", r"\x00ff", "2024-12-03"]);

    sqlx::query("SET DateStyle TO 'SQL, MDY'")
        .execute(&pool)
        .await?;

    let detail = resolve(&pool, typed, &keys).await?.unwrap();

    assert_eq!(detail[2], ("day".into(), Some("2024-12-03".into())));

    sqlx::raw_sql(&format!("DROP SCHEMA {source_schema}, {schema} CASCADE"))
        .execute(&pool)
        .await?;

    Ok(())
}

#[tokio::test]
#[ignore = "requires DATABASE_URL pointing to a disposable PostgreSQL database with CREATEROLE"]
async fn references_respect_rls_and_column_grants() -> Result<(), sqlx::Error> {
    let url = std::env::var("DATABASE_URL").unwrap();

    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await?;

    let suffix = uuid::Uuid::new_v4().simple();
    let schema = format!("refs_{suffix}");
    let role = format!("reader_{suffix}");

    sqlx::raw_sql(&format!(
        "
        CREATE SCHEMA {schema};
        CREATE ROLE {role};
        CREATE TABLE {schema}.parent (k int PRIMARY KEY, label text, hidden text);
        CREATE TABLE {schema}.child (k int REFERENCES {schema}.parent);
        INSERT INTO {schema}.parent VALUES (1, 'visible', 'secret'), (2, 'invisible', 'secret');
        INSERT INTO {schema}.child VALUES (1);
        ALTER TABLE {schema}.parent ENABLE ROW LEVEL SECURITY;
        CREATE POLICY visibility ON {schema}.parent USING (k = 1);
        GRANT USAGE ON SCHEMA {schema} TO {role};
        GRANT SELECT (k, label) ON {schema}.parent TO {role};
        GRANT SELECT ON {schema}.child TO {role};
        SET ROLE {role};
    "
    ))
    .execute(&pool)
    .await?;

    let object = DatabaseObject {
        schema: schema.clone(),
        name: "child".into(),
        kind: DatabaseObjectKind::Table,
    };

    let page = load_table_page(&pool, &object, 0, 1, &[], None).await?;
    let fk = &page.foreign_keys[0];
    let keys = [page.rows[0][0].value.clone()];

    assert_eq!(
        resolve(&pool, fk, &keys).await?.unwrap(),
        [
            ("k".into(), Some("1".into())),
            ("label".into(), Some("visible".into()))
        ]
    );

    assert!(resolve(&pool, fk, &["2".into()]).await?.is_none());

    let export = export_table_page(&pool, &object, &[], None, Default::default()).await?;

    assert!(export.foreign_keys.is_empty());
    assert_eq!(export.rows[0][0].value, "1");

    sqlx::raw_sql(&format!(
        "RESET ROLE; REVOKE SELECT (k) ON {schema}.parent FROM {role}; SET ROLE {role}"
    ))
    .execute(&pool)
    .await?;

    let lookup_error = resolve(&pool, fk, &keys).await.unwrap_err();

    assert_eq!(
        lookup_error.as_database_error().unwrap().code().as_deref(),
        Some("42501")
    );

    sqlx::raw_sql(&format!(
        "RESET ROLE; DROP SCHEMA {schema} CASCADE; DROP ROLE {role}"
    ))
    .execute(&pool)
    .await?;

    Ok(())
}

#[tokio::test]
#[ignore = "requires DATABASE_URL pointing to a disposable PostgreSQL 18 database"]
async fn temporal_foreign_keys_are_structural_only() -> Result<(), sqlx::Error> {
    let pool = sqlx::PgPool::connect(&std::env::var("DATABASE_URL").unwrap()).await?;
    let schema = format!("temporal_{}", uuid::Uuid::new_v4().simple());

    sqlx::raw_sql(&format!("
        CREATE SCHEMA {schema};
        CREATE TABLE {schema}.parent (area int4range, span daterange, PRIMARY KEY (area, span WITHOUT OVERLAPS));
        CREATE TABLE {schema}.child (area int4range, span daterange,
            CONSTRAINT coverage FOREIGN KEY (area, PERIOD span) REFERENCES {schema}.parent (area, PERIOD span));
    ")).execute(&pool).await?;

    let object = DatabaseObject {
        schema: schema.clone(),
        name: "child".into(),
        kind: DatabaseObjectKind::Table,
    };

    let structure = load_table_structure(&pool, &object).await?;
    let page = load_table_page(&pool, &object, 0, 1, &[], None).await?;

    assert_eq!(structure.foreign_keys.len(), 1);
    assert_eq!(structure.foreign_keys[0].name, "coverage");
    assert!(page.foreign_keys.is_empty());

    sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
        .execute(&pool)
        .await?;

    Ok(())
}
