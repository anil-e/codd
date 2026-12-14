use crate::models::connection::SavedConnection;
use gettextrs::gettext;
use std::fs;
use std::io;
use std::path::PathBuf;

pub fn load_connections() -> Vec<SavedConnection> {
    let path = connections_path();
    let Ok(content) = fs::read_to_string(path) else {
        return Vec::new();
    };

    let mut connections: Vec<SavedConnection> = serde_json::from_str(&content).unwrap_or_default();
    deduplicate_connections(&mut connections);
    connections
}

pub fn save_connection(
    connection: &mut SavedConnection,
    color_was_edited: bool,
) -> io::Result<Vec<SavedConnection>> {
    update_connections(|connections| {
        if let Some(existing) = connections.iter_mut().find(|item| item.id == connection.id) {
            if !color_was_edited {
                connection.color = existing.color;
            }

            *existing = connection.clone();
        } else {
            connections.push(connection.clone());
        }
    })
}

pub fn replace_connection(
    previous: &SavedConnection,
    updated: &SavedConnection,
) -> io::Result<Vec<SavedConnection>> {
    let mut connections = load_connections();

    let Some(connection) = connections.iter_mut().find(|item| *item == previous) else {
        return Err(io::Error::other(gettext(
            "The saved connection changed. Reopen it and try again.",
        )));
    };

    *connection = updated.clone();
    atomic_save_connections(&connections)?;

    Ok(connections)
}

pub fn save_selected_database(
    active: &SavedConnection,
    database: &str,
) -> io::Result<Option<Vec<SavedConnection>>> {
    let mut connections = load_connections();

    if !update_selected_database(&mut connections, active, database) {
        return Ok(None);
    }

    atomic_save_connections(&connections)?;

    Ok(Some(connections))
}

fn update_selected_database(
    connections: &mut [SavedConnection],
    active: &SavedConnection,
    database: &str,
) -> bool {
    let Some(saved) = connections.iter_mut().find(|item| item.id == active.id) else {
        return false;
    };

    if saved.database != active.database || !saved.has_same_postgres_target(active) {
        return false;
    }

    saved.database = database.to_string();
    true
}

pub fn set_save_password(
    connection_id: &str,
    save_password: bool,
) -> io::Result<Vec<SavedConnection>> {
    update_connections(|connections| {
        if let Some(existing) = connections.iter_mut().find(|item| item.id == connection_id) {
            existing.save_password = save_password;
        }
    })
}

pub fn remove_connection(connection_id: &str) -> io::Result<Vec<SavedConnection>> {
    update_connections(|connections| {
        connections.retain(|item| item.id != connection_id);
    })
}

fn update_connections(
    mut update: impl FnMut(&mut Vec<SavedConnection>),
) -> io::Result<Vec<SavedConnection>> {
    let mut connections = load_connections();
    update(&mut connections);
    deduplicate_connections(&mut connections);
    atomic_save_connections(&connections)?;
    Ok(connections)
}

fn deduplicate_connections(connections: &mut Vec<SavedConnection>) {
    let mut seen_ids = std::collections::HashSet::new();
    connections.retain(|connection| seen_ids.insert(connection.id.clone()));
}

fn atomic_save_connections(connections: &[SavedConnection]) -> io::Result<()> {
    let path = connections_path();

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let content = serde_json::to_string_pretty(connections)?;
    let temp_path = path.with_extension("json.tmp");
    fs::write(&temp_path, content)?;
    fs::rename(temp_path, path)
}

fn connections_path() -> PathBuf {
    config_dir().join("connections.json")
}

pub(super) fn config_dir() -> PathBuf {
    if let Some(value) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(value).join("codd");
    }

    if let Some(value) = std::env::var_os("HOME") {
        return PathBuf::from(value).join(".config").join("codd");
    }

    PathBuf::from(".")
}

#[cfg(test)]
mod tests {
    use super::update_selected_database;
    use crate::models::connection::{ConnectionColor, ConnectionForm};

    #[test]
    fn switching_databases_does_not_replace_an_edited_profile() {
        let active = ConnectionForm {
            name: "Local".to_string(),
            username: "local".to_string(),
            ..ConnectionForm::default()
        }
        .validate()
        .expect("valid connection")
        .saved;

        let mut saved = [active.clone()];
        saved[0].name = "Renamed".to_string();
        saved[0].color = ConnectionColor::Green;

        assert!(update_selected_database(&mut saved, &active, "selected"));
        assert_eq!(saved[0].database, "selected");
        assert_eq!(saved[0].name, "Renamed");
        assert_eq!(saved[0].color, ConnectionColor::Green);
        assert!(!update_selected_database(&mut saved, &active, "old"));

        saved[0].database.clone_from(&active.database);
        saved[0].host = "different.invalid".to_string();

        assert!(!update_selected_database(&mut saved, &active, "old"));
        assert_eq!(saved[0].database, active.database);
        assert!(!update_selected_database(&mut [], &active, "old"));
    }
}
