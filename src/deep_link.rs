use relm4::gtk::glib;
use url::Url;

use crate::models::connection::ConnectionForm;

pub const SCHEME: &str = "codd";

#[derive(Debug)]
pub struct DeepLink {
    host: String,
    port: Option<u16>,
    database: Option<String>,
    username: String,
    password: Option<String>,
    name: Option<String>,
}

impl DeepLink {
    pub fn parse(uri: &str) -> Option<Self> {
        if uri.chars().any(char::is_control) {
            return None;
        }
        let url = Url::parse(uri).ok()?;
        if url.scheme() != SCHEME {
            return None;
        }

        let host = url.host()?.to_string();
        let port = url.port();
        if host.is_empty() || port == Some(0) {
            return None;
        }
        let username = decode(url.username())?;
        let password = url.password().and_then(decode);
        let database = match url.path() {
            "" | "/" => None,
            path => {
                let database = path.strip_prefix('/')?;
                if database.contains('/') {
                    return None;
                }
                Some(decode(database)?)
            }
        };

        let name = url
            .query_pairs()
            .find(|(k, _)| k == "name")
            .map(|(_, v)| v.into_owned());

        Some(Self {
            host,
            port,
            database,
            username,
            password,
            name,
        })
    }

    pub fn into_form(self) -> ConnectionForm {
        let mut form = ConnectionForm {
            name: self.name.unwrap_or_else(|| self.host.clone()),
            host: self.host,
            username: self.username,
            password: self.password.unwrap_or_default(),
            ..ConnectionForm::default()
        };

        if let Some(port) = self.port {
            form.port = port.to_string();
        }

        if let Some(database) = self.database {
            form.database = database;
        }

        form
    }
}

fn decode(value: &str) -> Option<String> {
    let bytes = glib::Uri::unescape_bytes(value, None).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    (!text.chars().any(char::is_control)).then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use relm4::gtk::{gio, prelude::*};

    use super::{DeepLink, SCHEME};

    #[test]
    fn prefills_fields_from_a_deeplink() {
        let file = gio::File::for_uri(
            "codd://postgres%3Asecret@localhost:5433/order%20items?name=Test+Database",
        );
        assert!(file.has_uri_scheme(SCHEME));
        let form = DeepLink::parse(&file.uri()).unwrap().into_form();
        assert_eq!(form.host, "localhost");
        assert_eq!(form.port, "5433");
        assert_eq!(form.username, "postgres");
        assert_eq!(form.password, "secret");
        assert_eq!(form.database, "order items");
        assert_eq!(form.name, "Test Database");
        assert!(form.id.is_none());
        assert!(!form.save_password);
        assert!(!form.ssh_enabled);
    }

    #[test]
    fn default_port_works() {
        let file = gio::File::for_uri("codd://db@localhost");
        let form = DeepLink::parse(&file.uri()).unwrap().into_form();
        assert_eq!(form.port, "5432");
    }

    #[test]
    fn rejects_bad_urls() {
        for uri in [
            "https://example.com",
            "codd:///test",
            "codd://example.com:0/test",
            "codd://example.com:65536/test",
            "codd://example.com/test/schema",
            "codd://example.com/db%FF",
            "codd://example.com/db%00",
            "codd://example.com/db%ZZ",
            "codd://ali%0Ace@example.com/db",
        ] {
            assert!(DeepLink::parse(uri).is_none(), "accepted {uri}");
        }
    }
}
