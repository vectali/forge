use crate::{Content, Err, Forge, Group, Json, Location, Method, Name, Response, Scalar, Type};

use super::model::{FieldSpec, Fields, JavaType, Variant, object_fields, response_class, wire_type};
use super::{Names, RESERVED_MEMBERS, Sdk, Source, identifier, literal};

#[derive(Clone, Copy)]
enum Parameter {
    Path,
    Query { explode: bool },
    Header,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Json,
    Multipart,
    Form,
    Text,
    Binary,
}

impl Encoding {
    fn request(content: Content<'_>) -> Self {
        match media_type(content.media_type()).as_str() {
            "multipart/form-data" => Self::Multipart,
            "application/x-www-form-urlencoded" => Self::Form,
            _ if content.is_json() => Self::Json,
            media if media.starts_with("text/") && !matches!(wire_type(content.ty()), Type::Scalar(Scalar::Binary)) => {
                Self::Text
            }
            _ => Self::Binary,
        }
    }

    fn response(content: Content<'_>) -> Self {
        if content.is_json() {
            Self::Json
        } else if media_type(content.media_type()).starts_with("text/")
            && !matches!(wire_type(content.ty()), Type::Scalar(Scalar::Binary))
        {
            Self::Text
        } else {
            Self::Binary
        }
    }
}

fn media_type(value: &str) -> String {
    value.split(';').next().unwrap_or_default().trim().to_ascii_lowercase()
}

struct Payload<'f> {
    media: &'f str,
    encoding: Encoding,
    fields: Vec<usize>,
    /// Fields required when this representation is used.
    required: Vec<usize>,
    /// Whether this multipart representation uses an object of arbitrary parts.
    map: bool,
}

struct ResultBody<'f> {
    media: &'f str,
    encoding: Encoding,
    ty: JavaType,
}

struct ResultStatus<'f> {
    status: &'f str,
    bodies: Vec<ResultBody<'f>>,
}

struct Operation<'f> {
    method: Method<'f>,
    fields: Fields<'f>,
    parameters: Vec<(usize, Parameter)>,
    payloads: Vec<Payload<'f>>,
    successes: Vec<ResultStatus<'f>>,
    errors: Vec<ResultStatus<'f>>,
}

impl<'f> Sdk<'f> {
    pub fn client(&mut self, forge: &'f Forge) -> Result<(), Err> {
        let root = forge.groups().next().expect("Forge always has a root group");
        let mut out = self.source("");
        out.open("public final class Client");
        out.line("private final Transport transport;");
        out.blank();
        out.open("public Client()");
        out.line("this(ClientOptions.builder().build());");
        out.close();
        out.blank();
        out.open("public Client(ClientOptions options)");
        out.line(format_args!(
            "this.transport = new Transport(options, {});",
            literal(&forge.base_url)
        ));
        out.close();
        self.group(&mut out, root, forge)?;
        out.close();
        self.add("Client", out);
        Ok(())
    }

    fn group(&mut self, out: &mut Source, group: Group<'f>, forge: &'f Forge) -> Result<(), Err> {
        let mut names = Names::with_reserved(RESERVED_MEMBERS);
        let mut children = Vec::new();
        for child in group.children() {
            let member = names.take(identifier(child.name().camel()));
            let prefix: String = child.path().map(Name::pascal).collect();
            let class = self.class_names.take(identifier(format!("{prefix}Client")));
            out.blank();
            out.doc(child.description());
            out.open(format_args!("public {class} {member}()"));
            out.line(format_args!("return new {class}(transport);"));
            out.close();
            children.push((child, class));
        }
        let mut methods = Names::with_reserved(RESERVED_MEMBERS);
        for method in group.methods() {
            let method_name = methods.take(identifier(method.name().camel()));
            let group_prefix: String = group.path().map(Name::pascal).collect();
            let prefix = format!("{group_prefix}{}", method.name().pascal());
            let request = self.class_names.take(identifier(format!("{prefix}Request")));
            let mut operation = self
                .operation(method, &prefix)
                .map_err(|error| format!("{} {}: {error}", method.http_method().as_str(), method.path()))?;
            let short_overload = !names.0.contains(&method_name)
                && operation.fields.entries.iter().all(|field| !field.required)
                && !method.body().is_some_and(|body| body.is_required());
            self.render_operation(out, &operation, &method_name, &request, short_overload, forge);
            operation.fields.entries.sort_by(|a, b| a.name.cmp(&b.name));
            let mut request_file = self.source("requests");
            operation
                .fields
                .render_request(&mut request_file, &request, method.summary());
            self.add(&request, request_file);
        }
        for (child, class) in children {
            out.blank();
            out.doc(child.description());
            out.open(format_args!("public static final class {class}"));
            out.line("private final Transport transport;");
            out.blank();
            out.open(format_args!("private {class}(Transport transport)"));
            out.line("this.transport = transport;");
            out.close();
            self.group(out, child, forge)?;
            out.close();
        }
        Ok(())
    }

