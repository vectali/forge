//! The built-in Go SDK target. It generates one Go package, with a service
//! and operation file for each group so that all models can share a package.

mod file;
mod models;
mod operation;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

use crate::{Err, Forge, Group, Intersection, Method, Model, Name, Plugin};

pub use file::File;

/// Generates a Go 1.23 SDK from the Forge model.
pub struct Generator {
    module: String,
    package: String,
}

impl Default for Generator {
    fn default() -> Self {
        Self {
            module: "example.com/sdk".to_owned(),
            package: "sdk".to_owned(),
        }
    }
}

impl Generator {
    /// Sets the Go module import path and package identifier.
    pub fn new(module: impl Into<String>, package: impl Into<String>) -> Result<Self, Err> {
        let module = module.into();
        let package = package.into();
        if !valid_module(&module) {
            return Err(format!("invalid Go module path {module:?}").into());
        }
        if !valid_package(&package) {
            return Err(format!("invalid Go package name {package:?}").into());
        }
        Ok(Self { module, package })
    }
}

impl Plugin for Generator {
    type File = File;

    fn generate(&self, forge: &Forge) -> Result<impl Iterator<Item = File>, Err> {
        let mut files = vec![File::text("go.mod", format!("module {}\n\ngo 1.23.0\n", self.module))];
        let mut generator = Sdk::new(forge, &self.package);
        generator.runtime(forge.base_url.as_str(), &mut files);
        for group in forge.groups() {
            if let Some(file) = generator.operations(group) {
                files.push(file);
            }
        }
        for model in ordered_models(forge) {
            generator.model(model);
        }
        if !generator.models.is_empty() {
            files.push(generator.models_file());
        }
        files.sort_by(|a, b| crate::File::path(a).cmp(crate::File::path(b)));
        Ok(files.into_iter())
    }
}

fn valid_module(path: &str) -> bool {
    let parts: Vec<_> = path.split('/').collect();
    let first = parts[0];
    if !first.contains('.') || first.starts_with('-') || first.bytes().any(|b| b.is_ascii_uppercase()) {
        return false;
    }
    parts.iter().all(|part| {
        !part.is_empty()
            && !part.starts_with('.')
            && !part.ends_with('.')
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
            && !part.split('.').next().is_some_and(|stem| {
                let stem = stem.to_ascii_uppercase();
                matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                    || (stem.len() == 4
                        && (stem.starts_with("COM") || stem.starts_with("LPT"))
                        && stem.as_bytes()[3].is_ascii_digit())
            })
    }) && parts.last().is_some_and(|part| {
        let Some(version) = part.strip_prefix('v') else {
            return true;
        };
        if version.is_empty() || !version.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            return true;
        }
        parts.len() == 1 || (version.bytes().all(|b| b.is_ascii_digit()) && !version.starts_with('0') && version != "1")
    })
}

fn valid_package(name: &str) -> bool {
    !matches!(
        name,
        "" | "_"
            | "main"
            | "break"
            | "default"
            | "func"
            | "interface"
            | "select"
            | "case"
            | "defer"
            | "go"
            | "map"
            | "struct"
            | "chan"
            | "else"
            | "goto"
            | "package"
            | "switch"
            | "const"
            | "fallthrough"
            | "if"
            | "range"
            | "type"
            | "continue"
            | "for"
            | "import"
            | "return"
            | "var"
    ) && name
        .bytes()
        .enumerate()
        .all(|(i, b)| b.is_ascii_alphabetic() || b == b'_' || (i != 0 && b.is_ascii_digit()))
}

struct Sdk<'f, 'p> {
    package: &'p str,
    forge: &'f Forge,
    names: Names,
    group_names: HashMap<Group<'f>, GroupNames<'f>>,
    model_names: HashMap<Model<'f>, String>,
    models: BTreeMap<String, file::Source>,
    intersections: Vec<(Intersection<'f>, String)>,
}

struct GroupNames<'f> {
    service: String,
    field: String,
    file: String,
    methods: HashMap<Method<'f>, String>,
}

impl<'f, 'p> Sdk<'f, 'p> {
    fn new(forge: &'f Forge, package: &'p str) -> Self {
        let mut names = Names::reserved(&[
            "Client",
            "NewClient",
            "Option",
            "WithBaseURL",
            "WithHTTPClient",
            "WithTimeout",
            "WithHeader",
            "WithAPIKey",
            "WithCredential",
            "WithBearerToken",
            "WithBasicAuth",
            "WithRedirectPolicy",
            "APIError",
            "BinaryResponse",
            "RawRequest",
            "File",
            "NewFile",
            "Nullable",
            "Some",
            "Null",
            "Ptr",
        ]);
        let model_names = ordered_models(forge)
            .into_iter()
            .map(|model| (model, names.take(exported(model.name(), "Model"))))
            .collect();
        let mut fields = HashMap::new();
        let mut method_names = HashMap::new();
        for group in forge.groups() {
            let mut used = Names::default();
            for method in group.methods() {
                method_names.insert(method, used.take(exported(method.name(), "Call")));
            }
            for child in group.children() {
                let name = exported(child.name(), "Group");
                let field = if used.contains(&name) {
                    format!("{name}Service")
                } else {
                    name
                };
                fields.insert(child, used.take(field));
            }
        }
        let mut files = Names::default();
        let group_names = forge
            .groups()
            .map(|group| {
                let suffix = group.path().map(Name::snake).collect::<Vec<_>>().join("_");
                let path_name = group.path().map(|name| exported(name, "Group")).collect::<String>();
                let (service, field, file) = if group.parent().is_some() {
                    (
                        names.take(format!("{path_name}Service")),
                        fields.remove(&group).unwrap(),
                        format!("resource_{}_service.go", files.take(suffix)),
                    )
                } else {
                    ("Client".to_owned(), String::new(), "operations.go".to_owned())
                };
                let methods = group
                    .methods()
                    .map(|method| (method, method_names.remove(&method).unwrap()))
                    .collect();
                (
                    group,
                    GroupNames {
                        service,
                        field,
                        file,
                        methods,
                    },
                )
            })
            .collect();
        Self {
            package,
            forge,
            names,
            group_names,
            model_names,
            models: BTreeMap::new(),
            intersections: Vec::new(),
        }
    }

