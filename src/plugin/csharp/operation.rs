use std::collections::BTreeSet;

use crate::{Body, Content, Field, Group, Location, Method, Name, Scalar, Type};

use super::Sdk;
use super::file::{Source, literal};
use super::models::{CsType, object_shape, property_line, underlying};
use super::names::{Names, identifier};

impl<'f> Sdk<'f, '_> {
    pub(super) fn group(&mut self, group: Group<'f>) {
        let root = group.parent().is_none();
        let name = if root {
            "Client".to_owned()
        } else {
            self.group_names[&group].clone()
        };
        let prefix = if root {
            ""
        } else {
            name.strip_suffix("Client").unwrap_or(&name)
        };
        let mut names = Names::new(&[&name, "Dispose", "Equals", "GetHashCode", "GetType", "ToString"]);
        let children: Vec<_> = group
            .children()
            .map(|child| (names.take(&identifier(child.name())), self.group_names[&child].clone()))
            .collect();
        let mut methods: Vec<_> = group.methods().collect();
        methods.sort_by_key(|method| method.name());
        let mut f = self.source(&[
            "System",
            "System.Collections.Generic",
            "System.Net.Http",
            "System.Text.Json",
            "System.Threading",
            "System.Threading.Tasks",
        ]);
        f.doc(group.description());
        let implements = if root { " : IDisposable" } else { "" };
        f.block(format_args!("public sealed class {name}{implements}"), |f| {
            f.line("private readonly Transport _transport;");
            f.blank();
            for (property, client) in &children {
                f.line(format_args!("public {client} {property} {{ get; }}"));
            }
            if !children.is_empty() {
                f.blank();
            }
            let constructor = if root {
                "public Client(ClientOptions? options = null)".into()
            } else {
                format!("internal {name}(Transport transport)")
            };
            f.block(constructor, |f| {
                if root {
                    f.line("_transport = new Transport(options ?? new ClientOptions());");
                } else {
                    f.line("_transport = transport;");
                }
                for (property, client) in &children {
                    f.line(format_args!("{property} = new {client}(_transport);"));
                }
            });
            for method in methods {
                let base = identifier(method.name());
                let method_name = names.take(&format!("{base}Async"));
                f.blank();
                self.operation(f, method, &method_name, &format!("{prefix}{base}"));
            }
            if root {
                f.blank();
                f.line("public void Dispose() => _transport.Dispose();");
            }
        });
        self.add(if root { "" } else { "Resources" }, &name, f);
    }

    fn operation(&mut self, f: &mut Source, method: Method<'f>, name: &str, prefix: &str) {
        let request = self.request(method, prefix);
        let success = self.success(method, prefix);
        let result = success
            .result
            .as_ref()
            .map_or_else(|| "Task".into(), |ty| format!("Task<{ty}>"));
        let argument = if request.required {
            format!("{} request", request.name)
        } else {
            format!("{}? request = null", request.name)
        };
        f.doc(if method.description().is_empty() {
            method.summary()
        } else {
            method.description()
        });
        if method.is_deprecated() {
            f.line("[Obsolete]");
        }
        f.block(
            format_args!("public async {result} {name}({argument}, CancellationToken cancellationToken = default)"),
            |f| {
                if request.required {
                    f.line("ArgumentNullException.ThrowIfNull(request);");
                } else if !request.params.is_empty() || !request.bodies.is_empty() {
                    f.line(format_args!("request ??= new {}();", request.name));
                }
                f.line("var query = new List<string>();");
                for (i, p) in request.params.iter().enumerate() {
                    if let Some(Location::Query { exploded }) = p.location {
                        let value = format!("request.{}", p.name);
                        present(f, &value, p.required, false, i, |f, value| {
                            f.line(format_args!(
                                "Wire.Query(query, {}, {value}, explode: {exploded});",
                                literal(p.field.wire_name())
                            ));
                        });
                    }
                }
                let method_name = literal(method.http_method().as_str());
                let route = route(method.path(), &request.params);
                f.line(format_args!(
                    "using var message = _transport.Request({method_name}, {route}, query);"
                ));
                request.content(f);
                if let Some(accept) = success.accept() {
                    f.line(format_args!(
                        "Wire.SetHeader(message, \"Accept\", {});",
                        literal(&accept)
                    ));
                }
                f.line("_transport.ApplyHeaders(message);");
                for (i, p) in request.params.iter().enumerate() {
                    if p.location.is_none() {
                        let value = format!("request.{}", p.name);
                        present(f, &value, p.required, false, i, |f, value| {
                            f.line(format_args!(
                                "Wire.Header(message, {}, {value});",
                                literal(p.field.wire_name())
                            ));
                        });
                    }
                }
                f.line("var response = await _transport.SendAsync(message, cancellationToken).ConfigureAwait(false);");
                f.blank();
                f.block("if (!response.IsSuccess)", |f| self.errors(f, method, prefix));
                success.read(f);
            },
        );
    }

    fn request(&mut self, method: Method<'f>, prefix: &str) -> Request<'f> {
        let name = self.names.take(&format!("{prefix}Request"));
        let mut names = Names::new(&[&name, "GetType", "Equals", "GetHashCode", "ToString"]);
        let mut bodies = method
            .body()
            .map_or_else(Vec::new, |body| self.bodies(body, &name, &mut names));
        bodies.sort_by(|a, b| a.name.cmp(&b.name));

        let mut fields = located(method);
        fields.extend(
            method
                .headers()
                .into_iter()
                .flat_map(|headers| headers.fields().map(|field| (field, None))),
        );
        // Give path and query fields precedence over headers when their C# names coincide.
        fields.sort_by_cached_key(|(field, location)| (location.is_none(), field.wire_name()));
        let mut params: Vec<_> = fields
            .into_iter()
            .map(|(field, location)| {
                let property = names.take(&identifier(field.name()));
                let mut ty = self.ty(field.ty(), &format!("{name}{property}"));
                // A missing parameter and a null parameter both omit its wire value.
                ty.nullable = false;
                Param {
                    name: property,
                    field,
                    location,
                    ty,
                    required: field.is_required(),
                }
            })
            .collect();
        params.sort_by(|a, b| a.name.cmp(&b.name));
        let body_required = method.body().is_some_and(|body| body.is_required()) && !bodies.is_empty();
        let required = params.iter().any(|p| p.required) || body_required;

        let mut f = self.source(&[
            "System",
            "System.Collections.Generic",
            "System.Net.Http",
            "System.Text.Json",
        ]);
        f.block(format_args!("public sealed class {name}"), |f| {
            let mut properties: Vec<_> = params
                .iter()
                .map(|p| (&p.name, &p.ty, p.required, p.field.description()))
                .chain(
                    bodies
                        .iter()
                        .map(|b| (&b.name, &b.ty, b.required, b.content.description())),
                )
                .collect();
            properties.sort_by_key(|&(name, ..)| name);
            for (i, (name, ty, required, description)) in properties.into_iter().enumerate() {
                if i > 0 {
                    f.blank();
                }
                f.doc(description);
                property_line(f, name, ty, required);
            }
        });
        self.add("Requests", &name, f);
        Request {
            name,
            params,
            bodies,
            required,
            body_required,
        }
    }

    fn bodies(&mut self, body: Body<'f>, owner: &str, names: &mut Names) -> Vec<RequestBody<'f>> {
        let mut contents: Vec<_> = body.contents().collect();
        contents.sort_by_key(|content| content.media_type());
        let has_choice = contents.len() > 1;
        contents
            .into_iter()
            .map(|content| {
                let kind = BodyKind::of(content);
                let name = if has_choice {
                    let media = Name::new(media_type(content));
                    names.take(&format!("{}Body", identifier(&media)))
                } else {
                    names.take("Body")
                };
                let hint = format!("{owner}{name}");
                let (ty, multipart) = match kind {
                    BodyKind::Multipart => self.multipart(content.ty(), &hint),
                    BodyKind::Bytes => (CsType::new("byte[]"), None),
                    BodyKind::Text => (CsType::new("string"), None),
                    _ => (self.ty(content.ty(), &hint), None),
                };
                RequestBody {
                    name,
                    ty,
                    content,
                    kind,
                    multipart,
                    required: !has_choice && body.is_required(),
                }
            })
            .collect()
    }

    fn multipart(&mut self, ty: Type<'f>, hint: &str) -> (CsType, Option<Multipart<'f>>) {
        let Some(shape) = object_shape(ty) else {
            return (CsType::new("MultipartFormDataContent"), None);
        };
        let name = self.names.take(hint);
        let mut names = Names::new(&[&name, "AdditionalParts", "Equals", "GetHashCode", "GetType", "ToString"]);
        let mut parts = Vec::new();
        for p in shape.fields.values().filter(|p| !p.field.is_read_only()) {
            let property = names.take(&identifier(p.field.name()));
            let wire = p.field.wire_name();
            let value = underlying(p.field.ty());
            let hint = format!("{name}{property}");
            let (ty, repeated) = if let Type::Array(array) = value {
                let item = self.part_type(array.elem(), &format!("{hint}Item"));
                (CsType::new(format!("IReadOnlyList<{}>", item.spelling())), true)
            } else {
                (self.part_type(p.field.ty(), &hint), false)
            };
            parts.push(Part {
                name: property,
                wire,
                ty,
                required: p.required,
                repeated,
            });
        }
        parts.sort_by(|a, b| a.name.cmp(&b.name));
        let extra = shape.extra.map(|ty| self.part_type(ty, &format!("{name}Part")));
        let mut f = self.source(&["System", "System.Collections.Generic", "System.Text.Json"]);
        f.block(format_args!("public sealed class {name}"), |f| {
            for (i, part) in parts.iter().enumerate() {
                if i > 0 {
                    f.blank();
                }
                property_line(f, &part.name, &part.ty, part.required);
            }
            if let Some(ty) = &extra {
                if !parts.is_empty() {
                    f.blank();
                }
                let ty = ty.spelling();
                f.line(format_args!(
                    "public IReadOnlyDictionary<string, {ty}>? AdditionalParts {{ get; init; }}"
                ));
            }
        });
        self.add("Requests", &name, f);
        (
            CsType::new(name),
            Some(Multipart {
                parts,
                extra: extra.is_some(),
            }),
        )
    }

    fn part_type(&mut self, ty: Type<'f>, hint: &str) -> CsType {
        if matches!(underlying(ty), Type::Scalar(Scalar::Binary)) {
            CsType::new("FileUpload")
        } else {
            self.ty(ty, hint)
        }
    }

    fn success(&mut self, method: Method<'f>, prefix: &str) -> Success<'f> {
        let mut cases = Vec::new();
        for response in method.responses() {
            let status = response.status();
            let mut contents: Vec<_> = response.contents().collect();
            contents.sort_by_key(|content| content.media_type());
            if contents.is_empty() {
                cases.push(SuccessCase {
                    status,
                    media: None,
                    outcome: Outcome::Empty,
                    variant: String::new(),
                });
                continue;
            }
            for content in contents {
                let outcome = if content.is_json() {
                    Outcome::Json(
                        self.ty(content.ty(), &format!("{prefix}Response{status}Body"))
                            .spelling(),
                    )
                } else {
                    Outcome::Binary
                };
                cases.push(SuccessCase {
                    status,
                    media: Some(media_type(content)),
                    outcome,
                    variant: String::new(),
                });
            }
        }
        if cases.is_empty() || cases.iter().all(|case| case.outcome == cases[0].outcome) {
            let result = cases.first().and_then(|case| case.outcome.ty()).map(str::to_owned);
            return Success {
                result,
                cases,
                uniform: true,
            };
        }

        let name = self.names.take(&format!("{prefix}Response"));
        let ambiguous: BTreeSet<_> = cases
            .chunk_by(|a, b| a.status == b.status)
            .filter(|group| group[1..].iter().any(|case| case.outcome != group[0].outcome))
            .map(|group| group[0].status)
            .collect();
        let mut names = Names::new(&[&name]);
        let mut f = self.source(&["System", "System.Collections.Generic", "System.Text.Json"]);
        f.block(format_args!("public abstract record {name}"), |f| {
            f.line(format_args!("private {name}() {{ }}"));
            f.blank();
            let mut emitted: Vec<(&str, Outcome, String)> = Vec::new();
            for case in &mut cases {
                if let Some((_, _, variant)) = emitted
                    .iter()
                    .find(|(status, outcome, _)| *status == case.status && *outcome == case.outcome)
                {
                    case.variant = variant.clone();
                    continue;
                }
                let suffix = if ambiguous.contains(case.status) {
                    match &case.outcome {
                        Outcome::Json(_) => "Json",
                        Outcome::Binary => "Binary",
                        Outcome::Empty => "Empty",
                    }
                } else {
                    ""
                };
                let variant = names.take(&format!("Status{}{suffix}", case.status));
                let arguments = case.outcome.ty().map_or_else(String::new, |ty| format!("({ty} Value)"));
                f.line(format_args!("public sealed record {variant}{arguments} : {name};"));
                emitted.push((case.status, case.outcome.clone(), variant.clone()));
                case.variant = variant;
            }
        });
        self.add("Responses", &name, f);
        Success {
            result: Some(name),
            cases,
            uniform: false,
        }
    }

    fn errors(&mut self, f: &mut Source, method: Method<'f>, prefix: &str) {
        let mut errors: Vec<_> = method.errors().collect();
        errors.sort_by_key(|response| status_order(response.status()));
        let mut exact: Vec<(Vec<&str>, String)> = Vec::new();
        let mut remaining = Vec::new();
        for response in errors {
            let status = response.status();
            let error = if let Some(json) = response.json() {
                let ty = self.ty(json.ty(), &format!("{prefix}Error{}", identifier(&Name::new(status))));
                format!("response.Error<{}>()", ty.spelling())
            } else {
                "response.Error()".to_owned()
            };
            if status_order(status).0 == 0 {
                if let Some((statuses, _)) = exact.iter_mut().find(|(_, value)| *value == error) {
                    statuses.push(status);
                } else {
                    exact.push((vec![status], error));
                }
            } else {
                remaining.push((status, error));
            }
        }
        for (statuses, error) in exact {
            let pattern = statuses.join(" or ");
            f.block(format_args!("if (response.StatusCode is {pattern})"), |f| {
                f.line(format_args!("throw {error};"));
            });
        }
        for (status, error) in remaining {
            if status == "default" {
                f.line(format_args!("throw {error};"));
                return;
            }
            let condition = status_condition(status);
            f.block(format_args!("if ({condition})"), |f| {
                f.line(format_args!("throw {error};"))
            });
        }
        f.line("throw response.Error();");
    }
}

/// The request type interleaves parameters with the body in the model. Only
/// the parameter object owns fields with a location.
fn located(method: Method<'_>) -> Vec<(Field<'_>, Option<Location>)> {
    let object = match method.request() {
        Some(Type::Intersection(all)) => all.members().next(),
        other => other,
    };
    let Some(Type::Object(object)) = object else {
        return Vec::new();
    };
    object
        .fields()
        .filter_map(|field| Some((field, Some(method.location(field)?))))
        .collect()
}

struct Param<'f> {
    name: String,
    field: Field<'f>,
    location: Option<Location>,
    ty: CsType,
    required: bool,
}

struct Request<'f> {
    name: String,
    params: Vec<Param<'f>>,
    bodies: Vec<RequestBody<'f>>,
    required: bool,
    body_required: bool,
}

