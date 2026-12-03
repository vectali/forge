use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

use super::Generator;
use crate::{File, Forge, Plugin, SecurityScheme};

const SPEC: &str = include_str!("fixtures/spec.json");

fn generator() -> Generator {
    Generator::new("example.com/assets", "assets").unwrap()
}

fn render(forge: &Forge) -> BTreeMap<String, String> {
    let files: Vec<_> = generator().generate(forge).unwrap().collect();
    assert!(files.windows(2).all(|pair| pair[0].path() < pair[1].path()));
    files
        .into_iter()
        .map(|file| {
            let text = String::from_utf8(file.content().unwrap().into_owned()).unwrap();
            (file.path().to_owned(), text)
        })
        .collect()
}

#[test]
fn snapshots() {
    let files = render(&serde_json::from_str(SPEC).unwrap());
    assert_eq!(files["go.mod"], "module example.com/assets\n\ngo 1.23.0\n");
    assert_eq!(files["models.go"], include_str!("fixtures/models.snap"));
    assert_eq!(
        files["resource_assets_files_service.go"],
        include_str!("fixtures/files_service.snap")
    );
}

#[test]
fn independent_of_object_key_order() {
    fn reverse_keys(value: &mut Value) {
        match value {
            Value::Object(object) => {
                let mut entries: Vec<_> = std::mem::take(object).into_iter().collect();
                for (_, value) in &mut entries {
                    reverse_keys(value);
                }
                object.extend(entries.into_iter().rev());
            }
            Value::Array(values) => values.iter_mut().for_each(reverse_keys),
            _ => {}
        }
    }

    let original = render(&serde_json::from_str(SPEC).unwrap());
    let mut reordered: Value = serde_json::from_str(SPEC).unwrap();
    reverse_keys(&mut reordered);
    assert_eq!(original, render(&serde_json::from_value(reordered).unwrap()));
}

#[test]
fn reads_security_and_multipart_encoding() {
    let forge: Forge = serde_json::from_str(SPEC).unwrap();
    assert_eq!(forge.security_scheme("Bearer"), Some(SecurityScheme::Http("bearer")));
    assert_eq!(
        forge.security_scheme("HeaderKey"),
        Some(SecurityScheme::ApiKey {
            name: "X-API-Key",
            location: "header"
        })
    );
    assert_eq!(
        forge.security_scheme("QueryKey"),
        Some(SecurityScheme::ApiKey {
            name: "api_key",
            location: "query"
        })
    );
    let method = |name| {
        forge
            .groups()
            .flat_map(|group| group.methods())
            .find(|method| method.name().camel() == name)
            .unwrap()
    };
    assert!(method("health").security().is_empty());
    assert!(method("download").security()[0].contains_key("Bearer"));
    assert_eq!(method("create").security().len(), 2);

    let content = method("upload").body().unwrap().contents().next().unwrap();
    assert_eq!(content.part_content_type("file"), Some("image/png"));
    assert_eq!(content.part_content_type("extra_files"), Some("application/pdf"));
    let fields = super::models::object_shape(content.ty()).unwrap().fields;
    assert_eq!(fields["thumbnail"].field.content_media_type(), Some("image/svg+xml"));
}

#[test]
fn rejects_invalid_module_and_package_names() {
    for module in [
        "",
        "http://example.com/a",
        "example.com/../sdk",
        "example.com/sdk\nreplace x",
        "example.com/sdk/v1",
    ] {
        assert!(Generator::new(module, "sdk").is_err(), "{module:?}");
    }
    for package in ["", "main", "9sdk", "my-sdk", "type", "_"] {
        assert!(Generator::new("example.com/sdk", package).is_err(), "{package:?}");
    }
    assert!(Generator::new("example.com/sdk/v2", "my_sdk").is_ok());
}