    fn operation(&mut self, method: Method<'f>, prefix: &str) -> Result<Operation<'f>, Err> {
        let mut fields = Fields::new();
        let mut params = Vec::new();
        if let Some(request) = method.request() {
            let object = match request {
                Type::Object(object) => Some(object),
                Type::Intersection(intersection) => match intersection.members().next() {
                    Some(Type::Object(object)) => Some(object),
                    _ => None,
                },
                _ => None,
            };
            for field in object.into_iter().flat_map(|object| object.fields()) {
                let parameter = match method.location(field) {
                    Some(Location::Path) => Parameter::Path,
                    Some(Location::Query { exploded }) => Parameter::Query { explode: exploded },
                    None => continue,
                };
                params.push((field, parameter));
            }
        }
        if let Some(headers) = method.headers() {
            params.extend(headers.fields().map(|field| (field, Parameter::Header)));
        }
        params.sort_by_key(|(field, param)| (field.wire_name(), matches!(param, Parameter::Header)));
        let parameters = params
            .into_iter()
            .map(|(field, parameter)| {
                let ty = self.java_type(field.ty(), &format!("{prefix}{}", field.name().pascal()), false);
                (fields.push(FieldSpec::new(field, ty)), parameter)
            })
            .collect();

        let mut payloads = Vec::new();
        if let Some(body) = method.body() {
            let single = body.contents().len() == 1;
            for content in body.contents() {
                let media = content.media_type();
                let encoding = Encoding::request(content);
                let mut payload = Payload {
                    media,
                    encoding,
                    fields: Vec::new(),
                    required: Vec::new(),
                    map: false,
                };
                if encoding == Encoding::Multipart
                    && let Some(properties) = object_fields(content.ty())
                    && !properties.is_empty()
                {
                    for field in properties.into_iter().filter(|field| !field.is_read_only()) {
                        let ty = self.java_type(field.ty(), &format!("{prefix}{}", field.name().pascal()), true);
                        let mut field = FieldSpec::new(field, ty);
                        let required = field.required;
                        field.required &= single && body.is_required();
                        let index = fields.push(field);
                        payload.fields.push(index);
                        if required {
                            payload.required.push(index);
                        }
                    }
                } else {
                    let name = if single {
                        "body".into()
                    } else {
                        format!("{}Body", Name::new(media).camel())
                    };
                    let hint = format!(
                        "{prefix}{}Body",
                        if single {
                            String::new()
                        } else {
                            Name::new(media).pascal()
                        }
                    );
                    let ty = match encoding {
                        Encoding::Json | Encoding::Form => self.java_type(content.ty(), &hint, false),
                        Encoding::Multipart => {
                            payload.map = true;
                            JavaType::multipart_map()
                        }
                        Encoding::Text => JavaType::scalar("String", "string"),
                        Encoding::Binary => JavaType::bytes(),
                    };
                    let index = fields.push(FieldSpec::body(
                        name,
                        ty,
                        single && body.is_required(),
                        content.description(),
                    ));
                    payload.fields.push(index);
                    payload.required.push(index);
                }
                payloads.push(payload);
            }
            if payloads.is_empty() && body.is_required() {
                return Err("required request body has no media type".into());
            }
        }
        let successes = self.results(method.responses(), prefix, false);
        let errors = self.results(method.errors(), &format!("{prefix}Error"), true);
        Ok(Operation {
            method,
            fields,
            parameters,
            payloads,
            successes,
            errors,
        })
    }

    fn results(
        &mut self,
        responses: impl Iterator<Item = Response<'f>>,
        hint: &str,
        errors: bool,
    ) -> Vec<ResultStatus<'f>> {
        let mut responses: Vec<_> = responses.collect();
        responses.sort_by_key(|response| {
            (
                response.status() == "default",
                response.status().ends_with("XX"),
                response.status(),
            )
        });
        let mut result = Vec::new();
        let sole = responses.len() == 1;
        for response in responses {
            let status = response.status();
            let json = response.json().map(|content| content.media_type());
            let mut contents: Vec<_> = response.contents().collect();
            // The preferred JSON type is also the fallback when the header is absent.
            contents.sort_by_key(|content| {
                let media = content.media_type();
                let wildcard = if media.starts_with("*/*") {
                    2
                } else {
                    u8::from(media.contains("/*"))
                };
                (Some(media) != json, wildcard, media)
            });
            let single = contents.len() == 1 || errors;
            let mut bodies = Vec::new();
            for content in contents {
                let media = content.media_type();
                let encoding = Encoding::response(content);
                if errors && encoding != Encoding::Json {
                    continue;
                }
                let status_name = if sole { "" } else { status };
                let media_name = if single {
                    String::new()
                } else {
                    Name::new(media).pascal()
                };
                let suffix = format!("{hint}{status_name}{media_name}");
                let ty = match encoding {
                    Encoding::Json => self.java_type(content.ty(), &suffix, false),
                    Encoding::Text => JavaType::scalar("String", "string"),
                    Encoding::Binary => JavaType::binary_response(),
                    Encoding::Multipart | Encoding::Form => unreachable!(),
                };
                bodies.push(ResultBody { media, encoding, ty });
            }
            result.push(ResultStatus { status, bodies });
        }
        result
    }

