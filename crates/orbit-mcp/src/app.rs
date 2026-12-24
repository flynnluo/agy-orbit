//! MCP App resource specs, entrypoint metadata builders, and CallToolResult helpers.

use serde_json::{json, Map, Value};
use std::fs;

pub const MCP_APP_MIME: &str = "text/html;profile=mcp-app";
pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
pub const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &[
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
];

pub fn negotiate_protocol_version(requested: Option<&str>) -> &'static str {
    let req = requested.unwrap_or("");
    SUPPORTED_PROTOCOL_VERSIONS
        .iter()
        .copied()
        .find(|&v| v == req)
        .unwrap_or(MCP_PROTOCOL_VERSION)
}

#[derive(Debug, Clone, Copy)]
pub struct UiResourceSpec {
    pub uri: &'static str,
    pub name: &'static str,
    pub embedded_html: &'static str,
    pub dev_html_env: Option<&'static str>,
    pub prefers_border: bool,
    pub scrollable: Option<bool>,
}

impl UiResourceSpec {
    pub fn load_html(&self) -> String {
        if let Some(env_key) = self.dev_html_env {
            if let Ok(path) = std::env::var(env_key) {
                let trimmed = path.trim();
                if !trimmed.is_empty() {
                    if let Ok(contents) = fs::read_to_string(trimmed) {
                        return contents;
                    }
                }
            }
        }
        self.embedded_html.to_owned()
    }

    pub fn meta(&self) -> Value {
        let mut meta = Map::new();
        meta.insert("ui".to_owned(), json!({ "prefersBorder": self.prefers_border }));
        if let Some(scrollable) = self.scrollable {
            meta.insert(
                "com.google.antigravity/ui".to_owned(),
                json!({ "scrollable": scrollable }),
            );
        }
        Value::Object(meta)
    }

    pub fn list_entry(&self) -> Value {
        json!({
            "uri": self.uri,
            "name": self.name,
            "mimeType": MCP_APP_MIME,
            "_meta": self.meta(),
        })
    }

    pub fn read_result(&self) -> Value {
        json!({
            "contents": [{
                "uri": self.uri,
                "mimeType": MCP_APP_MIME,
                "text": self.load_html(),
                "_meta": self.meta(),
            }]
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Entrypoint {
    AuxPane {
        title: &'static str,
        hide_floating_composer: bool,
    },
    Global {
        title: &'static str,
    },
}

impl Entrypoint {
    pub fn to_json(self) -> Value {
        match self {
            Self::AuxPane { title, hide_floating_composer } => {
                let mut obj = Map::new();
                obj.insert("type".to_owned(), json!("aux_pane"));
                obj.insert("title".to_owned(), json!(title));
                if hide_floating_composer {
                    obj.insert("hideFloatingComposer".to_owned(), json!(true));
                }
                Value::Object(obj)
            }
            Self::Global { title } => json!({
                "type": "global",
                "title": title,
            }),
        }
    }
}

pub fn tool_meta_with_ui(resource_uri: &str, entrypoints: &[Entrypoint]) -> Value {
    let mut meta = Map::new();
    meta.insert("ui".to_owned(), json!({ "resourceUri": resource_uri }));
    if !entrypoints.is_empty() {
        let eps: Vec<Value> = entrypoints.iter().copied().map(Entrypoint::to_json).collect();
        meta.insert(
            "com.google.antigravity/ui".to_owned(),
            json!({ "entrypoints": eps }),
        );
    }
    Value::Object(meta)
}

pub fn tool_meta_app_only() -> Value {
    json!({
        "ui": {
            "visibility": ["app"]
        }
    })
}

pub fn tool_result(text: impl Into<String>, structured: Option<Value>, is_error: bool) -> Value {
    let mut map = Map::new();
    map.insert(
        "content".to_owned(),
        json!([{
            "type": "text",
            "text": text.into(),
        }]),
    );
    if let Some(sc) = structured {
        map.insert("structuredContent".to_owned(), sc);
    }
    if is_error {
        map.insert("isError".to_owned(), json!(true));
    }
    Value::Object(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn ui_resource_loads_dev_override_or_embedded() {
        let spec = UiResourceSpec {
            uri: "ui://test/app.html",
            name: "Test App",
            embedded_html: "<html>embedded</html>",
            dev_html_env: Some("ORBIT_MCP_TEST_DEV_HTML"),
            prefers_border: false,
            scrollable: Some(false),
        };
        std::env::remove_var("ORBIT_MCP_TEST_DEV_HTML");
        assert_eq!(spec.load_html(), "<html>embedded</html>");

        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let tmp = std::env::temp_dir().join(format!("orbit-mcp-dev-{}-{nanos}.html", std::process::id()));
        fs::write(&tmp, "<html>dev</html>").unwrap();
        std::env::set_var("ORBIT_MCP_TEST_DEV_HTML", &tmp);
        assert_eq!(spec.load_html(), "<html>dev</html>");
        std::env::remove_var("ORBIT_MCP_TEST_DEV_HTML");
        let _ = fs::remove_file(&tmp);

        let entry = spec.list_entry();
        assert_eq!(entry["mimeType"], MCP_APP_MIME);
        assert_eq!(entry["_meta"]["ui"]["prefersBorder"], false);
        assert_eq!(entry["_meta"]["com.google.antigravity/ui"]["scrollable"], false);
    }

    #[test]
    fn tool_meta_builders_match_antigravity_schema() {
        let meta = tool_meta_with_ui(
            "ui://pulse/app.html",
            &[
                Entrypoint::AuxPane { title: "Pulse", hide_floating_composer: true },
                Entrypoint::Global { title: "Pulse" },
            ],
        );
        assert_eq!(meta["ui"]["resourceUri"], "ui://pulse/app.html");
        assert_eq!(meta["com.google.antigravity/ui"]["entrypoints"][0]["type"], "aux_pane");
        assert_eq!(meta["com.google.antigravity/ui"]["entrypoints"][0]["hideFloatingComposer"], true);
        assert_eq!(meta["com.google.antigravity/ui"]["entrypoints"][1]["type"], "global");

        assert_eq!(tool_meta_app_only(), json!({"ui": {"visibility": ["app"]}}));

        let res = tool_result("ok", Some(json!({"count": 3})), false);
        assert_eq!(res["content"][0]["text"], "ok");
        assert_eq!(res["structuredContent"]["count"], 3);
        assert!(res.get("isError").is_none());
    }

    #[test]
    fn negotiates_supported_protocol_versions_with_fallback() {
        assert_eq!(negotiate_protocol_version(Some("2025-06-18")), "2025-06-18");
        assert_eq!(negotiate_protocol_version(Some("2025-11-25")), "2025-11-25");
        assert_eq!(negotiate_protocol_version(Some("1999-01-01")), MCP_PROTOCOL_VERSION);
        assert_eq!(negotiate_protocol_version(None), MCP_PROTOCOL_VERSION);
    }
}
