use banshee_syntax::SyntaxKind;
use sqlformat::{Dialect, FormatOptions, Indent, QueryParams};

fn tokens(sql: &str) -> impl Iterator<Item = (SyntaxKind, &str)> {
    let mut remaining = sql;

    banshee_lexer::tokenize(sql).into_iter().map(move |token| {
        let (text, rest) = remaining.split_at(usize::from(token.len));
        remaining = rest;
        (token.kind, text)
    })
}

pub(crate) fn selection_has_token_boundaries(
    sql: &str,
    start_char: usize,
    end_char: usize,
) -> bool {
    if sql.len() > u32::MAX as usize {
        return false;
    }

    let mut offset = 0;

    for (kind, text) in tokens(sql) {
        let next = offset + text.chars().count();

        if !matches!(kind, SyntaxKind::WHITESPACE | SyntaxKind::NEWLINE)
            && [start_char, end_char]
                .into_iter()
                .any(|i| offset < i && i < next)
        {
            return false;
        }

        if end_char <= next {
            return true;
        }

        offset = next;
    }

    false
}

fn layout_text(kind: SyntaxKind, text: &str) -> &str {
    use SyntaxKind::*;

    match kind {
        STRING | DOLLAR_STRING | BIT_STRING | HEX_STRING => "'x'",
        BLOCK_COMMENT => "/* x */",
        LINE_COMMENT => "-- x",
        HASH | HASH_ARROW | HASH_ARROW_TEXT | HASH_MINUS | GENERIC_OP => "=",
        _ => text,
    }
}

pub(crate) fn format_sql(sql: &str) -> Result<String, String> {
    use SyntaxKind::{COPY_KW, ERROR, NEWLINE, WHITESPACE};

    if sql.contains('\0') || sql.len() > u32::MAX as usize {
        return Err("Unsupported SQL input".into());
    }

    if sql.trim_ascii().is_empty() {
        return Ok(sql.to_owned());
    }

    let mut layout = String::with_capacity(sql.len());
    let mut original = Vec::new();

    for (kind, text) in tokens(sql) {
        if kind == ERROR {
            return Err("Unrecognized or unfinished SQL token".into());
        }

        layout.push_str(layout_text(kind, text));

        if !matches!(kind, WHITESPACE | NEWLINE) {
            original.push((kind, text));
        }
    }

    if original.iter().any(|&(kind, _)| kind == COPY_KW)
        && original
            .iter()
            .any(|&(_, s)| s.eq_ignore_ascii_case("stdin"))
    {
        return Err("Formatting COPY FROM STDIN data is not supported".into());
    }

    let options = FormatOptions {
        dialect: Dialect::PostgreSql,
        indent: Indent::Spaces(4),
        uppercase: None,
        ..Default::default()
    };

    let formatted = sqlformat::format(&layout, &QueryParams::None, &options);
    let mut expected = original.iter().copied();
    let mut result = String::with_capacity(sql.len());
    let mismatch = "Could not format without changing SQL tokens";

    result.push_str(&layout[..layout.len() - layout.trim_ascii_start().len()]);

    for (kind, text) in tokens(&formatted) {
        if matches!(kind, WHITESPACE | NEWLINE) {
            result.push_str(text);
            continue;
        }

        let (source_kind, source_text) = expected.next().ok_or(mismatch)?;

        if text != layout_text(source_kind, source_text) {
            return Err(mismatch.into());
        }

        result.push_str(source_text);
    }

    result.push_str(&layout[layout.trim_ascii_end().len()..]);

    let actual = tokens(&result).filter(|(kind, _)| !matches!(kind, WHITESPACE | NEWLINE));

    if !actual.eq(original) {
        return Err(mismatch.into());
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_boundaries_follow_postgres_tokens_in_character_offsets() {
        let sql = "select $tag$é 🦊$tag$;  select a->>'key' /* note */ -- end";

        for (piece, allowed) in [
            (" select a", true),
            ("->>", true),
            ("'key'", true),
            ("/* note */ -- end", true),
            ("é 🦊", false),
            ("->", false),
            ("key", false),
            ("note", false),
            ("end", false),
        ] {
            let start = sql[..sql.find(piece).unwrap()].chars().count();
            let end = start + piece.chars().count();
            assert_eq!(
                selection_has_token_boundaries(sql, start, end),
                allowed,
                "{piece}"
            );
        }
    }

    #[test]
    fn formats_a_fragment_without_changing_its_boundaries() {
        let sql = "  wHeRe x=$1 and y=$23\n";

        assert_eq!(
            format_sql(sql).unwrap(),
            "  wHeRe\n    x = $1\n    and y = $23\n"
        );

        assert_eq!(format_sql("\n   \t").unwrap(), "\n   \t");
    }

    #[test]
    fn formats_around_tagged_bodies_not_inside_them() {
        let body = "$my_tag$\nBEGIN\n  RETURN $$a;  -- b$$;\nEND;\n$my_tag$";
        let sql = format!("CREATE FUNCTION f() returns text AS {body} LANGUAGE plpgsql; select 2;");
        let formatted = format_sql(&sql).unwrap();

        assert!(formatted.contains(body));
        assert!(formatted.ends_with("select\n    2;"));
        assert_eq!(format_sql(&formatted).unwrap(), formatted);
    }

    #[test]
    fn formats_postgres_operators_without_interpolation() {
        let sql = r#"SeLeCt doc->>'name',doc#>>'{a,b}',doc ?| array['a','b'] from docs where doc @> '{"n":1}'::jsonb and id=$23;"#;
        let formatted = format_sql(sql).unwrap();

        assert!(formatted.starts_with("SeLeCt\n    doc ->> 'name',\n    doc #>> '{a,b}',"));
        assert!(formatted.contains("doc ?|"));
        assert!(formatted.contains("doc @> '{\"n\":1}'::jsonb"));
        assert!(formatted.ends_with("id = $23;"));
    }

    #[test]
    fn preserves_literal_and_identifier_spelling() {
        let sql = r#"select 'o''hare  -- ;',E'a\'b',"A ""b""",$1::text;"#;

        assert_eq!(
            format_sql(sql).unwrap(),
            "select\n    'o''hare  -- ;',\n    E'a\\'b',\n    \"A \"\"b\"\"\",\n    $1::text;"
        );
    }

    #[test]
    fn retains_significant_newlines_and_comments() {
        let sql =
            "select 'a'\n\n'b'; -- c\n\n/* outer /* nested */ end */ select 'x' -- note\n'y';";

        let formatted = format_sql(sql).unwrap();

        assert!(formatted.contains("'a'\n\n'b'"));
        assert!(formatted.contains("-- c\n"));
        assert!(formatted.contains("/* outer /* nested */ end */"));
        assert!(formatted.contains("'x' -- note\n    'y'"));
        assert_eq!(format_sql("-- end  \r\n").unwrap(), "-- end  \r\n");
    }

    #[test]
    fn refuses_input_that_cannot_be_formatted_as_sql_tokens() {
        for sql in [
            "select $tag$unfinished",
            "select /*",
            "COPY t FROM STDIN;\na  b",
            "a\0b",
        ] {
            assert!(format_sql(sql).is_err());
        }
    }
}
