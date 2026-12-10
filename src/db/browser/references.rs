use sqlx::{PgConnection, PgPool, Row};

use super::page_sql::{iso_date_output, postgres_output};
use crate::models::database_object::quote_identifier;
use crate::models::table_structure::TableForeignKey;

#[cfg(test)]
mod tests;

#[derive(sqlx::FromRow)]
struct Column {
    name: String,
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
    ) -> Result<Self, sqlx::Error> {
        let columns = sqlx::query_as::<_, Column>(
            r"
            SELECT a.attname AS name,
                   CASE WHEN t.typnamespace = 'pg_catalog'::pg_catalog.regnamespace THEN t.typname END AS builtin_type,
                   c.relkind = 'p' AS partitioned, k.pos::int4 AS position,
                   CASE WHEN op.oid IS NOT NULL THEN pg_catalog.format(
                       'r.%I%s OPERATOR(%I.%s) ($%s::%s)%s', a.attname,
                       CASE WHEN lt.typtype = 'p' THEN '' ELSE '::' || pg_catalog.format_type(lt.oid, -1) END,
                       ons.nspname, op.oprname, k.pos, pg_catalog.format_type(s.atttypid, -1),
                       CASE WHEN rt.typtype = 'p' THEN '' ELSE '::' || pg_catalog.format_type(rt.oid, -1) END
                   ) END AS predicate
            FROM pg_catalog.pg_constraint con
            JOIN pg_catalog.pg_class c ON c.oid = con.confrelid
            JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
            JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid
            JOIN pg_catalog.pg_type t ON t.oid = a.atttypid
            LEFT JOIN LATERAL pg_catalog.unnest(con.confkey) WITH ORDINALITY AS k(num, pos) ON k.num = a.attnum
            LEFT JOIN pg_catalog.pg_attribute s ON s.attrelid = con.conrelid AND s.attnum = con.conkey[k.pos]
            LEFT JOIN pg_catalog.pg_operator op ON op.oid = con.conpfeqop[k.pos]
            LEFT JOIN pg_catalog.pg_namespace ons ON ons.oid = op.oprnamespace
            LEFT JOIN pg_catalog.pg_type lt ON lt.oid = op.oprleft
            LEFT JOIN pg_catalog.pg_type rt ON rt.oid = op.oprright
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
                if column.predicate.is_none()
                    || fk.referenced_columns.get((position - 1) as usize) != Some(&column.name)
                {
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
    let target = Target::load(&mut connection, fk).await?;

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

    let predicate = target
        .columns
        .iter()
        .filter_map(|c| c.predicate.as_deref())
        .collect::<Vec<_>>()
        .join(" AND ");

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
