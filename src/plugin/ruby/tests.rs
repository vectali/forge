use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::Command;

use crate::{File as _, Forge, Plugin};

use super::Generator;

const SPEC: &str = r##"{
  "openapi": "3.1.0",
  "info": {"title": "Widget Store", "version": "1.2.3-beta.1+build"},
  "servers": [{"url": "https://example.com/v1"}],
  "paths": {
    "/health": {
      "get": {
        "operationId": "health",
        "responses": {
          "200": {"description": "Healthy", "content": {"application/json": {"schema": {
            "type": "object",
            "required": ["ok"],
            "properties": {"ok": {"const": true}}
          }}}}
        }
      }
    },
    "/widgets/{widget-id}": {
      "get": {
        "operationId": "widgets.get",
        "parameters": [
          {"in": "path", "name": "widget-id", "required": true, "schema": {"type": "string"}},
          {"in": "query", "name": "label", "schema": {"type": "array", "items": {"type": "string"}}},
          {"in": "query", "name": "joined", "explode": false, "schema": {"type": "array", "items": {"type": "string"}}},
          {"in": "query", "name": "owner & team", "schema": {"type": "string"}},
          {
            "in": "query",
            "name": "filter",
            "schema": {"type": "object", "additionalProperties": {"type": "string"}}
          }
        ],
        "responses": {
          "200": {"description": "Widget", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Widget"}}}},
          "404": {"description": "Missing", "content": {"text/plain": {"schema": {"type": "string"}}}},
          "4XX": {"description": "Client error", "content": {"application/problem+json": {"schema": {"$ref": "#/components/schemas/Problem"}}}},
          "default": {"description": "Error", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Problem"}}}}
        }
      },
      "patch": {
        "operationId": "widgets.update",
        "requestBody": {"required": true, "content": {"application/json": {"schema": {
          "type": "object",
          "required": ["widget-id"],
          "properties": {"widget-id": {"type": "string"}}
        }}}},
        "responses": {"204": {"description": "Updated"}}
      }
    },
    "/widgets": {
      "post": {
        "operationId": "widgets.create",
        "parameters": [{"in": "header", "name": "Idempotency-Key", "schema": {"type": "string"}}],
        "requestBody": {"required": true, "content": {"application/json": {"schema": {
          "type": "object",
          "required": ["displayName"],
          "properties": {
            "displayName": {"type": "string"},
            "note": {"type": ["string", "null"]},
            "content": {"type": "string", "contentEncoding": "base64"},
            "owner": {"$ref": "#/components/schemas/Owner"},
            "secret": {"type": "string", "x-forge-sensitive": true},
            "serverValue": {"type": "string", "readOnly": true}
          }
        }}}},
        "responses": {
          "201": {"description": "Created", "content": {"application/json": {"schema": {"$ref": "#/components/schemas/Widget"}}}},
          "202": {"description": "Accepted", "content": {"application/vnd.widget+json": {"schema": {
            "type": "object",
            "properties": {"jobId": {"type": "string"}}
          }}}}
        }
      }
    },
    "/widgets/archive": {
      "post": {
        "operationId": "widgets.archive",
        "responses": {"204": {"description": "Archived"}}
      }
    },
    "/widgets/archive/restore": {
      "post": {
        "operationId": "widgets.archive.restore",
        "responses": {"204": {"description": "Restored"}}
      }
    },
    "/widgets/decorations": {
      "post": {
        "operationId": "widgets.decorate",
        "requestBody": {"content": {"application/json": {"schema": {
          "properties": {"displayName": {"type": "string"}},
          "additionalProperties": {"type": "string"}
        }}}},
        "responses": {"204": {"description": "Decorated"}}
      }
    },
    "/files": {
      "post": {
        "operationId": "upload",
        "parameters": [{"in": "header", "name": "Idempotency-Key", "schema": {"type": "string"}}],
        "requestBody": {"required": true, "content": {"multipart/form-data": {"schema": {
          "type": "object",
          "required": ["file"],
          "properties": {
            "file": {"type": "string", "format": "binary"},
            "labels": {"type": "array", "items": {"type": "string"}}
          }
        }}}},
        "responses": {"204": {"description": "Uploaded"}}
      }
    },
    "/file": {
      "put": {
        "operationId": "replaceFile",
        "requestBody": {"required": true, "content": {
          "application/json": {"schema": {"type": "array", "items": {"type": "integer"}}},
          "application/octet-stream": {"schema": {"type": "string", "format": "binary"}}
        }},
        "responses": {"204": {"description": "Uploaded"}}
      }
    },
    "/files/{format}": {
      "get": {
        "operationId": "download",
        "parameters": [{"in": "path", "name": "format", "required": true, "schema": {"$ref": "#/components/schemas/Format"}}],
        "responses": {
          "200": {"description": "File", "content": {
            "application/pdf": {"schema": {"type": "string", "format": "binary"}},
            "image/svg+xml": {"schema": {"type": "string", "format": "binary"}}
          }}
        }
      }
    }
  },
  "components": {
    "schemas": {
      "Format": {"type": "string", "enum": ["svg", "pdf"]},
      "Problem": {
        "type": "object",
        "required": ["code"],
        "properties": {"code": {"type": "string"}}
      },
      "Owner": {
        "type": "object",
        "required": ["displayName"],
        "properties": {
          "displayName": {"type": "string"},
          "serverValue": {"type": "string", "readOnly": true}
        }
      },
      "Shape": {
        "oneOf": [
          {"$ref": "#/components/schemas/Circle"},
          {"$ref": "#/components/schemas/Rectangle"}
        ],
        "discriminator": {"propertyName": "kind", "mapping": {
          "circle": "#/components/schemas/Circle",
          "rectangle": "#/components/schemas/Rectangle"
        }}
      },
      "Circle": {
        "required": ["kind", "radius"],
        "properties": {"kind": {"const": "circle"}, "radius": {"type": "number"}}
      },
      "Rectangle": {
        "required": ["kind", "width"],
        "properties": {"kind": {"const": "rectangle"}, "width": {"type": "number"}}
      },
      "Widget": {
        "allOf": [
          {
            "required": ["widget_id", "format"],
            "properties": {
              "widget_id": {"type": "integer", "format": "int64"},
              "format": {"$ref": "#/components/schemas/Format"},
              "related": {"type": "array", "items": {"$ref": "#/components/schemas/Widget"}}
            }
          },
          {
            "properties": {
              "values": {"type": "array", "items": {"type": ["integer", "string"]}},
              "owners": {"type": "object", "additionalProperties": {"$ref": "#/components/schemas/Owner"}},
              "shape": {"$ref": "#/components/schemas/Shape"},
              "bestShape": {"anyOf": [
                {"$ref": "#/components/schemas/Circle"},
                {"$ref": "#/components/schemas/Rectangle"}
              ]},
              "composite": {
                "properties": {"name": {"type": "string"}},
                "oneOf": [
                  {"$ref": "#/components/schemas/Circle"},
                  {"$ref": "#/components/schemas/Rectangle"}
                ]
              },
              "numbersOrStrings": {"anyOf": [
                {"type": "array", "items": {"type": "integer"}},
                {"type": "array", "items": {"type": "string"}}
              ]},
              "note": {"type": ["null", "string"]},
              "bytes": {"type": "string", "format": "byte"}
            }
          }
        ]
      }
    }
  }
}"##;

fn generate(spec: &str) -> BTreeMap<String, String> {
    let forge: Forge = serde_json::from_str(spec).unwrap();
    Generator::default()
        .generate(&forge)
        .unwrap()
        .map(|file| {
            let bytes = file.content().unwrap();
            (file.path().to_owned(), std::str::from_utf8(&bytes).unwrap().to_owned())
        })
        .collect()
}

#[test]
fn models_and_requests() {
    let files = generate(SPEC);
    assert_eq!(
        files["lib/widget_store/models/widgets_widget.rb"],
        include_str!("tests/widget.rb")
    );
    assert_eq!(
        files["lib/widget_store/requests/upload_request.rb"],
        include_str!("tests/upload_request.rb")
    );
    assert_eq!(
        files["lib/widget_store/models/format.rb"],
        include_str!("tests/format.rb")
    );
    assert!(files["widget_store.gemspec"].contains(r#"spec.version = "1.2.3-beta.1""#));
    assert!(files["lib/widget_store/client.rb"].contains("def archive_group"));
    assert!(files["lib/widget_store/client.rb"].contains("def replace_file(request = nil, **kwargs)"));
}

#[test]
fn output_is_deterministic() {
    fn reorder(value: serde_json::Value) -> serde_json::Value {
        match value {
            serde_json::Value::Object(obj) => serde_json::Value::Object(
                obj.into_iter()
                    .rev()
                    .map(|(key, value)| (key, reorder(value)))
                    .collect(),
            ),
            serde_json::Value::Array(items) => serde_json::Value::Array(items.into_iter().map(reorder).collect()),
            value => value,
        }
    }

    let files = generate(SPEC);
    assert_eq!(files, generate(SPEC));
    let reordered = reorder(serde_json::from_str(SPEC).unwrap());
    assert_eq!(files, generate(&reordered.to_string()));
    assert!(
        files
            .values()
            .all(|source| source.starts_with("# frozen_string_literal: true\n"))
    );
}

#[test]
fn added_optional_parameters_keep_existing_body_keywords() {
    let updated = SPEC.replace(
        r#"{"in": "header", "name": "Idempotency-Key", "schema": {"type": "string"}}"#,
        r#"{"in": "header", "name": "Idempotency-Key", "schema": {"type": "string"}},
          {"in": "header", "name": "Display-Name", "schema": {"type": "string"}},
          {"in": "query", "name": "display_name", "schema": {"type": "string"}}"#,
    );
    let files = generate(&updated);
    let request = &files["lib/widget_store/requests/widgets_create_request.rb"];
    assert!(request.contains(r#"display_name: ["display_name", :string, true,"#));
    assert!(request.contains(r#"display_name_2: ["display_name", true]"#));
    assert!(request.contains(r#"display_name_3: "Display-Name""#));
    assert!(request.contains(r#"display_name: ["displayName", :string]"#));
}

#[test]
fn validates_names_and_escapes_ruby_literals() {
    for name in ["../sdk", "Foo/bar", "-sdk", "a.b"] {
        let generator = Generator {
            gem: Some(name.to_owned()),
            ..Generator::default()
        };
        assert!(generator.generate(&Forge::default()).is_err());
    }
    for name in ["sdk", "Sdk::Foo", "JSON", "Sdk\nend"] {
        let generator = Generator {
            module: Some(name.to_owned()),
            ..Generator::default()
        };
        assert!(generator.generate(&Forge::default()).is_err());
    }
    assert_eq!(
        super::file::string("\"\\#{raise 'injected'}\n\0"),
        r#""\"\\\#{raise 'injected'}\u{a}\u{0}""#
    );
}

/// Uses Ruby when available, so Rust-only builds can run the rest of the suite.
#[test]
fn generated_sdk_on_ruby() {
    let version = "exit((RUBY_VERSION.split('.').first(2).map(&:to_i) <=> [3, 1]) >= 0 ? 0 : 77)";
    match Command::new("ruby").args(["-e", version]).output() {
        Ok(output) if output.status.success() => {}
        Ok(output) if output.status.code() == Some(77) => return,
        Err(err) if err.kind() == ErrorKind::NotFound => return,
        other => panic!("checking Ruby version: {other:?}"),
    }

    struct OutputDir(PathBuf);
    impl Drop for OutputDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let dir = OutputDir(std::env::temp_dir().join(format!("forge-ruby-test-{}", std::process::id())));
    let forge = serde_json::from_str(SPEC).unwrap();
    crate::write(&dir.0, Generator::default().generate(&forge).unwrap()).unwrap();
    let script = dir.0.join("smoke.rb");
    fs::write(&script, include_str!("tests/smoke.rb")).unwrap();
    let output = Command::new("ruby")
        .current_dir(&dir.0)
        .args(["-w", "-Ilib"])
        .arg(script)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
}
