use std::collections::BTreeMap;

use serde_json::Value;

use super::Generator;
use crate::{File, Forge, Location, Plugin, SecurityScheme};

const FIXTURE: &str = include_str!("../../../tests/php/openapi.json");
const SNAPSHOT: &[&str] = &[
    "composer.json",
    "src/Models/Format.php",
    "src/Models/Pet.php",
    "src/Requests/PetsPhotosUploadRequest.php",
    "src/Resources/PetsPhotosResource.php",
];

fn generate(generator: &Generator, forge: &Forge) -> BTreeMap<String, String> {
    let mut previous = String::new();
    generator
        .generate(forge)
        .unwrap()
        .map(|file| {
            let path = file.path().to_owned();
            assert!(previous < path, "files out of order: {previous}, {path}");
            previous = path.clone();
            (path, String::from_utf8(file.content().unwrap().into_owned()).unwrap())
        })
        .collect()
}

#[test]
fn composer_configuration() {
    for name in [
        "Acme/pets",
        "pets",
        "a/b/c",
        "-a/b",
        "a/b?",
        "a/b\n",
        "a/b..c",
        "a/b.-c",
    ] {
        assert!(Generator::new(name, None).is_err(), "{name:?}");
    }
    for namespace in ["", "8Bad", "Example\\\\Pets", "Example\\", "Pets; echo 'bad'", "string"] {
        assert!(
            Generator::new("example/pets", Some(namespace)).is_err(),
            "{namespace:?}"
        );
    }
    let generator = Generator::new("example/pet-store", None).unwrap();
    let files = generate(&generator, &Forge::default());
    let composer: Value = serde_json::from_str(&files["composer.json"]).unwrap();
    assert_eq!(composer["name"], "example/pet-store");
    assert_eq!(composer["autoload"]["psr-4"]["Example\\PetStore\\"], "src/");
    assert_eq!(composer["require"]["php"], ">=8.2");
    assert_eq!(composer["require"]["ext-curl"], "*");
    assert!(files["src/Client.php"].contains("namespace Example\\PetStore;"));
}

#[test]
fn php_sdk_snapshot() {
    let forge: Forge = serde_json::from_str(FIXTURE).unwrap();
    let generator = Generator::new("example/pets", Some("Example\\Pets")).unwrap();
    let files = generate(&generator, &forge);
    let output: String = SNAPSHOT
        .iter()
        .map(|path| format!("--- {path}\n{}", files[*path]))
        .collect();
    assert_eq!(output, include_str!("../../../tests/php/sdk.snap"));

    let client = &files["src/Client.php"];
    assert!(client.contains("201 => Codec::response("));
    assert!(client.contains("default => $response,"));
    assert!(client.contains("public function health(HealthRequest $request = new HealthRequest()): void"));
    assert!(files["src/Models/PetInput.php"].contains("class PetInput"));
    assert!(!files["src/Models/PetInput.php"].contains("public int $id"));
    assert!(files["src/RateLimitException.php"].contains("extends ClientException"));
    assert!(files["src/Internal/Transport.php"].contains("CURLOPT_FOLLOWLOCATION => false"));
    assert!(files["src/Internal/Transport.php"].contains("$status === 429 => new RateLimitException"));
}

#[test]
fn deterministic_across_object_key_order() {
    fn reverse_keys(value: Value) -> Value {
        match value {
            Value::Object(object) => Value::Object(
                object
                    .into_iter()
                    .rev()
                    .map(|(key, value)| (key, reverse_keys(value)))
                    .collect(),
            ),
            Value::Array(values) => Value::Array(values.into_iter().map(reverse_keys).collect()),
            value => value,
        }
    }

    let original: Value = serde_json::from_str(FIXTURE).unwrap();
    let reversed = reverse_keys(original.clone());
    let generator = Generator::default();
    let first = serde_json::from_value(original).unwrap();
    let second = serde_json::from_value(reversed).unwrap();
    assert_eq!(generate(&generator, &first), generate(&generator, &second));
}

#[test]
fn parsed_parameters_and_security() {
    let forge: Forge = serde_json::from_str(FIXTURE).unwrap();
    let methods: BTreeMap<_, _> = forge
        .groups()
        .flat_map(|group| group.methods())
        .map(|method| (method.name().camel(), method))
        .collect();
    assert_eq!(
        forge.security_scheme("headerRef"),
        Some(SecurityScheme::ApiKey {
            name: "X-Key",
            location: "header"
        })
    );
    assert_eq!(methods["get"].security(), forge.security());
    assert!(methods["health"].security().is_empty());
    assert_eq!(methods["alternate"].security().len(), 3);
    assert_eq!(
        methods["upload"]
            .parameters()
            .map(|(field, location)| (field.wire_name(), location))
            .collect::<Vec<_>>(),
        [("pet_id", Location::Path)],
    );
    assert!(methods["submit"].parameters().next().is_none());
}
