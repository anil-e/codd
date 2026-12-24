use serde_json::value::RawValue;
use std::borrow::Cow;
use std::ops::Range;

use super::database_object::quote_identifier;

fn tokens(mut rest: &str) -> impl Iterator<Item = (&str, Range<i32>)> {
    let mut offset = 0;

    std::iter::from_fn(move || {
        let trimmed = rest.trim_start();
        let start = offset + (rest.len() - trimmed.len()) as i32;
        rest = trimmed;

        let length = match rest.as_bytes().first()? {
            b'{' | b'}' | b'[' | b']' | b',' | b':' => 1,
            b'"' => {
                let mut escaped = false;

                rest.as_bytes()[1..].iter().position(|&byte| {
                    let end = byte == b'"' && !escaped;
                    escaped = byte == b'\\' && !escaped;
                    end
                })? + 2
            }
            _ => rest
                .find([',', '}', ']', ' ', '\n', '\r', '\t'])
                .unwrap_or(rest.len()),
        };

        let (token, tail) = rest.split_at(length);
        rest = tail;
        offset = start + token.chars().count() as i32;

        Some((token, start..offset))
    })
}

pub fn pretty(text: &str) -> Cow<'_, str> {
    match serde_json::from_str::<&RawValue>(text) {
        Ok(value) => Cow::Owned(format_json(value, true)),
        Err(_) => Cow::Borrowed(text),
    }
}

pub fn format_json(value: &RawValue, pretty: bool) -> String {
    let mut output = String::with_capacity(value.get().len());
    let mut depth = 0usize;
    let mut previous = "";

    for (token, _) in tokens(value.get()) {
        let closing = matches!(token, "]" | "}");
        let after_open = matches!(previous, "[" | "{");

        if closing {
            depth -= 1;
        }

        if pretty {
            if closing != after_open || previous == "," {
                output.push('\n');
                output.extend(std::iter::repeat_n(' ', 2 * depth.min(32)));
            } else if previous == ":" {
                output.push(' ');
            }
        }

        if matches!(token, "[" | "{") {
            depth += 1;
        }

        output.push_str(token);
        previous = token;
    }

    output
}

pub struct Node {
    pub key: String,
    pub value: String,
    pub children: Vec<usize>,
    parent: Option<usize>,
    range: Range<i32>,
}

impl Node {
    pub fn selection(&self) -> Range<i32> {
        if self.value.starts_with('"') {
            self.range.start + 1..self.range.end - 1
        } else {
            self.range.clone()
        }
    }
}

pub fn tree(text: &str) -> serde_json::Result<Vec<Node>> {
    serde_json::from_str::<&RawValue>(text)?;

    let mut tokens = tokens(text).peekable();
    let mut nodes: Vec<Node> = Vec::new();
    let mut parents = Vec::<usize>::new();

    while let Some((mut token, mut range)) = tokens.next() {
        match token {
            "," => continue,
            "}" | "]" => {
                let index = parents.pop().expect("validated container");
                nodes[index].range.end = range.end;
                continue;
            }
            _ => {}
        }

        let index = nodes.len();
        let parent = parents.last().copied();

        let key = if let Some(parent) = parent {
            let children = &mut nodes[parent].children;
            let position = children.len();
            children.push(index);

            if tokens.next_if(|(token, _)| *token == ":").is_some() {
                let key = token.to_string();
                (token, range) = tokens.next().expect("validated object member");
                key
            } else {
                format!("[{position}]")
            }
        } else {
            String::new()
        };

        if matches!(token, "[" | "{") {
            parents.push(index);
        }

        nodes.push(Node {
            key,
            value: token.to_string(),
            children: Vec::new(),
            parent,
            range,
        });
    }

    Ok(nodes)
}

pub fn paths(nodes: &[Node], mut index: usize, column: &str) -> (String, Option<String>) {
    let mut steps = Vec::new();
    let mut path = String::from("$");
    let mut sql = quote_identifier(column);
    let mut sql_supported = !column.is_empty();

    while let Some(parent) = nodes[index].parent {
        steps.push(&nodes[index]);
        index = parent;
    }

    for (level, node) in steps.iter().enumerate().rev() {
        let scalar = !matches!(node.value.as_str(), "[" | "{");
        let operator = if level == 0 && scalar {
            " ->> "
        } else {
            " -> "
        };

        sql.push_str(operator);

        if node.key.starts_with('[') {
            path.push_str(&node.key);
            sql.push_str(&node.key[1..node.key.len() - 1]);
            continue;
        }

        path.push('.');

        let Ok(key) = serde_json::from_str::<String>(&node.key) else {
            path.push_str(&node.key);
            sql_supported = false;
            continue;
        };

        let simple = key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');

        path.push_str(if simple { &key } else { &node.key });

        if key.contains('\0') {
            sql_supported = false;
        }

        if key.contains('\\') {
            sql.push('E');
        }

        sql.push('\'');
        sql.push_str(&key.replace('\\', "\\\\").replace('\'', "''"));
        sql.push('\'');
    }

    (path, sql_supported.then_some(sql))
}

