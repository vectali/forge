use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::security::Credential;
use crate::{Content, Err, Field, Forge, Group, HttpMethod, Location, Method, SecurityScheme};

use super::file::{Class, PackageFile, Source, literal};
use super::models::{Kind, Mode, Models, Property, codec, request_file};
use super::{Names, class_name, member_name};

pub(super) fn generate<'f>(forge: &'f Forge, models: &mut Models<'f>, files: &mut Vec<PackageFile>) -> Result<(), Err> {
    let groups = forge
        .groups()
        .map(|group| {
            let class = if group.parent().is_none() {
                Class::new("", "Client")
            } else {
                Class::new("Resources", models.names.take(format!("{}Resource", group_name(group))))
            };
            (group, class)
        })
        .collect::<Vec<_>>();
    let classes: HashMap<_, _> = groups.iter().cloned().collect();
    // Model names and their nested classes are allocated before operation names.
    models.model_files(forge);
    for (group, class) in groups {
        files.push(resource(forge, models, group, &class, &classes)?);
    }
    Ok(())
}

fn group_name(group: Group<'_>) -> String {
    group.path().map(|part| part.pascal()).collect::<String>()
}

fn transport() -> Class {
    Class::new("Internal", "Transport")
}

fn binary_response() -> Kind {
    Kind::Class(Class::new("", "BinaryResponse"))
}

fn resource<'f>(
    forge: &Forge,
    models: &mut Models<'f>,
    group: Group<'f>,
    class: &Class,
    classes: &HashMap<Group<'f>, Class>,
) -> Result<PackageFile, Err> {
    let mut names = Names::default();
    names.take("transport".into());
    let children = group
        .children()
        .map(|child| {
            let name = names.take(member_name(child.name().camel()));
            (name, &classes[&child])
        })
        .collect::<BTreeMap<_, _>>();
    let prefix = group_name(group);
    let mut methods = Vec::new();
    for method in group.methods() {
        methods.push(Operation::new(models, method, &prefix)?);
    }
    let mut out = Source::new(models.namespace, class.clone());
    out.doc(group.description(), &[]);
    out.block(format_args!("final readonly class {}", class.name), |out| {
        let transport = out.ident(&transport());
        let root = group.parent().is_none();
        if root {
            out.line(format_args!("private {transport} $transport;"));
        }
        for (name, class) in &children {
            let class = out.ident(class);
            out.line(format_args!("public {class} ${name};"));
        }
        if root || !children.is_empty() {
            out.blank();
        }
        let constructor = if root {
            out.ident(&Class::new("", "ClientOptions"));
            "public function __construct(?ClientOptions $options = null)".into()
        } else {
            format!("public function __construct(private {transport} $transport)")
        };
        out.block(constructor, |out| {
            if root {
                out.line(format_args!(
                    "$this->transport = new {transport}($options ?? new ClientOptions());"
                ));
            }
            for (name, class) in &children {
                out.line(format_args!("$this->{name} = new {}($this->transport);", class.name));
            }
        });
        for operation in methods {
            out.blank();
            operation.emit(out, forge);
        }
    });
    Ok(out.finish())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Parameter {
    Path,
    Query { explode: bool },
    Header,
}

struct BodyVariant {
    media_type: String,
    format: Format,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Json,
    Multipart,
    Form,
    Raw,
}

struct Success {
    status: String,
    contents: BTreeMap<String, Option<Kind>>,
}

struct Operation<'f> {
    method: Method<'f>,
    request: Class,
    name: String,
    properties: Vec<Property<'f>>,
    parameters: Vec<Parameter>,
    body_index: Option<usize>,
    variants: Vec<BodyVariant>,
    successes: Vec<Success>,
}

