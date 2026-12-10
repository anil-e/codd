use sqlx::{PgConnection, PgPool, Row};

use super::page_sql::{iso_date_output, postgres_output};
use crate::models::database_object::quote_identifier;
use crate::models::table_structure::TableForeignKey;

#[cfg(test)]
mod tests;

pub const PAGE_SIZE: u32 = 50;
const LABEL_COLUMNS: usize = 3;
const LABEL_LENGTH: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceChoice {
    pub keys: Vec<String>,
    pub details: Vec<(String, String)>,
}

#[derive(sqlx::FromRow)]
struct Column {
    name: String,
    is_string: bool,
    builtin_type: Option<String>,
    partitioned: bool,
    position: Option<i32>,
    predicate: Option<String>,
}

struct Target {
    table: String,
    columns: Vec<Column>,
}

impl Target {
    async fn load(
        connection: &mut PgConnection,
        fk: &TableForeignKey,
        for_choice: bool,
    ) -> Result<Self, sqlx::Error> {
        let columns = sqlx::query_as::<_, Column>(
            r"
            SELECT a.attname AS name, t.typcategory = 'S' AS is_string,
                   CASE WHEN t.typnamespace = 'pg_catalog'::pg_catalog.regnamespace THEN t.typname END AS builtin_type,
                   c.relkind = 'p' AS partitioned, k.pos::int4 AS position, cmp.predicate
            FROM pg_catalog.pg_constraint con
            JOIN pg_catalog.pg_class c ON c.oid = con.confrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid
            JOIN pg_catalog.pg_type t ON t.oid = a.atttypid
            LEFT JOIN LATERAL pg_catalog.unnest(con.confkey) WITH ORDINALITY AS k(num, pos) ON k.num = a.attnum
            LEFT JOIN pg_catalog.pg_attribute s ON s.attrelid = con.conrelid AND s.attnum = con.conkey[k.pos]
            LEFT JOIN LATERAL (
                SELECT pg_catalog.string_agg(pg_catalog.format(
                    'r.%I%s OPERATOR(%I.%s) ($%s::%s)%s', a.attname,
                    CASE WHEN lt.typtype = 'p' THEN '' ELSE '::' || pg_catalog.format_type(lt.oid, -1) END,
                    ons.nspname, op.oprname, k.pos, arg.input_type,
                    CASE WHEN rt.typtype = 'p' THEN '' ELSE '::' || pg_catalog.format_type(rt.oid, -1) END
                ), ' AND ') AS predicate
                FROM (VALUES
                    (con.conpfeqop[k.pos], pg_catalog.format_type(s.atttypid, CASE WHEN $4 THEN s.atttypmod ELSE -1 END)),
                    (CASE WHEN $4 THEN con.conppeqop[k.pos] END, pg_catalog.format_type(a.atttypid, -1))
                ) AS arg(operator_oid, input_type)
                JOIN pg_catalog.pg_operator op ON op.oid = arg.operator_oid
                JOIN pg_catalog.pg_namespace ons ON ons.oid = op.oprnamespace
                JOIN pg_catalog.pg_type lt ON lt.oid = op.oprleft
                JOIN pg_catalog.pg_type rt ON rt.oid = op.oprright
            ) cmp ON k.pos IS NOT NULL
            WHERE con.oid = $1::oid AND con.contype = 'f' AND n.nspname = $2 AND c.relname = $3
              AND NOT COALESCE((pg_catalog.to_jsonb(con)->>'conperiod')::boolean, false)
              AND a.attnum > 0 AND NOT a.attisdropped
              AND (k.pos IS NOT NULL OR pg_catalog.has_column_privilege(c.oid, a.attnum, 'SELECT'))
            ORDER BY a.attnum
            ",
        )
        .bind(fk.constraint_oid)
        .bind(&fk.referenced_schema)
        .bind(&fk.referenced_table)
        .bind(for_choice)
        .fetch_all(connection)
        .await?;

        let stale =
            || sqlx::Error::Protocol("Expected a current, single-record foreign key".into());
        let first = columns.first().ok_or_else(stale)?;
        let scope = if first.partitioned { "" } else { "ONLY " };

        let table = format!(
            "{scope}{}.{} AS r",
            quote_identifier(&fk.referenced_schema),
            quote_identifier(&fk.referenced_table)
        );

        let mut key_count = 0;

        for column in &columns {
            if let Some(position) = column.position {
                if fk.referenced_columns.get((position - 1) as usize) != Some(&column.name) {
                    return Err(stale());
                }

                key_count += 1;
            }
        }

        if key_count == 0 || key_count != fk.referenced_columns.len() {
            return Err(stale());
        }

        Ok(Self { table, columns })
    }

    fn key_predicate(&self) -> String {
        self.columns
            .iter()
            .filter_map(|c| c.predicate.as_deref())
            .collect::<Vec<_>>()
            .join(" AND ")
    }
}

