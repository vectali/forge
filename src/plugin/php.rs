//! Generates a PHP SDK from Forge's API model.

use std::collections::HashSet;

use crate::{Err, Forge, Name, Plugin};

mod file;
mod models;
mod operations;
#[cfg(test)]
mod tests;

pub use file::PackageFile;

use file::{path, preamble};

/// Generates a Composer package with a PHP 8.2 client.
pub struct Generator {
    package: String,
    namespace: String,
}

impl Generator {
    /// Configures the Composer package name and PSR-4 namespace.
    ///
    /// When `namespace` is absent, the vendor and package names form the
    /// namespace, such as `Acme\PetStore` for `acme/pet-store`.
    pub fn new(package: &str, namespace: Option<&str>) -> Result<Self, Err> {
        let valid_part = |s: &str| {
            let word = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
            let separator = |b| matches!(b, b'-' | b'_' | b'.');
            s.bytes().next().is_some_and(word)
                && s.bytes().last().is_some_and(word)
                && s.bytes().all(|b| word(b) || separator(b))
                && !s
                    .as_bytes()
                    .windows(2)
                    .any(|pair| separator(pair[0]) && separator(pair[1]) && (pair[0] != pair[1] || pair[0] == b'.'))
        };
        let Some((vendor, name)) = package.split_once('/').filter(|(a, b)| valid_part(a) && valid_part(b)) else {
            return Err("PHP package must be a lowercase Composer name in vendor/package form".into());
        };
        let namespace = namespace.map_or_else(
            || {
                format!(
                    "{}\\{}",
                    class_name(Name::new(vendor).pascal()),
                    class_name(Name::new(name).pascal())
                )
            },
            str::to_owned,
        );
        if !namespace.split('\\').all(valid_namespace_part) {
            return Err("PHP namespace must consist of PHP identifiers separated by backslashes".into());
        }
        Ok(Self {
            package: package.to_owned(),
            namespace,
        })
    }

    fn composer(&self) -> PackageFile {
        let namespace = self.namespace.replace('\\', "\\\\");
        let name = &self.package;
        PackageFile {
            path: "composer.json".into(),
            source: format!(
                r#"{{
    "name": "{name}",
    "description": "Generated PHP SDK",
    "type": "library",
    "require": {{
        "php": ">=8.2",
        "ext-curl": "*",
        "ext-json": "*"
    }},
    "autoload": {{
        "psr-4": {{
            "{namespace}\\": "src/"
        }}
    }}
}}
"#
            ),
        }
    }
}

impl Default for Generator {
    fn default() -> Self {
        Self {
            package: "forge/sdk".into(),
            namespace: "Forge\\Sdk".into(),
        }
    }
}

impl Plugin for Generator {
    type File = PackageFile;

    fn generate(&self, forge: &Forge) -> Result<impl Iterator<Item = Self::File>, Err> {
        let mut files = vec![self.composer()];
        let mut names = Names::default();
        names.take("Client".into());
        names.take("ClientOptions".into());
        files.push(PackageFile {
            path: path("", "ClientOptions"),
            source: preamble(&self.namespace, "")
                + &include_str!("php/runtime/ClientOptions.php")
                    .replace("__BASE_URL__", &file::literal(&forge.base_url)),
        });
        for &(module, name, source) in RUNTIME {
            names.take(name.into());
            files.push(PackageFile {
                path: path(module, name),
                source: preamble(&self.namespace, module) + &source.replace("__NAMESPACE__", &self.namespace),
            });
        }
        let mut models = models::Models::new(&self.namespace, names, forge);
        operations::generate(forge, &mut models, &mut files)?;
        files.extend(models.files);
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(files.into_iter())
    }
}

#[derive(Default)]
struct Names(HashSet<String>);

impl Names {
    fn take(&mut self, name: String) -> String {
        let mut candidate = name.clone();
        let mut number = 2;
        while !self.0.insert(candidate.to_ascii_lowercase()) {
            candidate = format!("{name}{number}");
            number += 1;
        }
        candidate
    }
}

fn class_name(mut name: String) -> String {
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) || reserved(&name) {
        name.insert(0, '_');
    }
    name
}

fn member_name(name: String) -> String {
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) || name == "this" {
        format!("_{name}")
    } else {
        name
    }
}

fn valid_namespace_part(part: &str) -> bool {
    let mut bytes = part.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !reserved(part)
}

fn reserved(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "abstract"
            | "and"
            | "array"
            | "as"
            | "bool"
            | "break"
            | "callable"
            | "case"
            | "catch"
            | "class"
            | "clone"
            | "const"
            | "continue"
            | "declare"
            | "default"
            | "die"
            | "do"
            | "echo"
            | "else"
            | "elseif"
            | "empty"
            | "enddeclare"
            | "endfor"
            | "endforeach"
            | "endif"
            | "endswitch"
            | "endwhile"
            | "enum"
            | "eval"
            | "exit"
            | "extends"
            | "false"
            | "final"
            | "finally"
            | "float"
            | "fn"
            | "for"
            | "foreach"
            | "function"
            | "global"
            | "goto"
            | "if"
            | "implements"
            | "include"
            | "include_once"
            | "instanceof"
            | "insteadof"
            | "int"
            | "interface"
            | "isset"
            | "iterable"
            | "list"
            | "match"
            | "mixed"
            | "namespace"
            | "never"
            | "new"
            | "null"
            | "object"
            | "or"
            | "parent"
            | "print"
            | "private"
            | "protected"
            | "public"
            | "readonly"
            | "require"
            | "require_once"
            | "return"
            | "self"
            | "static"
            | "string"
            | "switch"
            | "throw"
            | "trait"
            | "true"
            | "try"
            | "unset"
            | "use"
            | "var"
            | "void"
            | "while"
            | "xor"
            | "yield"
            | "__halt_compiler"
    )
}

const RUNTIME: &[(&str, &str, &str)] = &[
    ("", "ApiException", include_str!("php/runtime/ApiException.php")),
    ("", "BasicAuth", include_str!("php/runtime/BasicAuth.php")),
    ("", "BinaryResponse", include_str!("php/runtime/BinaryResponse.php")),
    ("", "ClientException", include_str!("php/runtime/ClientException.php")),
    ("", "Omitted", include_str!("php/runtime/Omitted.php")),
    (
        "",
        "RateLimitException",
        include_str!("php/runtime/RateLimitException.php"),
    ),
    ("", "ServerException", include_str!("php/runtime/ServerException.php")),
    (
        "",
        "TransportException",
        include_str!("php/runtime/TransportException.php"),
    ),
    (
        "",
        "UnexpectedResponseException",
        include_str!("php/runtime/UnexpectedResponseException.php"),
    ),
    ("", "Upload", include_str!("php/runtime/Upload.php")),
    ("Internal", "Codec", include_str!("php/runtime/Internal/Codec.php")),
    (
        "Internal",
        "Multipart",
        include_str!("php/runtime/Internal/Multipart.php"),
    ),
    (
        "Internal",
        "Transport",
        include_str!("php/runtime/Internal/Transport.php"),
    ),
];