impl<'f> Operation<'f> {
    fn new(models: &mut Models<'f>, method: Method<'f>, prefix: &str) -> Result<Self, Err> {
        let path = method.path();
        if !path.starts_with('/')
            || path
                .bytes()
                .any(|byte| matches!(byte, b'?' | b'#' | b'\\' | 0..=32 | 127))
        {
            return Err(format!("invalid HTTP path for PHP target: {path:?}").into());
        }
        let prefix = format!("{prefix}{}", method.name().pascal());
        let request = Class::new("Requests", models.names.take(class_name(format!("{prefix}Request"))));
        let mut properties = Vec::new();
        let mut parameters = Vec::new();
        let mut names = Names::default();
        let contents = method
            .body()
            .map(|body| {
                let mut contents = body.contents().collect::<Vec<_>>();
                contents.sort_by_key(|content| (!content.is_json(), media_type(*content)));
                contents
            })
            .unwrap_or_default();
        if !contents.is_empty() {
            names.take("body".into());
        }
        if contents.len() > 1 {
            names.take("contentType".into());
        }
        let fields = method
            .parameters()
            .map(|(field, location)| {
                (
                    field,
                    match location {
                        Location::Path => Parameter::Path,
                        Location::Query { exploded } => Parameter::Query { explode: exploded },
                    },
                )
            })
            .chain(
                method
                    .headers()
                    .into_iter()
                    .flat_map(|headers| headers.fields().map(|field| (field, Parameter::Header))),
            );
        let mut fields: Vec<(Field<'_>, Parameter)> = fields.collect();
        fields.sort_by_key(|(field, _)| field.wire_name());
        for (field, location) in fields {
            let field_name = names.take(member_name(field.name().camel()));
            let field_type = format!("{prefix}{}", field.name().pascal());
            let kind = models.kind(field.ty(), &field_type, Mode::Input);
            properties.push(Property::new(
                field_name,
                field.wire_name(),
                field.description(),
                kind,
                field.is_required(),
                false,
            ));
            parameters.push(location);
        }
        let variants = contents
            .into_iter()
            .enumerate()
            .map(|(index, content)| {
                let base = media_type(content);
                let format = match base.as_str() {
                    _ if content.is_json() => Format::Json,
                    "multipart/form-data" => Format::Multipart,
                    "application/x-www-form-urlencoded" => Format::Form,
                    _ => Format::Raw,
                };
                let name = if index == 0 {
                    format!("{prefix}Body")
                } else {
                    format!("{prefix}Body{}", index + 1)
                };
                let kind = if format == Format::Raw {
                    Kind::Scalar("string")
                } else {
                    let mode = if format == Format::Multipart {
                        Mode::Multipart
                    } else {
                        Mode::Input
                    };
                    models.kind(content.ty(), &name, mode)
                };
                BodyVariant {
                    media_type: content.media_type().into(),
                    format,
                    kind,
                }
            })
            .collect::<Vec<_>>();
        let body_index = (!variants.is_empty()).then(|| {
            let body = method.body().unwrap();
            let index = properties.len();
            let kind = if variants.len() == 1 {
                variants[0].kind.clone()
            } else {
                Kind::Union(variants.iter().map(|variant| variant.kind.clone()).collect())
            };
            properties.push(Property::new(
                "body".into(),
                "body",
                body.description(),
                kind,
                body.is_required(),
                false,
            ));
            if variants.len() > 1 {
                properties.push(Property::new(
                    "contentType".into(),
                    "contentType",
                    "Selects the request media type.",
                    Kind::Scalar("string"),
                    false,
                    false,
                ));
            }
            index
        });
        let successes = method
            .responses()
            .map(|response| {
                let mut contents = BTreeMap::new();
                let status = response.status();
                if !matches!(status, "204" | "205") && method.http_method() != &HttpMethod::Head {
                    let mut media = response.contents().collect::<Vec<_>>();
                    media.sort_by_key(|content| media_type(*content));
                    for (index, content) in media.into_iter().enumerate() {
                        let kind = content.is_json().then(|| {
                            let name = format!("{prefix}Response{status}");
                            let name = if index == 0 {
                                name
                            } else {
                                format!("{name}Media{}", index + 1)
                            };
                            models.kind(content.ty(), &name, Mode::Response)
                        });
                        contents.insert(media_type(content), kind);
                    }
                }
                Success {
                    status: status.into(),
                    contents,
                }
            })
            .collect();
        models
            .files
            .push(request_file(models.namespace, &request, method.summary(), &properties));
        Ok(Self {
            method,
            request,
            name: member_name(method.name().camel()),
            properties,
            parameters,
            body_index,
            variants,
            successes,
        })
    }

    fn emit(&self, out: &mut Source<'_>, forge: &Forge) {
        let returns = self.return_type();
        let hint = returns.hint(out, false, None);
        let doc = returns.hint(out, true, None);
        let mut tags = Vec::new();
        if doc != hint {
            tags.push(format!("@return {doc}"));
        }
        if self.method.is_deprecated() {
            tags.push("@deprecated".into());
        }
        let summary = self.method.summary();
        let description = self.method.description();
        let description = if summary.is_empty() || description.is_empty() {
            format!("{summary}{description}")
        } else {
            format!("{summary}\n\n{description}")
        };
        out.doc(&description, &tags);
        let request = out.ident(&self.request);
        let request_arg = if self.properties.iter().all(|property| property.default.is_some()) {
            format!("{request} $request = new {request}()")
        } else {
            format!("{request} $request")
        };
        out.block(
            format_args!("public function {}({request_arg}): {hint}", self.name),
            |out| {
                self.send(out, forge);
                if self.successes.is_empty() {
                    out.blank();
                    out.line("return $response;");
                } else {
                    self.decode(out, &hint);
                }
            },
        );
    }

    fn return_type(&self) -> Kind {
        if self.successes.is_empty() {
            return binary_response();
        }
        let mut types = Vec::new();
        for success in &self.successes {
            if success.contents.is_empty() {
                types.push(Kind::Scalar("null"));
            }
            types.extend(
                success
                    .contents
                    .values()
                    .map(|kind| kind.clone().unwrap_or_else(binary_response)),
            );
        }
        if types.iter().all(|kind| matches!(kind, Kind::Scalar("null"))) {
            Kind::Scalar("void")
        } else {
            Kind::Union(types)
        }
    }

    fn send(&self, out: &mut Source<'_>, forge: &Forge) {
        let mut declarations = [("path", false), ("query", false), ("headers", false)];
        for parameter in &self.parameters {
            let index = match *parameter {
                Parameter::Path => 0,
                Parameter::Query { .. } => 1,
                Parameter::Header => 2,
            };
            declarations[index].1 = true;
        }
        let accept = self
            .successes
            .iter()
            .flat_map(|success| success.contents.keys().map(String::as_str))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(", ");
        for (name, needed) in declarations {
            if needed {
                out.line(format_args!("${name} = [];"));
            }
        }
        let transport = out.ident(&transport());
        for (prop, parameter) in self.properties.iter().zip(&self.parameters) {
            let codec = out.ident(&codec());
            let descriptor = prop.kind.descriptor(out);
            let value = format!("$request->{}", prop.name);
            let data = format!("{codec}::encode({value}, {descriptor})");
            let wire = literal(prop.wire);
            let code = match *parameter {
                Parameter::Path => format!("$path[{wire}] = {data};"),
                Parameter::Query { explode } => {
                    format!("array_push($query, ...{transport}::query({wire}, {data}, {explode}));")
                }
                Parameter::Header => {
                    let key = literal(&prop.wire.to_ascii_lowercase());
                    format!("$headers[{key}] = {transport}::header({data});")
                }
            };
            let condition = prop.condition(out, &value);
            guarded(out, condition, |out| out.line(code));
        }
        if self.body_index.is_some() {
            self.encode_body(out);
        }
        if !self.parameters.is_empty() || self.body_index.is_some() {
            out.blank();
        }
        let has_path = declarations[0].1;
        let path = literal(self.method.path());
        let path = if has_path {
            format!("{transport}::path({path}, $path)")
        } else {
            path
        };
        let query = if declarations[1].1 { "$query" } else { "[]" };
        let headers = if declarations[2].1 { "$headers" } else { "[]" };
        let body = if self.body_index.is_some() { "$body" } else { "null" };
        let http_method = literal(self.method.http_method().as_str());
        let response = if self.successes.iter().any(|success| !success.contents.is_empty())
            || self.successes.is_empty()
            || !self.successes.iter().any(|success| success.status == "2XX")
        {
            "$response = "
        } else {
            ""
        };
        out.line(format_args!("{response}$this->transport->send("));
        out.indent(|out| {
            for argument in [&http_method, &path, query, headers, body] {
                out.line(format_args!("{argument},"));
            }
            security(out, forge, self.method);
            if !accept.is_empty() {
                out.line(format_args!("{},", literal(&accept)));
            }
        });
        out.line(");");
    }

    fn encode_body(&self, out: &mut Source<'_>) {
        let property = &self.properties[self.body_index.unwrap()];
        if property.default.is_some() {
            out.line("$body = null;");
        }
        let guard = property.condition(out, "$request->body");
        guarded(out, guard, |out| {
            let codec = out.ident(&codec());
            if let [variant] = self.variants.as_slice() {
                let descriptor = variant.kind.descriptor(out);
                out.line(format_args!("$body = {codec}::requestBody("));
                out.indent(|out| body_arguments(out, variant, &descriptor));
                out.line(");");
            } else {
                let default = literal(&self.variants[0].media_type);
                out.line(format_args!(
                    "$body = match ({codec}::mediaType($request->contentType ?? {default})) {{"
                ));
                out.indent(|out| {
                    for variant in &self.variants {
                        let media = literal(&normalize_media_type(&variant.media_type));
                        let descriptor = variant.kind.descriptor(out);
                        out.line(format_args!("{media} => {codec}::requestBody("));
                        out.indent(|out| body_arguments(out, variant, &descriptor));
                        out.line("),");
                    }
                    out.line("default => throw new \\InvalidArgumentException('Unsupported request content type.'),");
                });
                out.line("};");
            }
        });
    }

    fn decode(&self, out: &mut Source<'_>, hint: &str) {
        let has_wildcard = self.successes.iter().any(|success| success.status == "2XX");
        if hint == "void" && has_wildcard {
            return;
        }
        out.blank();
        let exception = out.ident(&Class::new("", "UnexpectedResponseException"));
        if hint == "void" {
            let statuses = self
                .successes
                .iter()
                .map(|success| success.status.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            out.line(format_args!(
                "if (!in_array($response->statusCode, [{statuses}], true)) {{"
            ));
            out.indent(|out| out.line(format_args!("throw new {exception}($response);")));
            out.line("}");
            return;
        }
        let codec = out.ident(&codec());
        out.line("return match ($response->statusCode) {");
        out.indent(|out| {
            for success in &self.successes {
                let key = if success.status == "2XX" {
                    "default"
                } else {
                    &success.status
                };
                if success.contents.is_empty() {
                    out.line(format_args!("{key} => null,"));
                } else if success.contents.values().all(Option::is_none) {
                    out.line(format_args!("{key} => $response,"));
                } else {
                    out.line(format_args!("{key} => {codec}::response("));
                    out.indent(|out| {
                        out.line("$response,");
                        out.line("[");
                        out.indent(|out| {
                            for (media, kind) in &success.contents {
                                let descriptor =
                                    kind.as_ref().map_or_else(|| "null".into(), |kind| kind.descriptor(out));
                                out.line(format_args!("{} => {descriptor},", literal(media)));
                            }
                        });
                        out.line("],");
                    });
                    out.line("),");
                }
            }
            if !has_wildcard {
                out.line(format_args!("default => throw new {exception}($response),"));
            }
        });
        out.line("};");
    }
}

fn body_arguments(out: &mut Source<'_>, variant: &BodyVariant, descriptor: &str) {
    let format = match variant.format {
        Format::Json => "json",
        Format::Multipart => "multipart",
        Format::Form => "form",
        Format::Raw => "raw",
    };
    out.line("$request->body,");
    out.line(format_args!("{descriptor},"));
    out.line(format_args!("{},", literal(&variant.media_type)));
    out.line(format_args!("{},", literal(format)));
}

fn guarded(out: &mut Source<'_>, condition: Option<String>, emit: impl FnOnce(&mut Source<'_>)) {
    if let Some(condition) = condition {
        out.line(format_args!("if ({condition}) {{"));
        out.indent(emit);
        out.line("}");
    } else {
        emit(out);
    }
}

fn security(out: &mut Source<'_>, forge: &Forge, method: Method<'_>) {
    if method.security().is_empty() {
        out.line("[],");
        return;
    }
    out.line("[");
    out.indent(|out| {
        for requirement in method.security() {
            if requirement.is_empty() {
                out.line("[],");
                continue;
            }
            out.line("[");
            out.indent(|out| {
                for name in requirement.keys() {
                    let (kind, parameter) = match forge.security_scheme(name).and_then(SecurityScheme::credential) {
                        Some(Credential::Bearer) => ("bearer", ""),
                        Some(Credential::Basic) => ("basic", ""),
                        Some(Credential::Header(name)) if !name.is_empty() => ("header", name),
                        Some(Credential::Query(name)) if !name.is_empty() => ("query", name),
                        Some(Credential::Cookie(name)) if !name.is_empty() => ("cookie", name),
                        _ => ("unsupported", ""),
                    };
                    out.line(format_args!("{} => ['{kind}', {}],", literal(name), literal(parameter)));
                }
            });
            out.line("],");
        }
    });
    out.line("],");
}

fn media_type(content: Content<'_>) -> String {
    normalize_media_type(content.media_type())
}

fn normalize_media_type(media_type: &str) -> String {
    media_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}
