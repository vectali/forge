use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::plugin::File as _;
use crate::{Body, Content, Field, Forge, Group, Location, Method, Response, Type};

use super::file::{File, string};
use super::models::{self, Property};
use super::{Sdk, group_prefix, name};

impl Sdk<'_> {
    pub(super) fn client(&mut self, forge: &Forge) {
        let mut file = self.source("client");
        let scope = self.module.clone();
        let root = forge.groups().next().unwrap();
        file.block(format_args!("module {scope}"), |file| {
            file.block("class Client", |file| {
                let base = if forge.base_url.starts_with("https://") || forge.base_url.starts_with("http://") {
                    format!(" {}", string(&forge.base_url))
                } else {
                    String::new()
                };
                file.line("def initialize(");
                file.line(format_args!(
                    "  base_url:{base}, bearer_token: nil, api_key: nil, api_key_header: nil,"
                ));
                file.line("  default_headers: {}, timeout: 30, allow_redirects: false");
                file.line(")");
                file.line(format_args!("  @__transport = {}.new(", self.qualified("Transport")));
                file.line("    base_url: base_url, bearer_token: bearer_token, api_key: api_key,");
                file.line("    api_key_header: api_key_header, default_headers: default_headers,");
                file.line("    timeout: timeout, allow_redirects: allow_redirects");
                file.line("  )");
                file.line("end");
                self.group(file, root);
            });
        });
        self.add(file.path().to_owned(), file);
    }

    fn group(&mut self, file: &mut File, group: Group<'_>) {
        let mut taken = BTreeSet::new();
        let mut methods: Vec<_> = group.methods().collect();
        methods.sort_by_key(|method| (method.name(), method.path(), method.http_method().as_str()));
        for method in methods {
            let name = name::take(&mut taken, name::snake(method.name()), "_");
            let request = self.operation(method);
            file.blank();
            file.doc(method.description());
            file.block(format_args!("def {name}(request = nil, **kwargs)"), |file| {
                file.line(format_args!(
                    "@__transport.call({}, request, kwargs)",
                    self.qualified(&request)
                ));
            });
        }

        let mut group_classes = BTreeSet::new();
        for child in group.children() {
            let base = name::snake(child.name());
            let accessor = if taken.contains(&base) {
                format!("{base}_group")
            } else {
                base
            };
            let accessor = name::take(&mut taken, accessor, "_");
            let class = name::take(&mut group_classes, name::constant(child.name()), "");
            file.blank();
            file.doc(child.description());
            file.block(format_args!("def {accessor}"), |file| {
                file.line(format_args!("@__group_{accessor} ||= {class}.new(@__transport)"));
            });
            file.blank();
            file.block(format_args!("class {class}"), |file| {
                file.block("def initialize(transport)", |file| {
                    file.line("@__transport = transport")
                });
                self.group(file, child);
            });
        }
    }

    fn operation(&mut self, method: Method<'_>) -> String {
        let hint = group_prefix(method.group()) + &name::constant(method.name());
        let request = self.reserve(format!("{hint}Request"));
        let mut file = self.source(&format!("requests/{}", name::file(&request)));
        let mut operation = String::new();
        let mut taken = BTreeSet::new();
        let mut properties = Vec::new();

        writeln!(operation, "OPERATION = Codec.immutable({{").unwrap();
        writeln!(operation, "  method: {},", string(method.http_method().as_str())).unwrap();
        writeln!(operation, "  path: {},", string(method.path())).unwrap();

        let mut params = Vec::new();
        let mut query = Vec::new();
        let mut headers = Vec::new();
        let (required, optional): (Vec<_>, Vec<_>) = parameters(method)
            .into_iter()
            .partition(|(field, location)| location.is_some() && field.is_required());
        let required = required
            .into_iter()
            .map(|(field, location)| (field, location, self.parameter(&hint, field, &mut taken)))
            .collect::<Vec<_>>();
        let mut body_options = String::new();
        if let Some(body) = method.body().filter(|body| body.contents().len() > 0) {
            self.body(&mut body_options, &mut properties, &mut taken, body, &hint);
        }
        let optional = optional
            .into_iter()
            .map(|(field, location)| (field, location, self.parameter(&hint, field, &mut taken)));
        for (field, location, prop) in required.into_iter().chain(optional) {
            let name = &prop.name;
            let wire = string(field.wire_name());
            match location {
                Some(Location::Path) => params.push(format!("{wire} => :{name}")),
                Some(Location::Query { exploded }) => query.push(format!("{name}: [{wire}, {exploded}]")),
                None => headers.push(format!("{name}: {wire}")),
            }
            properties.push(prop);
        }
        for (key, mut entries) in [("path_params", params), ("query", query), ("headers", headers)] {
            if !entries.is_empty() {
                entries.sort();
                writeln!(operation, "  {key}: {{ {} }},", entries.join(", ")).unwrap();
            }
        }

        operation.push_str(&body_options);
        self.responses(&mut operation, "responses", method.responses(), &hint);
        self.responses(&mut operation, "errors", method.errors(), &hint);
        operation.push_str("})");

        properties.sort_by(|a, b| a.name.cmp(&b.name));
        file.block(format_args!("module {}", self.module), |file| {
            models::record(file, &request, &properties, None, Some(&operation));
        });
        self.add(file.path().to_owned(), file);
        request
    }

    fn parameter(&mut self, hint: &str, field: Field<'_>, taken: &mut BTreeSet<String>) -> Property {
        let name = name::take(taken, name::snake(field.name()), "_");
        Property {
            wire: name.clone(),
            name,
            schema: self.schema(field.ty(), &format!("{hint}{}", name::constant(field.name()))),
            description: field.description().to_owned(),
            required: field.is_required(),
            read_only: false,
            sensitive: field.is_sensitive(),
        }
    }

    fn body(
        &mut self,
        operation: &mut String,
        properties: &mut Vec<Property>,
        taken: &mut BTreeSet<String>,
        body: Body<'_>,
        hint: &str,
    ) {
        let contents: Vec<_> = body.contents().collect();
        let primary = body
            .json()
            .or_else(|| {
                contents
                    .iter()
                    .copied()
                    .find(|content| media_type(*content) == "multipart/form-data")
            })
            .unwrap_or(contents[0]);
        writeln!(operation, "  body: {{").unwrap();
        let flat =
            if contents.len() == 1 && body.is_required() && matches!(body_kind(primary), "json" | "multipart" | "form")
            {
                models::object_shape(primary.ty())
                    .filter(|shape| {
                        shape.extra.is_empty()
                            && shape
                                .fields
                                .values()
                                .any(|fields| fields.iter().all(|field| !field.is_read_only()))
                            && shape
                                .fields
                                .values()
                                .all(|fields| !taken.contains(&name::snake(fields[0].name())))
                    })
                    .map(|shape| shape.fields)
            } else {
                None
            };
        let mut primary_schema = String::from(":unknown");
        if let Some(flat) = flat {
            let mut fields = Vec::new();
            for mut prop in self.properties(hint, flat) {
                if prop.read_only {
                    continue;
                }
                prop.name = name::take(taken, prop.name, "_");
                fields.push(format!("{}: [{}, {}]", prop.name, string(&prop.wire), prop.schema));
                prop.wire.clone_from(&prop.name);
                properties.push(prop);
            }
            writeln!(operation, "    fields: {{ {} }},", fields.join(", ")).unwrap();
        } else {
            if contents.len() == 1 {
                primary_schema = self.schema(primary.ty(), &format!("{hint}Body"));
            }
            let name = name::take(taken, String::from("body"), "_");
            writeln!(operation, "    parameter: :{name},").unwrap();
            properties.push(Property {
                wire: name.clone(),
                name,
                schema: primary_schema.clone(),
                description: body.description().to_owned(),
                required: body.is_required(),
                read_only: false,
                sensitive: false,
            });
        }
        if contents.len() > 1 {
            let name = name::take(taken, String::from("content_type"), "_");
            writeln!(operation, "    content_type: :{name},").unwrap();
            properties.push(Property {
                wire: name.clone(),
                name,
                schema: String::from(":string"),
                description: String::from("The media type to use for the request body."),
                required: false,
                read_only: false,
                sensitive: false,
            });
        }
        writeln!(operation, "    default: {},", string(primary.media_type())).unwrap();
        writeln!(operation, "    media: {{").unwrap();
        for content in &contents {
            let schema = if contents.len() == 1 {
                primary_schema.clone()
            } else {
                let suffix = name::constant(&crate::Name::new(content.media_type()));
                self.schema(content.ty(), &format!("{hint}Body{suffix}"))
            };
            writeln!(
                operation,
                "      {} => [:{}, {schema}],",
                string(content.media_type()),
                body_kind(*content)
            )
            .unwrap();
        }
        writeln!(operation, "    }}\n  }},").unwrap();
    }

    fn responses<'f>(
        &mut self,
        operation: &mut String,
        key: &str,
        responses: impl Iterator<Item = Response<'f>>,
        hint: &str,
    ) {
        let responses: BTreeMap<_, _> = responses.map(|response| (response.status(), response)).collect();
        if responses.is_empty() {
            return;
        }
        let first = *responses.keys().next().unwrap();
        writeln!(operation, "  {key}: {{").unwrap();
        for (status, response) in responses {
            let contents: Vec<_> = response.contents().collect();
            let mut entries = Vec::new();
            for content in &contents {
                let schema = if content.is_json() {
                    let suffix = if key == "errors" {
                        format!("Status{status}Error")
                    } else if status == first {
                        String::new()
                    } else {
                        format!("Status{status}")
                    };
                    let schema_name = if contents.iter().filter(|content| content.is_json()).count() > 1 {
                        format!(
                            "{hint}{suffix}{}",
                            name::constant(&crate::Name::new(content.media_type()))
                        )
                    } else {
                        format!("{hint}{suffix}")
                    };
                    self.schema(content.ty(), &schema_name)
                } else {
                    String::from(":binary_response")
                };
                entries.push(format!("{} => {schema}", string(content.media_type())));
            }
            let entries = if entries.is_empty() {
                "{}".to_owned()
            } else {
                format!("{{ {} }}", entries.join(", "))
            };
            writeln!(operation, "    {} => {entries},", string(status)).unwrap();
        }
        writeln!(operation, "  }},").unwrap();
    }
}

fn parameters(method: Method<'_>) -> Vec<(Field<'_>, Option<Location>)> {
    fn collect<'f>(method: Method<'f>, ty: Type<'f>, out: &mut Vec<(Field<'f>, Option<Location>)>) {
        match ty {
            Type::Object(object) => {
                for field in models::fields(object) {
                    if let Some(location) = method.location(field) {
                        out.push((field, Some(location)));
                    }
                }
            }
            Type::Intersection(intersection) => {
                for member in intersection.members() {
                    collect(method, member, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Some(request) = method.request() {
        collect(method, request, &mut out);
    }
    if let Some(headers) = method.headers() {
        out.extend(models::fields(headers).into_iter().map(|field| (field, None)));
    }
    out
}

fn media_type(content: Content<'_>) -> String {
    content
        .media_type()
        .split(';')
        .next()
        .unwrap()
        .trim()
        .to_ascii_lowercase()
}

fn body_kind(content: Content<'_>) -> &'static str {
    if content.is_json() {
        return "json";
    }
    match media_type(content).as_str() {
        "multipart/form-data" => "multipart",
        "application/x-www-form-urlencoded" => "form",
        _ => "raw",
    }
}