pub fn matching_branches(nodes: &[Node], query: &str) -> Vec<bool> {
    let query = query.to_lowercase();
    let mut visible = vec![false; nodes.len()];

    for (index, node) in nodes.iter().enumerate().rev() {
        visible[index] = node.children.iter().any(|&child| visible[child])
            || node.key.to_lowercase().contains(&query)
            || node.value.to_lowercase().contains(&query);
    }

    visible
}

#[cfg(test)]
mod tests {
    use super::{format_json, matching_branches, paths, pretty, tree};

    #[test]
    fn selections_use_character_offsets_in_the_current_draft() {
        let text = "  {\"ä\": \"\u{1d11e}\", \"ä\": [\"hi\", \"hi\", true, {}]}  ";
        let nodes = tree(text).unwrap();
        let chars = text.chars().collect::<Vec<_>>();

        let selected = |index: usize| {
            let range = nodes[index].selection();

            chars[range.start as usize..range.end as usize]
                .iter()
                .collect::<String>()
        };

        assert_eq!(selected(0), text.trim());
        assert_eq!(selected(1), "\u{1d11e}");
        assert_eq!(selected(2), r#"["hi", "hi", true, {}]"#);
        assert_eq!(selected(4), "hi");
        assert!(nodes[4].selection().start > nodes[3].selection().end);
        assert_eq!(selected(5), "true");
        assert_eq!(selected(6), "{}");
    }

    #[test]
    fn paths_preserve_array_indices_and_quote_keys_and_columns() {
        let nodes = tree(r#"{"users":[{}, {"name":"Ada", "0":{"a.b's\\key":1}}]}"#).unwrap();
        let matches = matching_branches(&nodes, "Ada");

        assert!(!matches[2]);
        assert!(matches[4]);

        assert_eq!(
            paths(&nodes, 0, "data"),
            ("$".into(), Some("\"data\"".into()))
        );

        assert_eq!(
            paths(&nodes, 4, "data"),
            (
                "$.users[1].name".into(),
                Some(r#""data" -> 'users' -> 1 ->> 'name'"#.into())
            )
        );

        assert_eq!(
            paths(&nodes, 5, "data").1.as_deref(),
            Some(r#""data" -> 'users' -> 1 -> '0'"#)
        );

        assert_eq!(
            paths(&nodes, 6, "a\"b"),
            (
                r#"$.users[1]."0"."a.b's\\key""#.into(),
                Some(r#""a""b" -> 'users' -> 1 -> '0' ->> E'a.b''s\\key'"#.into())
            )
        );
    }

    #[test]
    fn pretty_display_is_stable_and_keeps_incomplete_drafts() {
        let formatted = pretty(r#"{"list":[1,null]}"#);

        assert_eq!(formatted, "{\n  \"list\": [\n    1,\n    null\n  ]\n}");
        assert_eq!(pretty(&formatted), formatted);
        assert_eq!(pretty("{\"a\": "), "{\"a\": ");
    }

    #[test]
    fn formatting_preserves_duplicate_keys_escapes_and_exact_numbers() {
        let input =
            r#"{"z":"é, } \" : \\ ","z":123456789012345678901234567890,"a":[1.2300,1e-500,{},[]]}"#;

        let pretty = format_json(serde_json::from_str(input).unwrap(), true);

        assert!(pretty.contains("\n  \"a\": [\n    1.2300,"));

        assert_eq!(
            format_json(serde_json::from_str(&pretty).unwrap(), false),
            input
        );

        let nodes = tree(&pretty).unwrap();

        assert_eq!(nodes[0].children, [1, 2, 3]);
        assert_eq!(nodes[1].key, nodes[2].key);
        assert_eq!(nodes[2].value, "123456789012345678901234567890");
        assert_eq!(nodes[3].children, [4, 5, 6, 7]);
        assert_eq!(nodes[5].key, "[1]");
        assert_eq!(nodes[5].value, "1e-500");
        assert!(nodes[6].children.is_empty());
        assert!(nodes[7].children.is_empty());
    }

    #[test]
    fn search_keeps_ancestors_of_matching_keys_and_values() {
        let nodes = tree(r#"{"users":[{"name":"Özil"},{"id":9}]}"#).unwrap();

        assert_eq!(
            matching_branches(&nodes, "öZ"),
            [true, true, true, true, false, false]
        );

        assert_eq!(
            matching_branches(&nodes, "ID"),
            [true, true, false, false, true, true]
        );

        assert_eq!(matching_branches(&nodes, "absent"), [false; 6]);
    }

    #[test]
    fn scalar_roots_and_unfinished_edits_are_distinct() {
        for text in ["null", "false", "-12", r#""[{}]""#] {
            let nodes = tree(text).unwrap();

            assert_eq!(nodes.len(), 1);
            assert_eq!(nodes[0].value, text);
        }

        for draft in ["", "NULL", "[1,]", "{\"x\":", "false true"] {
            assert!(tree(draft).is_err());
        }
    }
}