    fn runtime(&self, base: &str, files: &mut Vec<File>) {
        for (path, runtime) in [
            ("errors.go", include_str!("go/runtime/errors.go")),
            ("multipart.go", include_str!("go/runtime/multipart.go")),
            ("params.go", include_str!("go/runtime/params.go")),
            ("types.go", include_str!("go/runtime/types.go")),
        ] {
            files.push(File::runtime(path, self.package, runtime));
        }
        let mut client = include_str!("go/runtime/client.go").to_owned();
        let root = self.forge.groups().next().unwrap();
        self.service(root, &mut client);
        client
            .push_str("\n// NewClient creates a client with the API's default server URL and the supplied options.\n");
        client.push_str("func NewClient(options ...Option) (*Client, error) {\n");
        writeln!(client, "\tt, err := newTransport({}, options)", quote(base)).unwrap();
        client.push_str("\tif err != nil {\n\t\treturn nil, err\n\t}\n\treturn &Client{\n");
        self.service_literal(root, &mut client);
        client.push_str("\t}, nil\n}\n");
        files.push(File::runtime("client.go", self.package, &client));
    }

    fn service(&self, group: Group<'f>, out: &mut String) {
        let name = &self.group_names[&group].service;
        let summary = if group.parent().is_none() {
            "provides access to the API."
        } else {
            "provides access to this API resource."
        };
        write!(out, "\n// {name} {summary}\ntype {name} struct {{\n").unwrap();
        let mut fields = vec![file::Field::new("transport", "*transport")];
        for child in group.children() {
            let child = &self.group_names[&child];
            fields.push(file::Field::new(&child.field, format!("*{}", child.service)));
        }
        file::fields(out, &fields);
        out.push_str("}\n");
        if group.parent().is_some() {
            writeln!(out, "\nfunc new{name}(t *transport) *{name} {{\n\treturn &{name}{{").unwrap();
            self.service_literal(group, out);
            out.push_str("\t}\n}\n");
        }
    }

    fn service_literal(&self, group: Group<'f>, out: &mut String) {
        let width = group
            .children()
            .map(|child| self.group_names[&child].field.len())
            .fold("transport".len(), usize::max)
            + 1;
        writeln!(out, "\t\t{:width$} t,", "transport:").unwrap();
        for child in group.children() {
            let names = &self.group_names[&child];
            let field = format!("{}:", names.field);
            writeln!(out, "\t\t{field:width$} new{}(t),", names.service).unwrap();
        }
    }
}

fn ordered_models(forge: &Forge) -> Vec<Model<'_>> {
    let mut models: Vec<_> = forge.groups().flat_map(Group::models).collect();
    models.sort_by_key(|model| model.schema_name());
    models
}

#[derive(Default)]
struct Names(BTreeSet<String>);

impl Names {
    fn reserved(values: &[&str]) -> Self {
        Self(values.iter().map(|&name| name.to_owned()).collect())
    }

    fn contains(&self, name: &str) -> bool {
        self.0.contains(name)
    }

    fn take(&mut self, name: String) -> String {
        if self.0.insert(name.clone()) {
            return name;
        }
        for n in 2.. {
            let candidate = format!("{name}{n}");
            if self.0.insert(candidate.clone()) {
                return candidate;
            }
        }
        unreachable!()
    }
}

fn exported(name: &Name, fallback: &str) -> String {
    let mut result = String::new();
    for word in name.words() {
        let ascii: String = word.chars().filter(char::is_ascii_alphanumeric).collect();
        let Some(first) = ascii.as_bytes().first() else {
            continue;
        };
        if result.is_empty() && first.is_ascii_digit() {
            result.push_str(fallback);
        }
        match ascii.as_str() {
            "api" | "ascii" | "cpu" | "css" | "dns" | "eof" | "guid" | "html" | "http" | "https" | "id" | "ip"
            | "json" | "qps" | "ram" | "rpc" | "sdk" | "sha" | "sql" | "ssh" | "tcp" | "tls" | "ttl" | "udp" | "ui"
            | "uid" | "uri" | "url" | "utf8" | "uuid" | "xml" => result.push_str(&ascii.to_ascii_uppercase()),
            "ids" => result.push_str("IDs"),
            "urls" => result.push_str("URLs"),
            _ => {
                result.push(char::from(first.to_ascii_uppercase()));
                result.push_str(&ascii[1..]);
            }
        }
    }
    if result.is_empty() { fallback.to_owned() } else { result }
}

/// A Go interpreted string literal. Go uses `\\xNN` and `\\uNNNN`
/// escapes, unlike Rust's brace-delimited Unicode escapes.
fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{feff}' => out.push_str("\\ufeff"),
            ch if ch.is_control() => write!(out, "\\u{:04x}", u32::from(ch)).unwrap(),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}