    fn render_operation(
        &mut self,
        out: &mut Source,
        operation: &Operation<'_>,
        method: &str,
        request: &str,
        short_overload: bool,
        forge: &Forge,
    ) {
        out.import("java.io.IOException");
        out.import("java.util.Objects");
        out.sdk_import(&format!("requests.{request}"));
        let mut variants = Vec::<Variant<'_>>::new();
        let mut names = Names::default();
        for body in operation.successes.iter().flat_map(|result| &result.bodies) {
            if variants.iter().all(|variant| variant.ty != body.ty) {
                variants.push(Variant::new(names.take(body.ty.variant_name()), body.ty.clone()));
            }
        }
        let wrapper = if variants.len() > 1 {
            let desired = request.strip_suffix("Request").unwrap_or(request);
            let name = self.class_names.take(format!("{desired}Result"));
            let mut source = self.source("models");
            response_class(&mut source, &name, &variants);
            self.add(&name, source);
            Some(name)
        } else {
            None
        };
        let return_type = match (&wrapper, variants.first()) {
            (Some(wrapper), _) => JavaType::model(wrapper).render(out),
            (_, Some(variant)) => variant.ty.render(out),
            _ => "void".to_owned(),
        };
        if short_overload {
            out.blank();
            out.doc(operation.method.summary());
            out.open(format_args!(
                "public {return_type} {method}() throws IOException, InterruptedException"
            ));
            let call = if return_type == "void" { "" } else { "return " };
            out.line(format_args!("{call}{method}({request}.builder().build());"));
            out.close();
        }
        out.blank();
        out.doc(if operation.method.description().is_empty() {
            operation.method.summary()
        } else {
            operation.method.description()
        });
        out.open(format_args!(
            "public {return_type} {method}({request} request) throws IOException, InterruptedException"
        ));
        out.line("Objects.requireNonNull(request, \"request\");");
        operation.send(out, forge);
        operation.receive(out, wrapper.as_deref(), &variants);
        out.close();
    }
}

