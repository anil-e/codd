# Codd

Codd is a lightweight native PostgreSQL client for GNOME, built with Rust, Relm4, GTK4, libadwaita, GtkSourceView and sqlx. It is named after Edgar F. Codd, the computer scientist who introduced the relational model for database management.

![Codd query editor](images/screenshot-query-15-6.png)

[![Get it on Flathub](https://flathub.org/api/badge)](https://flathub.org/apps/io.github.anil_e.Codd)

The app started as a personal-use SQL editor: lightweight, native, focused, and built around clean PostgreSQL query workflows without Electron. It can save multiple PostgreSQL connections, but it is not trying to be a multi-engine database suite.

## Features

- Save and reopen PostgreSQL connections
- Store connection passwords securely in Keyring
- Browse tables and views
- Inspect table structure, including columns, indexes, constraints, foreign keys, and triggers
- Write SQL with syntax highlighting, line numbers, and schema-aware completion
- Format selected SQL or the entire query editor
- Open and save UTF-8 SQL files in query tabs, with conflict checks and recovery of unsaved edits
- Reuse automatically saved query history per database
- Browse table rows with pagination, filters, custom SQL filters, and editable cell values
- Follow foreign keys to referenced records
- Search for and choose referenced records when editing a cell, inserting a row, or duplicating a row
- Stage edits across table cells and rows, then commit them together in one transaction or discard them
- Automatically refresh table and view contents at a configurable interval
- Insert, duplicate, and delete table rows from the table browser
- Export results as CSV
- Generate common table scripts from the object sidebar
- Rename, truncate, and delete tables or views from the object sidebar

## Support Codd

Codd is free and open source, independently developed in my spare time. If you enjoy using Codd, consider supporting its development on [Ko-fi](https://ko-fi.com/anilee) or [GitHub Sponsors](https://github.com/sponsors/anil-e).

Sponsored by [Neon](https://neon.com/)

<a href="https://neon.com/#gh-light-mode-only"><img src="images/neon-logo-light-color.svg#gh-light-mode-only" alt="Neon" width="120"></a>
<a href="https://neon.com/#gh-dark-mode-only"><img src="images/neon-logo-dark-color.svg#gh-dark-mode-only" alt="Neon" width="120"></a>

## Translations

<a href="https://hosted.weblate.org/engage/codd/"><img src="https://hosted.weblate.org/widget/codd/ui/multi-auto.svg" alt="Übersetzungsstatus"></a>

Help make Codd available in more languages.

The easiest way to contribute translations is through Weblate:
https://hosted.weblate.org/engage/codd/

Translation pull requests are welcome as well. New languages, translation improvements, and typo fixes are all appreciated.

## Requirements

Fedora:

```bash
sudo dnf install \
  rust cargo meson ninja-build pkgconf-pkg-config \
  gtk4-devel libadwaita-devel gtksourceview5-devel \
  glib2-devel glib2-devel-tools \
  desktop-file-utils appstream gettext
```

Arch:

```bash
sudo pacman -S \
  rust cargo meson ninja pkgconf \
  gtk4 libadwaita gtksourceview5 \
  glib2 desktop-file-utils appstream gettext
```

## Run

```bash
cargo run
```

## Connection Links

Open a `codd://` link to prefill a new PostgreSQL connection. For example:

```text
codd://postgres@localhost:5433/db?name=Test%20Database
```

Only the host is required. The port defaults to `5432`, the database defaults to `postgres`,
and the connection name defaults to the host.

## Build & Install

```bash
meson setup _build
meson compile -C _build
sudo meson install -C _build
```

After installation, launch Codd from your app menu or run `codd`.

## Demo Database

A small PostgreSQL demo database is available in `dev/demo_database.sql`.

```bash
psql -f dev/demo_database.sql
```
