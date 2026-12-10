use super::{LABEL_LENGTH, PAGE_SIZE, resolve, search, validate_choice};
use crate::db::browser::{export_table_page, load_table_page};
use crate::db::structure::load_table_structure;
use crate::models::database_object::{DatabaseObject, DatabaseObjectKind, quote_identifier};
use sqlx::postgres::PgPoolOptions;

#[tokio::test]
#[ignore = "requires DATABASE_URL pointing to a disposable PostgreSQL database with citext available"]
async fn composite_choices_and_source_keys_round_trip() -> Result<(), sqlx::Error> {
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
        INSERT INTO {target} (tenant, "Mixed Key", caption) SELECT i, 'code', 'ordinary' FROM generate_series(1, {PAGE_SIZE}) i;
        INSERT INTO {target} (tenant, "Mixed Key", caption) VALUES
            (1, repeat('Z', 1600), repeat('x', 120) || repeat(chr(9731), 904) || 'Needle!%_\'), (0, NULL, 'ignore'), (NULL, 'missing', 'ignore');
        INSERT INTO {source} VALUES (repeat('z', 1600), 1, true, '\x00ff', 'infinity'), (NULL, 2, false, '\x00ff', DATE '2024-12-03');
    "#)).execute(&pool).await?;

    let payload = "<example>&".repeat(500);
    let document = format!("{{\n  \"data\" : \"{payload}\"\n}}");

    sqlx::query(&format!(
        "UPDATE {target} SET document = $1::json, settings = $1::jsonb WHERE caption LIKE 'xxx%'"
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

    let (first, more) = search(&pool, fk, "", 0).await?;
    let (last, end) = search(&pool, fk, "", PAGE_SIZE).await?;

    assert_eq!(first.len(), PAGE_SIZE as usize);
    assert!(more && !end);
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].keys, [PAGE_SIZE.to_string(), "code".into()]);
    assert!(!first.contains(&last[0]));

    let (matched, more) = search(&pool, fk, r"needLE!%_\", 0).await?;

    assert!(!more);
    assert_eq!(matched.len(), 1);
    assert_eq!(matched[0].keys, ["1".into(), "Z".repeat(1600)]);
    assert!(
        matched[0]
            .details
            .contains(&("caption".into(), "x".repeat(LABEL_LENGTH)))
    );
    for literal in ["zzz", "%", "_", "!", r"\"] {
        assert_eq!(search(&pool, fk, literal, 0).await?.0, matched);
    }

    assert!(search(&pool, fk, "Needle!%X", 0).await?.0.is_empty());
    assert!(search(&pool, fk, "ignore", 0).await?.0.is_empty());

    let row = &page.rows[0];
    let keys = [row[1].value.clone(), row[0].value.clone()];
    let detail = resolve(&pool, fk, &keys).await?.unwrap();

    assert_eq!(keys[1], "z".repeat(1600));
    assert!(validate_choice(&pool, fk, &keys).await?);
    assert_eq!(detail[1], ("Mixed Key".into(), Some("Z".repeat(1600))));
    let caption = format!("{}{}Needle!%_\\", "x".repeat(120), "☃".repeat(904));
    assert_eq!(detail[3], ("caption".into(), Some(caption)));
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
    assert_eq!(
        search(&pool, typed, "infinity", 0).await?.0[0].keys,
        ["t", r"\x00ff", "infinity"]
    );
    assert!(resolve(&pool, typed, &keys).await?.is_some());

    let keys = page.rows[1][2..]
        .iter()
        .map(|c| c.value.clone())
        .collect::<Vec<_>>();

    assert_eq!(keys, ["false", r"\x00ff", "2024-12-03"]);
    assert_eq!(
        search(&pool, typed, "2024-12-03", 0).await?.0[0].keys,
        ["f", r"\x00ff", "2024-12-03"]
    );

    sqlx::query("SET DateStyle TO 'SQL, MDY'")
        .execute(&pool)
        .await?;

    assert!(resolve(&pool, typed, &keys).await?.is_some());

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
    let (choices, more) = search(&pool, fk, "", 0).await?;

    assert_eq!(choices.len(), 1);
    assert!(!more);
    assert_eq!(choices[0].details, [("label".into(), "visible".into())]);
    assert!(search(&pool, fk, "secret", 0).await?.0.is_empty());
    assert_eq!(
        resolve(&pool, fk, &choices[0].keys).await?.unwrap().len(),
        2
    );
    assert!(resolve(&pool, fk, &["2".into()]).await?.is_none());
    assert!(validate_choice(&pool, fk, &choices[0].keys).await?);
    assert!(!validate_choice(&pool, fk, &["2".into()]).await?);

    let export = export_table_page(&pool, &object, &[], None, Default::default()).await?;

    assert!(export.foreign_keys.is_empty());
    assert_eq!(export.rows[0][0].value, "1");

    sqlx::raw_sql(&format!(
        "RESET ROLE; REVOKE SELECT (k) ON {schema}.parent FROM {role}; SET ROLE {role}"
    ))
    .execute(&pool)
    .await?;

    let error = search(&pool, fk, "", 0).await.unwrap_err();
    let lookup_error = resolve(&pool, fk, &["1".into()]).await.unwrap_err();

    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("42501")
    );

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
#[ignore = "requires DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn choice_must_survive_child_type_conversion() -> Result<(), sqlx::Error> {
    let url = std::env::var("DATABASE_URL").unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await?;
    let schema = format!("choice \" {}", uuid::Uuid::new_v4().simple());
    let namespace = quote_identifier(&schema);

    sqlx::raw_sql(&format!(r#"
        CREATE SCHEMA {namespace};
        CREATE DOMAIN {namespace}."positive amount" AS numeric(5,1) CHECK (VALUE > 0);
        CREATE TABLE {namespace}.parent (code text, amount numeric, PRIMARY KEY (code, amount));
        CREATE TABLE {namespace}.child (amount {namespace}."positive amount", code varchar(3),
            FOREIGN KEY (code, amount) REFERENCES {namespace}.parent (code, amount));
        INSERT INTO {namespace}.parent VALUES ('ABC', 1.2), ('ABCD', 1.2), ('ABC', 1.24), ('ABC', -1);
        SET default_transaction_read_only = on;
    "#)).execute(&pool).await?;

    let object = DatabaseObject {
        schema,
        name: "child".into(),
        kind: DatabaseObjectKind::Table,
    };

    let page = load_table_page(&pool, &object, 0, 1, &[], None).await?;
    let fk = &page.foreign_keys[0];

    assert!(validate_choice(&pool, fk, &["ABC".into(), "1.20".into()]).await?);
    assert!(!validate_choice(&pool, fk, &["ABCD".into(), "1.2".into()]).await?);
    assert!(!validate_choice(&pool, fk, &["ABC".into(), "1.24".into()]).await?);
    assert!(!validate_choice(&pool, fk, &["XYZ".into(), "1.2".into()]).await?);

    let error = validate_choice(&pool, fk, &["ABC".into(), "-1".into()])
        .await
        .unwrap_err();

    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );

    sqlx::query("RESET default_transaction_read_only")
        .execute(&pool)
        .await?;

    sqlx::query(&format!("DROP SCHEMA {namespace} CASCADE"))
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
