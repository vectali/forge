//! Generates a Ruby SDK gem from Forge's API model.

use std::collections::{BTreeMap, BTreeSet};

use crate::{Err, Forge, Group, Name, Plugin};

mod file;
mod models;
mod name;
mod operation;
#[cfg(test)]
mod tests;

pub use file::File;
use file::string;

/// Generates a Ruby SDK. If omitted, the gem name comes from the API title
/// and the module name from the gem name.
#[derive(Default)]
pub struct Generator {
    /// The gem and entry point name, such as `pet_store`.
    pub gem: Option<String>,
    /// The top-level Ruby module, such as `PetStore`.
    pub module: Option<String>,
}

impl Plugin for Generator {
    type File = File;

    fn generate(&self, forge: &Forge) -> Result<impl Iterator<Item = File>, Err> {
        let gem = self.gem.clone().unwrap_or_else(|| {
            let title = forge.description.lines().next().unwrap_or_default();
            let title = Name::new(title).snake();
            if valid_gem(&title) {
                title
            } else {
                String::from("api_sdk")
            }
        });
        if !valid_gem(&gem) {
            return Err("Ruby gem name must be unreserved, start with a lowercase ASCII letter, and contain only lowercase letters, digits, underscores or hyphens".into());
        }
        let module = self.module.clone().unwrap_or_else(|| name::constant(&Name::new(&gem)));
        if !module.starts_with(|ch: char| ch.is_ascii_uppercase())
            || !module.bytes().all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
            || CORE_CONSTANTS.contains(&module.as_str())
        {
            return Err("Ruby module name must be an unreserved top-level Ruby constant (for example PetStore)".into());
        }
        let mut sdk = Sdk {
            gem,
            module,
            files: BTreeMap::new(),
            names: RUNTIME_CONSTANTS.iter().map(|name| (*name).to_owned()).collect(),
            paths: BTreeSet::new(),
            models: BTreeMap::new(),
        };
        let mut models: Vec<_> = forge.groups().flat_map(Group::models).collect();
        models.sort_by_key(|model| model.schema_name());
        for model in &models {
            let name = sdk.reserve(group_prefix(model.group()) + &name::constant(model.name()));
            sdk.models.insert(model.schema_name(), name);
        }
        for model in models {
            let name = sdk.models[model.schema_name()].clone();
            sdk.model(&name, model.ty(), model.description());
        }
        sdk.client(forge);
        sdk.runtime();
        sdk.gem(forge);
        Ok(sdk.files.into_values())
    }
}

struct Sdk<'f> {
    gem: String,
    module: String,
    files: BTreeMap<String, File>,
    names: BTreeSet<String>,
    paths: BTreeSet<String>,
    models: BTreeMap<&'f str, String>,
}

