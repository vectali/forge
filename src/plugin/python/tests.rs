use std::collections::BTreeMap;

use crate::{File, Forge, Plugin, SecurityScheme};

use super::{Generator, literal, package_name};

const SPEC: &str = include_str!("tests/pet-store.json");

fn files(forge: &Forge) -> BTreeMap<String, String> {
    Generator
        .generate(forge)
        .unwrap()
        .map(|file| {
            (
                file.path().to_owned(),
                String::from_utf8(file.content().unwrap().into_owned()).unwrap(),
            )
        })
        .collect()
}

#[test]
fn models() {
    let output = files(&serde_json::from_str(SPEC).unwrap());
    assert_eq!(output["src/pet_store/models.py"], include_str!("tests/models.snap"));
}

#[test]
fn multipart_method() {
    let output = files(&serde_json::from_str(SPEC).unwrap());
    let client = &output["src/pet_store/_client.py"];
    let (_, operation) = client.split_once("_PETS_ATTACHMENTS_UPLOAD = Operation(").unwrap();
    let (operation, _) = operation.split_once("\n\n").unwrap();
    let (_, upload) = client.split_once("    def upload(").unwrap();
    let (upload, _) = upload.split_once("\n\n\nclass ").unwrap();
    assert_eq!(
        format!("_PETS_ATTACHMENTS_UPLOAD = Operation({operation}\n\n    def upload({upload}\n"),
        include_str!("tests/upload.snap")
    );
    assert!(client.contains("-> models.Attachment | _types.BinaryResponse:"));
    assert!(client.contains("\"application/merge-patch+json\""));
    assert!(client.contains("\"Idempotency-Key\": idempotency_key,"));
}

#[test]
fn security() {
    let forge: Forge = serde_json::from_str(SPEC).unwrap();
    assert_eq!(
        forge.security_scheme("key-header"),
        Some(SecurityScheme::ApiKey {
            name: "X-API-Key",
            location: "header",
        })
    );

    let mut ops = forge.groups().flat_map(|group| group.methods());
    let health = ops.find(|method| method.path() == "/health").unwrap();
    assert_eq!(health.security().len(), 0);

    let admin = forge
        .groups()
        .flat_map(|group| group.methods())
        .find(|method| method.path() == "/admin")
        .unwrap();
    let alternatives: Vec<_> = admin
        .security()
        .iter()
        .map(|requirement| requirement.keys().map(String::as_str).collect::<Vec<_>>())
        .collect();
    assert_eq!(alternatives, [vec!["key-header", "key-query"], vec!["token"]]);

    let upload = forge
        .groups()
        .flat_map(|group| group.methods())
        .find(|method| method.name().snake() == "upload")
        .unwrap();
    let inherited = upload.security().first().unwrap();
    let name = inherited.keys().next().unwrap();
    let scheme = forge.security_scheme(name);
    assert_eq!(name, "token");
    assert_eq!(scheme, Some(SecurityScheme::Http("Bearer")));
}

#[test]
fn determinism() {
    let first = files(&serde_json::from_str(SPEC).unwrap());
    let second = files(&serde_json::from_str(SPEC).unwrap());
    assert_eq!(first, second);
    assert_eq!(first.len(), 9);
    assert!(first["pyproject.toml"].contains("name = \"pet-store\"\nversion = \"1.2.3\""));
    assert_eq!(first["src/pet_store/py.typed"], "\n");
}

#[test]
fn identifiers_and_literals() {
    assert_eq!(package_name(""), "forge_sdk");
    assert_eq!(package_name("2-Factor API"), "sdk_2_factor_api");
    assert_eq!(package_name("class"), "class_");
    assert_eq!(package_name("typing"), "typing_sdk");
    assert_eq!(
        literal("abc\0\n\r\t\"\\日本語"),
        "\"abc\\u0000\\n\\r\\t\\\"\\\\日本語\""
    );
}