impl Request<'_> {
    fn content(&self, f: &mut Source) {
        if self.bodies.len() > 1 {
            let sum = self
                .bodies
                .iter()
                .map(|body| {
                    let prop = format!("request.{}", body.name);
                    let present = if body.ty.nullable {
                        format!("{prop}.HasValue")
                    } else {
                        format!("{prop} is not null")
                    };
                    format!("({present} ? 1 : 0)")
                })
                .collect::<Vec<_>>()
                .join(" + ");
            let relation = if self.body_required { "!=" } else { ">" };
            f.block(format_args!("if ({sum} {relation} 1)"), |f| {
                f.line("throw new ArgumentException(\"Choose one request body media type.\", nameof(request));");
            });
        }
        for (i, body) in self.bodies.iter().enumerate() {
            let prop = format!("request.{}", body.name);
            present(
                f,
                &prop,
                body.required,
                body.ty.nullable,
                i + self.params.len(),
                |f, value| {
                    body.write(f, value);
                },
            );
        }
    }
}

struct RequestBody<'f> {
    name: String,
    ty: CsType,
    content: Content<'f>,
    kind: BodyKind,
    multipart: Option<Multipart<'f>>,
    required: bool,
}

impl RequestBody<'_> {
    fn write(&self, f: &mut Source, value: &str) {
        let media = literal(self.content.media_type());
        match self.kind {
            BodyKind::Json => f.line(format_args!("message.Content = Wire.Json({value}, {media});")),
            BodyKind::Form => f.line(format_args!("message.Content = Wire.Form({value});")),
            BodyKind::Text => f.line(format_args!("message.Content = Wire.TextBody({value}, {media});")),
            BodyKind::Bytes => f.line(format_args!("message.Content = Wire.Bytes({value}, {media});")),
            BodyKind::Multipart => {
                if let Some(multipart) = &self.multipart {
                    multipart.write(f, value);
                } else {
                    f.line(format_args!("message.Content = {value};"));
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
enum BodyKind {
    Json,
    Multipart,
    Form,
    Text,
    Bytes,
}

impl BodyKind {
    fn of(content: Content<'_>) -> Self {
        let media = media_type(content).to_ascii_lowercase();
        if content.is_json() {
            Self::Json
        } else if media == "multipart/form-data" {
            Self::Multipart
        } else if media == "application/x-www-form-urlencoded" && object_shape(content.ty()).is_some() {
            Self::Form
        } else if media.starts_with("text/") && !matches!(underlying(content.ty()), Type::Scalar(Scalar::Binary)) {
            Self::Text
        } else {
            Self::Bytes
        }
    }
}

struct Multipart<'f> {
    parts: Vec<Part<'f>>,
    extra: bool,
}

struct Part<'f> {
    name: String,
    wire: &'f str,
    ty: CsType,
    required: bool,
    repeated: bool,
}

impl Multipart<'_> {
    fn write(&self, f: &mut Source, value: &str) {
        f.line("var multipart = new MultipartFormDataContent();");
        f.line("message.Content = multipart;");
        for (i, part) in self.parts.iter().enumerate() {
            let prop = format!("{value}.{}", part.name);
            let wire = literal(part.wire);
            present_named(
                f,
                &prop,
                part.required,
                part.ty.nullable,
                &format!("part{i}"),
                |f, value| {
                    if part.repeated {
                        f.block(format_args!("foreach (var item in {value})"), |f| {
                            f.line(format_args!("Wire.AddPart(multipart, {wire}, item);"));
                        });
                    } else {
                        f.line(format_args!("Wire.AddPart(multipart, {wire}, {value});"));
                    }
                },
            );
        }
        if self.extra {
            f.block(format_args!("if ({value}.AdditionalParts is {{ }} extraParts)"), |f| {
                f.block("foreach (var (name, item) in extraParts)", |f| {
                    f.line("Wire.AddPart(multipart, name, item);");
                });
            });
        }
    }
}

fn present(
    f: &mut Source,
    property: &str,
    required: bool,
    nullable: bool,
    index: usize,
    write: impl FnOnce(&mut Source, &str),
) {
    present_named(f, property, required, nullable, &format!("value{index}"), write);
}

fn present_named(
    f: &mut Source,
    property: &str,
    required: bool,
    nullable: bool,
    name: &str,
    write: impl FnOnce(&mut Source, &str),
) {
    if required {
        write(f, property);
    } else if nullable {
        f.block(format_args!("if ({property}.HasValue)"), |f| {
            write(f, &format!("{property}.Value"))
        });
    } else {
        f.block(format_args!("if ({property} is {{ }} {name})"), |f| write(f, name));
    }
}

fn route(path: &str, params: &[Param<'_>]) -> String {
    let mut pieces = Vec::new();
    let mut rest = path;
    while let Some((prefix, placeholder)) = rest.split_once('{') {
        let Some((wire, suffix)) = placeholder.split_once('}') else {
            break;
        };
        let Some(param) = params
            .iter()
            .find(|p| p.location == Some(Location::Path) && p.field.wire_name() == wire)
        else {
            break;
        };
        if !prefix.is_empty() {
            pieces.push(literal(prefix));
        }
        pieces.push(format!("Wire.Path(request.{})", param.name));
        rest = suffix;
    }
    if !rest.is_empty() || pieces.is_empty() {
        pieces.push(literal(rest));
    }
    pieces.join(" + ")
}

struct Success<'f> {
    result: Option<String>,
    cases: Vec<SuccessCase<'f>>,
    uniform: bool,
}

struct SuccessCase<'f> {
    status: &'f str,
    media: Option<&'f str>,
    outcome: Outcome,
    variant: String,
}