impl Operation<'_> {
    fn send(&self, out: &mut Source, forge: &Forge) {
        let path = self.method.path();
        let mut pieces = Vec::new();
        let mut tail = path;
        while let Some((before, after)) = tail.split_once('{')
            && let Some((key, rest)) = after.split_once('}')
        {
            let field = self.parameters.iter().find_map(|&(index, parameter)| {
                let field = &self.fields.entries[index];
                (matches!(parameter, Parameter::Path) && field.wire_name == key).then_some(field)
            });
            let Some(field) = field else { break };
            if !before.is_empty() {
                pieces.push(literal(before));
            }
            pieces.push(format!("Transport.pathParameter(request.{}())", field.name));
            tail = rest;
        }
        if !tail.is_empty() || pieces.is_empty() {
            pieces.push(literal(tail));
        }
        out.line(format_args!("String path = {};", pieces.join(" + ")));
        out.line(format_args!(
            "Transport.Request http = transport.request({}, path);",
            literal(self.method.http_method().as_str()),
        ));
        let mut accepts: Vec<_> = self
            .successes
            .iter()
            .flat_map(|status| status.bodies.iter().map(|body| body.media))
            .collect();
        accepts.sort_unstable();
        accepts.dedup();
        if !accepts.is_empty() {
            out.line(format_args!(
                "http.headerIfAbsent(\"Accept\", {});",
                literal(&accepts.join(", "))
            ));
        }

        for &(index, parameter) in &self.parameters {
            let field = &self.fields.entries[index];
            let wire = literal(field.wire_name);
            let id = &field.name;
            let call = match parameter {
                Parameter::Path => continue,
                Parameter::Query { explode } => format!("http.query({wire}, request.{id}(), {explode});"),
                Parameter::Header => format!("http.header({wire}, request.{id}());"),
            };
            if !field.required {
                out.open(format_args!("if (request.{}())", field.presence()));
            }
            out.line(call);
            if !field.required {
                out.close();
            }
        }

        if let Some(requirements) = self.method.security().and_then(Json::as_array) {
            let alternatives: Vec<_> = requirements
                .iter()
                .filter_map(|requirement| {
                    let mut credentials: Vec<_> = requirement.as_object()?.iter().collect();
                    if credentials.is_empty() {
                        return None;
                    }
                    credentials.sort_by_key(|(name, _)| name);
                    credentials
                        .into_iter()
                        .map(|(name, _)| credential(forge.security_schemes()?, name))
                        .collect::<Option<Vec<_>>>()
                        .map(|entries| format!("new Transport.Credential[] {{{}}}", entries.join(", ")))
                })
                .collect();
            if !alternatives.is_empty() {
                out.line(format_args!(
                    "transport.authenticate(http, {});",
                    alternatives.join(", ")
                ));
            }
        }

        self.send_body(out);
        out.line("BinaryResponse response = transport.send(http);");
    }

    fn send_body(&self, out: &mut Source) {
        let multiple = self.payloads.len() > 1;
        if multiple {
            out.line("boolean bodySet = false;");
        }
        for payload in &self.payloads {
            let fields: Vec<_> = payload
                .fields
                .iter()
                .map(|&index| &self.fields.entries[index])
                .collect();
            let optional = fields.iter().all(|field| !field.required);
            let guarded = optional && (multiple || !self.method.body().is_some_and(|body| body.is_required()));
            if guarded {
                let conditions: Vec<_> = fields
                    .iter()
                    .map(|field| format!("request.{}()", field.presence()))
                    .collect();
                if conditions.is_empty() {
                    continue;
                }
                out.open(format_args!("if ({})", conditions.join(" || ")));
            }
            if multiple {
                out.open("if (bodySet)");
                out.line("throw new IllegalArgumentException(\"Choose one request body media type\");");
                out.close();
                out.line("bodySet = true;");
            }
            for &index in &payload.required {
                let field = &self.fields.entries[index];
                if !field.required {
                    out.open(format_args!("if (!request.{}())", field.presence()));
                    out.line(format_args!(
                        "throw new IllegalArgumentException(\"Missing required field {}\");",
                        field.name
                    ));
                    out.close();
                }
            }
            let media = literal(payload.media);
            if payload.encoding == Encoding::Multipart && !payload.map {
                out.line("Transport.Multipart multipart = new Transport.Multipart();");
                for field in fields {
                    if !field.required {
                        out.open(format_args!("if (request.{}())", field.presence()));
                    }
                    out.line(format_args!(
                        "multipart.add({}, request.{}());",
                        literal(field.wire_name),
                        field.name
                    ));
                    if !field.required {
                        out.close();
                    }
                }
                out.line("http.multipart(multipart);");
            } else {
                let field = &fields[0].name;
                let call = match payload.encoding {
                    Encoding::Json => format!("http.json({media}, request.{field}());"),
                    Encoding::Form => format!("http.form({media}, request.{field}());"),
                    Encoding::Text => format!("http.text({media}, request.{field}());"),
                    Encoding::Binary => format!("http.body({media}, request.{field}());"),
                    Encoding::Multipart => format!("http.multipart(request.{field}());"),
                };
                out.line(call);
            }
            if guarded {
                out.close();
            }
        }
        if multiple && self.method.body().is_some_and(|body| body.is_required()) {
            out.open("if (!bodySet)");
            out.line("throw new IllegalArgumentException(\"Missing request body\");");
            out.close();
        }
    }

    fn receive(&self, out: &mut Source, wrapper: Option<&str>, variants: &[Variant<'_>]) {
        out.line("int status = response.statusCode();");
        for result in &self.successes {
            let condition = status_condition(result.status);
            out.open(format_args!("if ({condition})"));
            if result.bodies.is_empty() {
                let value = if variants.is_empty() { "" } else { " null" };
                out.line(format_args!("return{value};"));
            } else if result.bodies.iter().all(|body| body.encoding == Encoding::Binary) {
                return_body(out, &result.bodies[0], wrapper, variants);
            } else {
                for (i, body) in result.bodies.iter().enumerate() {
                    let condition = media_condition(i, body.media);
                    out.open(format_args!("if ({condition})"));
                    return_body(out, body, wrapper, variants);
                    out.close();
                }
                out.line("throw Transport.error(response, null);");
            }
            out.close();
        }
        for result in &self.errors {
            let condition = status_condition(result.status);
            if result.status != "default" {
                out.open(format_args!("if ({condition})"));
            }
            for (i, body) in result.bodies.iter().enumerate() {
                let condition = media_condition(i, body.media);
                out.open(format_args!("if ({condition})"));
                let decode = body.ty.decoder(out);
                out.line(format_args!(
                    "throw Transport.error(response, raw -> Json.decode(Json.parse(raw.body()), {decode}));"
                ));
                out.close();
            }
            if result.status != "default" {
                out.line("throw Transport.error(response, null);");
                out.close();
            }
        }
        out.line("throw Transport.error(response, null);");
    }
}