pub async fn search(
    pool: &PgPool,
    fk: &TableForeignKey,
    term: &str,
    offset: u32,
) -> Result<(Vec<ReferenceChoice>, bool), sqlx::Error> {
    let mut connection = pool.acquire().await?;
    let target = Target::load(&mut connection, fk, false).await?;

    let mut key_columns = target
        .columns
        .iter()
        .filter(|c| c.position.is_some())
        .collect::<Vec<_>>();

    key_columns.sort_by_key(|c| c.position);

    let keys = key_columns
        .iter()
        .map(|c| format!("r.{}", quote_identifier(&c.name)))
        .collect::<Vec<_>>();

    let mut context = target
        .columns
        .iter()
        .filter(|c| c.predicate.is_none())
        .collect::<Vec<_>>();

    context.sort_by_key(|c| !c.is_string);
    context.truncate(LABEL_COLUMNS);

    let labels = context
        .iter()
        .map(|c| postgres_output(&format!("r.{}", quote_identifier(&c.name))))
        .collect::<Vec<_>>();

    let outputs = keys
        .iter()
        .zip(key_columns)
        .map(|(k, column)| match column.builtin_type.as_deref() {
            Some("date") => iso_date_output(k),
            _ => format!("pg_catalog.format('%s', {k})"),
        })
        .collect::<Vec<_>>();

    let projection = outputs
        .iter()
        .cloned()
        .chain(
            labels
                .iter()
                .map(|s| format!("pg_catalog.left({s}, {LABEL_LENGTH})")),
        )
        .collect::<Vec<_>>()
        .join(", ");

    let complete = keys
        .iter()
        .map(|k| format!("{k} IS DISTINCT FROM NULL"))
        .collect::<Vec<_>>()
        .join(" AND ");

    let mut sql = format!("SELECT {projection} FROM {} WHERE {complete}", target.table);

    if !term.is_empty() {
        let matches = outputs
            .iter()
            .chain(&labels)
            .map(|s| format!(r#"{s} COLLATE pg_catalog."C" ILIKE $3 ESCAPE '!'"#))
            .collect::<Vec<_>>()
            .join(" OR ");

        sql.push_str(&format!(" AND ({matches})"));
    }

    let tie_break = outputs
        .iter()
        .map(|s| format!(r#"{s} COLLATE pg_catalog."C""#))
        .collect::<Vec<_>>()
        .join(", ");

    sql.push_str(&format!(
        " ORDER BY {}, {tie_break} LIMIT $1 OFFSET $2",
        keys.join(", ")
    ));

    let mut query = sqlx::query(&sql)
        .bind(i64::from(PAGE_SIZE + 1))
        .bind(i64::from(offset));

    if !term.is_empty() {
        let literal = term
            .replace('!', "!!")
            .replace('%', "!%")
            .replace('_', "!_");

        query = query.bind(format!("%{literal}%"));
    }

    let rows = query.fetch_all(&mut *connection).await?;
    let more = rows.len() > PAGE_SIZE as usize;
    let mut choices = Vec::new();

    for row in rows.into_iter().take(PAGE_SIZE as usize) {
        let values = (0..keys.len())
            .map(|i| row.try_get(i))
            .collect::<Result<_, _>>()?;

        let mut details = Vec::new();

        for (i, column) in context.iter().enumerate() {
            if let Some(value) = row.try_get(keys.len() + i)? {
                details.push((column.name.clone(), value));
            }
        }

        choices.push(ReferenceChoice {
            keys: values,
            details,
        });
    }

    Ok((choices, more))
}

pub async fn resolve(
    pool: &PgPool,
    fk: &TableForeignKey,
    keys: &[String],
) -> Result<Option<Vec<(String, Option<String>)>>, sqlx::Error> {
    if keys.len() != fk.referenced_columns.len() {
        return Err(sqlx::Error::Protocol("Foreign key arity mismatch".into()));
    }

    let mut connection = pool.acquire().await?;
    let target = Target::load(&mut connection, fk, false).await?;

    let projection = target
        .columns
        .iter()
        .map(|c| {
            let name = format!("r.{}", quote_identifier(&c.name));

            match c.builtin_type.as_deref() {
                Some("date") => iso_date_output(&name),
                _ => postgres_output(&name),
            }
        })
        .collect::<Vec<_>>()
        .join(", ");

    let predicate = target.key_predicate();

    let sql = format!(
        "SELECT {projection} FROM {} WHERE {predicate} LIMIT 1",
        target.table
    );

    let mut query = sqlx::query(&sql);

    for key in keys {
        query = query.bind(key);
    }

    query
        .fetch_optional(&mut *connection)
        .await?
        .map(|row| {
            target
                .columns
                .into_iter()
                .enumerate()
                .map(|(i, c)| Ok((c.name, row.try_get(i)?)))
                .collect()
        })
        .transpose()
}

pub async fn validate_choice(
    pool: &PgPool,
    fk: &TableForeignKey,
    keys: &[String],
) -> Result<bool, sqlx::Error> {
    if keys.len() != fk.referenced_columns.len() {
        return Err(sqlx::Error::Protocol("Foreign key arity mismatch".into()));
    }

    let mut transaction = pool.begin_with("BEGIN READ ONLY").await?;
    let target = Target::load(&mut transaction, fk, true).await?;

    let sql = format!(
        "SELECT EXISTS (SELECT 1 FROM {} WHERE {})",
        target.table,
        target.key_predicate()
    );

    let mut query = sqlx::query_scalar(&sql);

    for key in keys {
        query = query.bind(key);
    }

    let valid = query.fetch_one(&mut *transaction).await?;

    transaction.commit().await?;

    Ok(valid)
}
