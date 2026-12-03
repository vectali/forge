//! Generates a .NET SDK from Forge's model.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

use crate::{Err, Forge, Group, Model, Plugin};

mod file;
mod models;
mod names;
mod operation;
#[cfg(test)]
mod tests;

use file::{Source, literal};
use names::Names;

/// Generates a .NET 8 SDK with the given NuGet package ID and root namespace.
pub struct Generator {
    package: String,
    namespace: String,
}

impl Generator {
    /// Validates the package ID and namespace before generating any files.
    /// The namespace defaults to the package ID when it is a C# namespace.
    pub fn new(package: String, namespace: Option<String>) -> Result<Self, Err> {
        if !names::valid_package(&package) {
            return Err(format!("invalid C# package ID {package:?}").into());
        }
        let namespace = namespace.unwrap_or_else(|| {
            if names::valid_namespace(&package) {
                package.clone()
            } else {
                names::identifier(&crate::Name::new(&package))
            }
        });
        if !names::valid_namespace(&namespace) {
            return Err(format!("invalid C# namespace {namespace:?}").into());
        }
        Ok(Self { package, namespace })
    }
}

/// A project or source file in the SDK.
pub struct File {
    path: String,
    content: String,
}

impl crate::File for File {
    fn path(&self) -> &str {
        &self.path
    }

    fn content(&self) -> Result<Cow<'_, [u8]>, Err> {
        Ok(Cow::Borrowed(self.content.as_bytes()))
    }
}

impl Plugin for Generator {
    type File = File;

    fn generate(&self, forge: &Forge) -> Result<impl Iterator<Item = File>, Err> {
        let mut sdk = Sdk {
            namespace: &self.namespace,
            names: Names::types(),
            model_names: HashMap::new(),
            group_names: HashMap::new(),
            files: BTreeMap::new(),
        };
        let groups: Vec<_> = forge.groups().collect();
        for group in &groups {
            if group.parent().is_some() {
                let name = group.path().map(names::identifier).collect::<String>();
                let name = sdk.names.take(&format!("{name}Client"));
                sdk.group_names.insert(*group, name);
            }
        }
        let mut models: Vec<_> = groups.iter().flat_map(|group| group.models()).collect();
        models.sort_by_key(|model| model.schema_name());
        for &model in models.iter().filter(|model| models::model_declaration(**model)) {
            sdk.model_names
                .insert(model, sdk.names.take(&names::identifier(model.name())));
        }
        for model in models {
            sdk.model(model);
        }
        for group in groups {
            sdk.group(group);
        }
        for (path, template) in RUNTIME {
            let source = template.replace("namespace ForgeSdk;", &format!("namespace {};", self.namespace));
            let source = if *path == "ClientOptions.cs" {
                source.replace("/* base URL */ null", &literal(&forge.base_url))
            } else {
                source
            };
            sdk.files.insert((*path).into(), format!("{}{source}", file::PREAMBLE));
        }
        sdk.files.insert(
            format!("{}.csproj", self.package),
            format!(
                "<Project Sdk=\"Microsoft.NET.Sdk\">\n  <PropertyGroup>\n    <TargetFramework>net8.0</TargetFramework>\n    <Nullable>enable</Nullable>\n    <RootNamespace>{}</RootNamespace>\n    <PackageId>{}</PackageId>\n  </PropertyGroup>\n</Project>\n",
                self.namespace, self.package,
            ),
        );
        Ok(sdk.files.into_iter().map(|(path, content)| File { path, content }))
    }
}

struct Sdk<'f, 'a> {
    namespace: &'a str,
    names: Names,
    model_names: HashMap<Model<'f>, String>,
    group_names: HashMap<Group<'f>, String>,
    files: BTreeMap<String, String>,
}

impl Sdk<'_, '_> {
    fn source(&self, imports: &[&str]) -> Source {
        Source::new(self.namespace, imports)
    }

    fn add(&mut self, directory: &str, name: &str, source: Source) {
        let path = if directory.is_empty() {
            format!("{name}.cs")
        } else {
            format!("{directory}/{name}.cs")
        };
        self.files.insert(path, source.finish());
    }
}

const RUNTIME: &[(&str, &str)] = &[
    ("ApiException.cs", include_str!("csharp/runtime/ApiException.cs")),
    ("BinaryResponse.cs", include_str!("csharp/runtime/BinaryResponse.cs")),
    ("ClientOptions.cs", include_str!("csharp/runtime/ClientOptions.cs")),
    ("FileUpload.cs", include_str!("csharp/runtime/FileUpload.cs")),
    ("Optional.cs", include_str!("csharp/runtime/Optional.cs")),
    ("Serialization.cs", include_str!("csharp/runtime/Serialization.cs")),
    ("Transport.cs", include_str!("csharp/runtime/Transport.cs")),
    ("Wire.cs", include_str!("csharp/runtime/Wire.cs")),
];