fn media_condition(index: usize, media: &str) -> String {
    let check = format!("Transport.mediaMatches(response, {})", literal(media));
    if index == 0 {
        format!("response.contentType() == null || {check}")
    } else {
        check
    }
}

fn return_body(out: &mut Source, body: &ResultBody<'_>, wrapper: Option<&str>, variants: &[Variant<'_>]) {
    let decoded = match body.encoding {
        Encoding::Binary => "response".to_owned(),
        Encoding::Text => {
            out.import("java.nio.charset.StandardCharsets");
            "new String(response.body(), StandardCharsets.UTF_8)".to_owned()
        }
        Encoding::Json => format!("Transport.json(response, {})", body.ty.decoder(out)),
        Encoding::Multipart | Encoding::Form => unreachable!(),
    };
    if let Some(wrapper) = wrapper {
        let variant = variants
            .iter()
            .find(|variant| variant.ty == body.ty)
            .expect("known response type");
        out.line(format_args!("return {wrapper}.of{}({decoded});", variant.name));
    } else {
        out.line(format_args!("return {decoded};"));
    }
}

fn status_condition(status: &str) -> String {
    if let Ok(code) = status.parse::<u16>() {
        format!("status == {code}")
    } else if let Some(class) = status.strip_suffix("XX").and_then(|code| code.parse::<u16>().ok()) {
        format!("status / 100 == {class}")
    } else {
        format!("{}.equals(Integer.toString(status))", literal(status))
    }
}

fn credential(schemes: &Json, name: &str) -> Option<String> {
    let mut scheme = schemes.get(name)?;
    for _ in 0..32 {
        if let Some(reference) = scheme.get("$ref").and_then(Json::as_str) {
            let target = reference
                .strip_prefix("#/components/securitySchemes/")?
                .replace("~1", "/")
                .replace("~0", "~");
            scheme = schemes.get(&target)?;
        } else {
            return match scheme.get("type")?.as_str()? {
                "apiKey" => {
                    let location = scheme.get("in")?.as_str()?;
                    if !matches!(location, "header" | "query" | "cookie") {
                        return None;
                    }
                    let field = scheme.get("name")?.as_str()?;
                    Some(format!(
                        "new Transport.Credential({}, {}, {}, false)",
                        literal(name),
                        literal(location),
                        literal(field)
                    ))
                }
                "http" if scheme.get("scheme")?.as_str()?.eq_ignore_ascii_case("bearer") => {
                    Some("new Transport.Credential(\"\", \"header\", \"Authorization\", true)".into())
                }
                "oauth2" | "openIdConnect" => {
                    Some("new Transport.Credential(\"\", \"header\", \"Authorization\", true)".into())
                }
                _ => None,
            };
        }
    }
    None
}