#[test]
fn generated_sdk() {
    let go = match Command::new("go").args(["env", "GOROOT"]).output() {
        Ok(go) => go,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            eprintln!("skipping generated SDK tests: Go is unavailable");
            return;
        }
        Err(err) => panic!("run go: {err}"),
    };
    assert!(go.status.success(), "{}", String::from_utf8_lossy(&go.stderr));
    let go_root = PathBuf::from(String::from_utf8(go.stdout).unwrap().trim());
    let gofmt = go_root
        .join("bin")
        .join(format!("gofmt{}", std::env::consts::EXE_SUFFIX));
    let dir = OutputDir(std::env::temp_dir().join(format!("forge-go-tests-{}", std::process::id())));
    fs::create_dir(&dir.0).unwrap();
    crate::write(
        &dir.0,
        generator().generate(&serde_json::from_str(SPEC).unwrap()).unwrap(),
    )
    .unwrap();

    let formatted = Command::new(gofmt).arg("-l").arg(&dir.0).output().unwrap();
    assert!(
        formatted.status.success(),
        "{}",
        String::from_utf8_lossy(&formatted.stderr)
    );
    assert!(
        formatted.stdout.is_empty(),
        "generated files need gofmt:\n{}",
        String::from_utf8_lossy(&formatted.stdout)
    );

    fs::write(dir.0.join("sdk_test.go"), include_str!("fixtures/sdk_test.go")).unwrap();
    let test = Command::new("go")
        .args(["test", "-timeout=45s", "./..."])
        .env("GOFLAGS", "")
        .env("GOPROXY", "off")
        .env("GOWORK", "off")
        .current_dir(&dir.0)
        .output()
        .unwrap();
    assert!(
        test.status.success(),
        "go test failed:\n{}{}",
        String::from_utf8_lossy(&test.stdout),
        String::from_utf8_lossy(&test.stderr)
    );
}

struct OutputDir(PathBuf);

impl Drop for OutputDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn recursive_intersections_and_aliases() {
    let forge: Forge = serde_json::from_str(
        r##"{
          "openapi": "3.1.1",
          "info": {"title": "t", "version": "1"},
          "paths": {
            "/": {
              "get": {
                "operationId": "get",
                "responses": {"200": {
                  "description": "Object",
                  "content": {"application/json": {"schema": {
                    "type": "object",
                    "properties": {
                      "tree": {"$ref": "#/components/schemas/Tree"},
                      "alias": {"$ref": "#/components/schemas/AliasA"},
                      "maybe": {"$ref": "#/components/schemas/RecursiveNullable"}
                    }
                  }}}
                }}
              }
            }
          },
          "components": {
            "schemas": {
              "Tree": {
                "allOf": [
                  {
                    "type": "object",
                    "required": ["child"],
                    "properties": {
                      "child": {"$ref": "#/components/schemas/Tree"},
                      "wrapped": {
                        "type": "object",
                        "additionalProperties": true,
                        "allOf": [{"$ref": "#/components/schemas/Tree"}]
                      }
                    }
                  },
                  {"type": "object", "properties": {"count": {"type": "integer"}}}
                ]
              },
              "AliasA": {"$ref": "#/components/schemas/AliasB"},
              "AliasB": {"$ref": "#/components/schemas/AliasA"},
              "RecursiveNullable": {
                "anyOf": [{"$ref": "#/components/schemas/RecursiveNullable"}, {"type": "null"}]
              }
            }
          }
        }"##,
    )
    .unwrap();
    let files = render(&forge);
    let models = &files["models.go"];
    assert!(models.contains("type AliasA = json.RawMessage"), "{models}");
    assert!(models.contains("type AliasB = json.RawMessage"), "{models}");
    assert!(models.contains("type RecursiveNullable = json.RawMessage"), "{models}");
    assert!(models.contains("*Tree "), "{models}");
    assert!(models.contains("*TreeWrapped "), "{models}");
    assert!(!models.contains("TreeWrappedWrapped"), "{models}");
}
