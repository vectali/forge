use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::{File, Forge, Plugin, write};

use super::Generator;

const SPEC: &str = include_str!("fixtures/documents.json");
const JAVA_ROOT: &str = "src/main/java/example/sdk";

fn generator() -> Generator {
    Generator {
        group: "example".into(),
        artifact: "documents-client".into(),
        package: "example.sdk".into(),
    }
}

fn sources(forge: &Forge) -> BTreeMap<String, String> {
    let mut previous = String::new();
    generator()
        .generate(forge)
        .unwrap()
        .map(|file| {
            assert!(previous.as_str() < file.path());
            previous = file.path().to_owned();
            (
                previous.clone(),
                String::from_utf8(file.content().unwrap().into_owned()).unwrap(),
            )
        })
        .collect()
}

#[test]
fn generated_sources() {
    let forge: Forge = serde_json::from_str(SPEC).unwrap();
    let files = sources(&forge);
    let at = |path| files[&format!("{JAVA_ROOT}/{path}")].as_str();

    assert_eq!(
        at("models/DocumentState.java"),
        include_str!("fixtures/DocumentState.java")
    );
    assert_eq!(
        at("requests/DocumentsUploadRequest.java"),
        include_str!("fixtures/DocumentsUploadRequest.java")
    );
    let document = at("models/Document.java");
    assert!(document.contains("public boolean hasNote()"));
    assert!(document.contains("Json.nullable(value0Nullable, Json::string)"));
    assert!(document.contains("public List<Document> related()"));
    assert!(document.contains("public Map<String, String> attributes()"));
    assert!(at("models/DocumentSource.java").contains("\"remote\".equals(tag)"));
    assert!(at("models/DocumentRevision.java").contains("public Optional<Long> asLong()"));
    let client = at("Client.java");
    assert!(client.contains("multipart.add(\"file\", request.file());"));
    assert!(client.contains("public BinaryResponse upload("));
    assert!(client.contains("Problem::fromJson"));
    assert!(client.contains("if (status / 100 == 4)"));
    assert!(client.contains("public Health health()"));
    assert!(files["pom.xml"].contains("<maven.compiler.release>11</maven.compiler.release>"));
    assert!(!files["pom.xml"].contains("<dependencies>"));
    assert_eq!(files, sources(&forge));
    let reparsed: Forge = serde_json::from_str(SPEC).unwrap();
    assert_eq!(files, sources(&reparsed));
    let mut reordered: serde_json::Value = serde_json::from_str(SPEC).unwrap();
    reverse_objects(&mut reordered);
    let reordered: Forge = serde_json::from_value(reordered).unwrap();
    assert_eq!(files, sources(&reordered));
}

fn reverse_objects(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(entries) => {
            let entries_in_order: Vec<_> = std::mem::take(entries).into_iter().collect();
            for (key, mut entry) in entries_in_order.into_iter().rev() {
                reverse_objects(&mut entry);
                entries.insert(key, entry);
            }
        }
        serde_json::Value::Array(entries) => entries.iter_mut().for_each(reverse_objects),
        _ => {}
    }
}

#[test]
fn configuration_is_validated() {
    let invalid = Generator {
        package: "example/../escape".into(),
        ..Generator::default()
    };
    assert!(invalid.generate(&Forge::default()).is_err());
    let invalid = Generator {
        package: "example.class".into(),
        ..Generator::default()
    };
    assert!(invalid.generate(&Forge::default()).is_err());
    let invalid = Generator {
        artifact: "../escape".into(),
        ..Generator::default()
    };
    assert!(invalid.generate(&Forge::default()).is_err());
}

#[test]
fn loopback() {
    let Ok(version) = Command::new("javac").arg("-version").output() else {
        eprintln!("Skipping the Java SDK loopback test: javac is unavailable");
        return;
    };
    if !version.status.success() {
        eprintln!("Skipping the Java SDK loopback test: javac is unavailable");
        return;
    }

    let dir = TempDir::new();
    let forge: Forge = serde_json::from_str(SPEC).unwrap();
    let files: Vec<_> = generator().generate(&forge).unwrap().collect();
    let paths: Vec<_> = files
        .iter()
        .map(|file| file.path())
        .filter(|path| path.ends_with(".java"))
        .map(|path| dir.0.join(path))
        .collect();
    write(&dir.0, files).unwrap();
    let test = dir.0.join("Loopback.java");
    fs::write(&test, include_str!("fixtures/Loopback.java")).unwrap();
    let classes = dir.0.join("classes");
    check(
        Command::new("javac")
            .args(["--release", "11", "-Xlint:all", "-Werror", "-d"])
            .arg(&classes)
            .args(paths)
            .arg(test)
            .output()
            .unwrap(),
    );
    check(
        Command::new("java")
            .arg("-cp")
            .arg(classes)
            .arg("example.sdk.Loopback")
            .output()
            .unwrap(),
    );
}

fn check(result: Output) {
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "forge-java-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(err) => panic!("{}: {err}", path.display()),
            }
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