#[derive(Clone, PartialEq, Eq)]
enum Outcome {
    Json(String),
    Binary,
    Empty,
}

impl Outcome {
    fn ty(&self) -> Option<&str> {
        match self {
            Self::Json(ty) => Some(ty),
            Self::Binary => Some("BinaryResponse"),
            Self::Empty => None,
        }
    }

    fn read(&self) -> Option<String> {
        match self {
            Self::Json(ty) => Some(format!("response.ReadJson<{ty}>()")),
            Self::Binary => Some("response.Binary()".to_owned()),
            Self::Empty => None,
        }
    }
}

impl Success<'_> {
    fn accept(&self) -> Option<String> {
        let types: BTreeSet<_> = self.cases.iter().filter_map(|case| case.media).collect();
        (!types.is_empty()).then(|| types.into_iter().collect::<Vec<_>>().join(", "))
    }

    fn read(&self, f: &mut Source) {
        if self.uniform {
            if let Some(read) = self.cases.first().and_then(|case| case.outcome.read()) {
                f.line(format_args!("return {read};"));
            }
            return;
        }
        let name = self.result.as_deref().unwrap();
        let mut cases: Vec<_> = self.cases.iter().collect();
        cases.sort_by_key(|case| status_order(case.status));
        for group in cases.chunk_by(|a, b| a.status == b.status) {
            let condition = status_condition(group[0].status);
            f.block(format_args!("if ({condition})"), |f| {
                let first = group[0];
                if group.iter().all(|other| other.variant == first.variant) {
                    success_return(f, name, first);
                    return;
                }
                let mut media_cases: Vec<_> = group.iter().filter_map(|case| Some((case.media?, case))).collect();
                media_cases.sort_by_key(|(media, _)| media.chars().filter(|ch| *ch == '*').count());
                for (media, case) in media_cases {
                    let media = literal(media);
                    f.block(format_args!("if (response.IsMedia({media}))"), |f| {
                        success_return(f, name, case)
                    });
                }
                let json = group.iter().find(|case| matches!(case.outcome, Outcome::Json(_)));
                let binary = group.iter().find(|case| matches!(case.outcome, Outcome::Binary));
                if let (Some(json), Some(binary)) = (json, binary) {
                    f.block("if (response.MediaType is null)", |f| success_return(f, name, json));
                    success_return(f, name, binary);
                } else {
                    success_return(f, name, json.or(binary).copied().unwrap_or(first));
                }
            });
        }
        f.line("throw response.Error();");
    }
}

fn success_return(f: &mut Source, owner: &str, case: &SuccessCase<'_>) {
    let argument = case.outcome.read().unwrap_or_default();
    f.line(format_args!("return new {owner}.{}({argument});", case.variant));
}

fn status_order(status: &str) -> (u8, &str) {
    (
        if status == "default" {
            2
        } else {
            u8::from(status.ends_with("XX"))
        },
        status,
    )
}

fn status_condition(status: &str) -> String {
    if let Some(hundred) = status.strip_suffix("XX") {
        format!("response.StatusCode is >= {hundred}00 and <= {hundred}99")
    } else {
        format!("response.StatusCode == {status}")
    }
}

fn media_type(content: Content<'_>) -> &str {
    content.media_type().split(';').next().unwrap_or_default().trim()
}