impl Sdk<'_> {
    fn reserve(&mut self, base: String) -> String {
        let mut candidate = name::take(&mut self.names, base.clone(), "");
        while !self.paths.insert(name::file(&candidate)) {
            candidate = name::take(&mut self.names, base.clone(), "");
        }
        candidate
    }

    fn qualified(&self, name: &str) -> String {
        format!("::{}::{name}", self.module)
    }

    fn source(&self, path: &str) -> File {
        File::new(format!("lib/{}/{path}.rb", self.gem))
    }

    fn add(&mut self, path: String, file: File) {
        assert!(self.files.insert(path, file).is_none());
    }

    fn runtime(&mut self) {
        use crate::plugin::File as _;
        for (path, requires, source) in RUNTIME {
            let mut file = self.source(path);
            for library in *requires {
                file.line(format_args!("require {}", string(library)));
            }
            if !requires.is_empty() {
                file.blank();
            }
            file.block(format_args!("module {}", self.module), |file| file.source(source));
            self.add(file.path().to_owned(), file);
        }
    }

    fn gem(&mut self, forge: &Forge) {
        let path = format!("{}.gemspec", self.gem);
        let mut gemspec = File::new(path.clone());
        let title = forge
            .description
            .lines()
            .next()
            .filter(|title| !title.is_empty())
            .unwrap_or(&self.gem);
        let version = gem_version(&forge.version);
        gemspec.block("Gem::Specification.new do |spec|", |file| {
            file.line(format_args!("spec.name = {}", string(&self.gem)));
            file.line(format_args!("spec.version = {}", string(&version)));
            file.line(format_args!("spec.summary = {}", string(title)));
            file.line(r#"spec.authors = ["SDK maintainers"]"#);
            file.line(r#"spec.required_ruby_version = ">= 3.1""#);
            file.line(r#"spec.files = Dir.glob("lib/**/*.rb", base: __dir__).sort"#);
            file.line(r#"spec.require_paths = ["lib"]"#);
        });
        self.add(path, gemspec);

        let path = format!("lib/{}.rb", self.gem);
        let mut entry = File::new(path.clone());
        // Codec precedes the models and requests that use it when they load.
        // Model references resolve lazily so model files can load in any order.
        for require in self
            .files
            .keys()
            .filter_map(|path| path.strip_prefix("lib/")?.strip_suffix(".rb"))
        {
            entry.line(format_args!("require_relative {}", string(require)));
        }
        self.add(path, entry);
    }
}

fn group_prefix(group: Group<'_>) -> String {
    group.path().map(name::constant).collect()
}

fn valid_gem(name: &str) -> bool {
    name.starts_with(|ch: char| ch.is_ascii_lowercase())
        && ![
            "json",
            "openssl",
            "securerandom",
            "socket",
            "stringio",
            "timeout",
            "uri",
        ]
        .contains(&name)
        && name
            .bytes()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, b'_' | b'-'))
}

fn gem_version(version: &str) -> String {
    let version = version.trim().strip_prefix('v').unwrap_or(version.trim());
    let version = version.split_once('+').map_or(version, |(version, _)| version);
    let valid = version.starts_with(|ch: char| ch.is_ascii_digit())
        && version
            .split(['.', '-'])
            .all(|part| !part.is_empty() && part.bytes().all(|ch| ch.is_ascii_alphanumeric()));
    if valid {
        version.to_owned()
    } else {
        String::from("0.1.0")
    }
}

const RUNTIME: &[(&str, &[&str], &str)] = &[
    ("binary_response", &[], include_str!("ruby/runtime/binary_response.rb")),
    ("codec", &[], include_str!("ruby/runtime/codec.rb")),
    ("errors", &[], include_str!("ruby/runtime/errors.rb")),
    (
        "file_upload",
        &["securerandom", "stringio"],
        include_str!("ruby/runtime/file_upload.rb"),
    ),
    (
        "transport",
        &["json", "net/http", "uri"],
        include_str!("ruby/runtime/transport.rb"),
    ),
];
const RUNTIME_CONSTANTS: &[&str] = &[
    "ApiError",
    "BinaryResponse",
    "Client",
    "Codec",
    "DecodeError",
    "FileUpload",
    "Multipart",
    "RateLimitError",
    "Transport",
    "TransportError",
    "UNSET",
];
// A top-level module reopens an existing constant. In particular these
// names would shadow Ruby's own classes or the libraries the SDK requires.
const CORE_CONSTANTS: &[&str] = &[
    "Array",
    "BasicObject",
    "Class",
    "Encoding",
    "Exception",
    "FalseClass",
    "File",
    "Float",
    "Hash",
    "IO",
    "Integer",
    "JSON",
    "Kernel",
    "Marshal",
    "Module",
    "Net",
    "NilClass",
    "Numeric",
    "Object",
    "Process",
    "Random",
    "Range",
    "Regexp",
    "RubyVM",
    "SecureRandom",
    "StandardError",
    "String",
    "StringIO",
    "Symbol",
    "Thread",
    "Time",
    "TrueClass",
    "URI",
];
