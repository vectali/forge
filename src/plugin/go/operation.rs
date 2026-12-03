use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::security::Credential;
use crate::{Body, Content, Field, Group, Location, Method, Name, Scalar, SecurityScheme, Type};

use super::file::{self, File, Source};
use super::models::{is_nullable, object_shape, resolve};
use super::{Names, Sdk, exported, quote};

impl<'f> Sdk<'f, '_> {
    pub(super) fn operations(&mut self, group: Group<'f>) -> Option<File> {
        let root = group.parent().is_none();
        if root && group.methods().len() == 0 {
            return None;
        }
        let mut source = Source::default();
        if !root {
            self.service(group, &mut source.body);
        }
        let receiver = self.group_names[&group].service.clone();
        let method_prefix = receiver.strip_suffix("Service").unwrap_or(&receiver);
        let mut methods: Vec<_> = group.methods().collect();
        methods.sort_by_key(|method| &self.group_names[&group].methods[method]);
        for method in methods {
            let name = self.group_names[&group].methods[&method].clone();
            let prefix = if root {
                name.clone()
            } else {
                format!("{method_prefix}{name}")
            };
            self.operation(&mut source, &receiver, &name, &prefix, method);
        }
        Some(File::source(&self.group_names[&group].file, self.package, source))
    }

    fn operation(&mut self, source: &mut Source, receiver: &str, name: &str, prefix: &str, method: Method<'f>) {
        source.import("context");
        let request = self.request(source, prefix, method);
        let response = self.response(source, prefix, method);
        let mut accept = BTreeSet::new();
        accept.extend(
            method
                .responses()
                .flat_map(|response| response.contents())
                .map(|content| content.media_type()),
        );
        let accept = accept.into_iter().collect::<Vec<_>>().join(", ");
        let mut security = String::new();
        self.security(&mut security, method);
        source.body.push('\n');
        let description = if method.summary().is_empty() {
            method.description()
        } else {
            method.summary()
        };
        let fallback;
        let description = if description.trim().is_empty() {
            fallback = format!("sends {} {}.", method.http_method().as_str(), method.path());
            &fallback
        } else {
            description
        };
        file::doc(&mut source.body, name, description);
        if method.is_deprecated() {
            source
                .body
                .push_str("//\n// Deprecated: This operation is deprecated in the API description.\n");
        }
        write!(source.body, "func (c *{receiver}) {name}(ctx context.Context").unwrap();
        if let Some(request) = &request {
            write!(source.body, ", request {}", request.name).unwrap();
        }
        let signature = response.signature();
        writeln!(source.body, ") {signature} {{").unwrap();
        if let Success::Json(ty) = &response {
            writeln!(source.body, "\tvar zero {ty}").unwrap();
        }
        let path = quote(method.path());
        let accept = if accept.is_empty() {
            String::new()
        } else {
            format!(", accept: {}", quote(&accept))
        };
        writeln!(source.body, "\tout := outgoing{{path: {path}{accept}}}").unwrap();
        if let Some(request) = request {
            request.encode(source, response.failure());
        }
        let method = quote(method.http_method().as_str());
        let call = format!("c.transport.do(ctx, {method}, out, {security})");
        response.call(source, &call);
        source.body.push_str("}\n");
    }

    fn request(&mut self, source: &mut Source, prefix: &str, method: Method<'f>) -> Option<Request<'f>> {
        let mut params = Vec::new();
        if let Some(ty) = method.request() {
            parameters(ty, method, &mut params);
        }
        if let Some(headers) = method.headers() {
            params.extend(headers.fields().map(|field| (field, Param::Header)));
        }
        params.sort_by_key(|(field, param)| (*param, field.wire_name()));
        let mut names = Names::default();
        let mut fields = Vec::new();
        let mut params_out = Vec::new();
        for (field, param) in params {
            let name = names.take(exported(field.name(), "Param"));
            let ty = self.ty(source, field.ty(), &format!("{prefix}{name}"));
            let optional = !field.is_required() && param != Param::Path && !is_nullable(field.ty());
            let optional_nullable = !field.is_required() && param != Param::Path && is_nullable(field.ty());
            let go_ty = if optional { format!("*{ty}") } else { ty };
            fields.push(file::Field::new(&name, go_ty));
            params_out.push(Parameter {
                name,
                field,
                param,
                optional: optional || optional_nullable,
            });
        }
        let body = method
            .body()
            .and_then(|body| self.bodies(source, prefix, body, &mut names));
        if let Some(body) = &body {
            for variant in &body.variants {
                let ty = if body.required && body.variants.len() == 1 {
                    variant.ty.clone()
                } else {
                    format!("*{}", variant.ty)
                };
                fields.push(file::Field::new(&variant.name, ty));
            }
        }
        if fields.is_empty() {
            return None;
        }
        fields.sort_by(|a, b| a.name.cmp(&b.name));
        let name = self.names.take(format!("{prefix}Request"));
        writeln!(
            source.body,
            "\n// {name} holds the parameters and body of this operation.\ntype {name} struct {{"
        )
        .unwrap();
        file::fields(&mut source.body, &fields);
        source.body.push_str("}\n");
        Some(Request {
            name,
            params: params_out,
            body,
        })
    }

    fn bodies(&mut self, source: &mut Source, prefix: &str, body: Body<'f>, names: &mut Names) -> Option<RequestBody> {
        let mut raw = Vec::new();
        let mut typed = Vec::new();
        for content in body.contents() {
            if content.is_json()
                || media_base(content.media_type()).eq_ignore_ascii_case("multipart/form-data")
                    && object_shape(content.ty()).is_some()
            {
                typed.push(content);
            } else {
                raw.push(content.media_type());
            }
        }
        let count = typed.len() + usize::from(!raw.is_empty());
        if count == 0 {
            return None;
        }
        let mut variants = Vec::new();
        let json_count = typed.iter().filter(|content| content.is_json()).count();
        for content in typed {
            let hint = if count == 1 {
                "Body".to_owned()
            } else if content.is_json() && json_count > 1 {
                exported(&Name::new(content.media_type()), "JSON")
            } else if content.is_json() {
                "JSON".to_owned()
            } else {
                "Multipart".to_owned()
            };
            let name = names.take(hint);
            let variant = if content.is_json() {
                let ty = self.ty(source, content.ty(), &format!("{prefix}{name}"));
                BodyVariant {
                    name,
                    ty,
                    kind: BodyKind::Json(quote(content.media_type())),
                }
            } else {
                let ty = self.names.take(format!("{prefix}{name}"));
                self.multipart(source, &ty, content);
                BodyVariant {
                    name,
                    ty,
                    kind: BodyKind::Multipart,
                }
            };
            variants.push(variant);
        }
        if !raw.is_empty() {
            let hint = if count == 1 { "Body" } else { "Raw" };
            variants.push(BodyVariant {
                name: names.take(hint.to_owned()),
                ty: "RawRequest".to_owned(),
                kind: BodyKind::Raw(raw.into_iter().map(quote).collect::<Vec<_>>().join(", ")),
            });
        }
        Some(RequestBody {
            required: body.is_required(),
            variants,
        })
    }

    fn multipart(&mut self, source: &mut Source, name: &str, content: Content<'f>) {
        let shape = object_shape(content.ty()).unwrap();
        let mut names = Names::reserved(&["AdditionalProperties"]);
        let mut fields = Vec::new();
        let mut parts = Vec::new();
        for (wire, field) in shape.fields {
            let field_name = names.take(exported(field.field.name(), "Part"));
            let ty = field.field.ty();
            let declared = content
                .part_content_type(wire)
                .or_else(|| field.field.content_media_type());
            let (part, go_ty) = self.part(source, ty, &format!("{name}{field_name}"), declared);
            let optional = !field.required && !part.repeated && (part.file || !is_nullable(ty));
            let go_ty = if optional { format!("*{go_ty}") } else { go_ty };
            let check = optional || (!field.required && !part.file && is_nullable(ty));
            parts.push((wire, field_name.clone(), part, check, optional));
            fields.push(file::Field::new(field_name, go_ty));
        }
        let extra = shape
            .extra
            .map(|ty| self.part(source, ty, &format!("{name}AdditionalProperty"), None));
        if let Some((_, ty)) = &extra {
            fields.push(file::Field::new("AdditionalProperties", format!("map[string]{ty}")));
        }
        source.import("mime/multipart");
        let out = &mut source.body;
        writeln!(out, "\n// {name} contains the multipart fields of this operation.").unwrap();
        if fields.is_empty() {
            writeln!(out, "type {name} struct{{}}").unwrap();
        } else {
            writeln!(out, "type {name} struct {{").unwrap();
            file::fields(out, &fields);
            out.push_str("}\n");
        }
        writeln!(out, "\nfunc (v {name}) writeMultipart(form *multipart.Writer) error {{").unwrap();
        for (wire, name, part, check, dereference) in &parts {
            let reference = format!("v.{name}");
            let value = if *dereference {
                format!("*{reference}")
            } else {
                reference.clone()
            };
            if *check {
                let condition = if *dereference {
                    format!("{reference} != nil")
                } else {
                    format!("len({reference}) != 0")
                };
                writeln!(out, "\tif {condition} {{").unwrap();
            }
            part.write(out, &quote(wire), &value, 1 + usize::from(*check));
            if *check {
                out.push_str("\t}\n");
            }
        }
        if let Some((extra, _)) = extra {
            out.push_str("\tfor _, key := range sortedKeys(v.AdditionalProperties) {\n");
            if !parts.is_empty() {
                let wires = parts
                    .iter()
                    .map(|(wire, ..)| quote(wire))
                    .collect::<Vec<_>>()
                    .join(", ");
                writeln!(out, "\t\tswitch key {{\n\t\tcase {wires}:\n\t\t\tcontinue\n\t\t}}").unwrap();
            }
            extra.write(out, "key", "v.AdditionalProperties[key]", 2);
            out.push_str("\t}\n");
        }
        out.push_str("\treturn nil\n}\n");
    }

    fn part(&mut self, source: &mut Source, ty: Type<'f>, hint: &str, declared: Option<&str>) -> (Part, String) {
        let (element, repeated) = match resolve(ty) {
            Type::Array(array) => (array.elem(), true),
            _ => (ty, false),
        };
        let element = if let Type::Union(union) = resolve(element) {
            super::models::nullable_member(union).unwrap_or(element)
        } else {
            element
        };
        let resolved = resolve(element);
        let concrete = declared.and_then(|types| {
            types
                .split(',')
                .map(str::trim)
                .find(|ty| !ty.is_empty() && !ty.contains('*'))
        });
        let file = matches!(resolved, Type::Scalar(Scalar::Binary))
            || matches!(resolved, Type::Scalar(Scalar::Unknown)) && !concrete.is_some_and(crate::method::is_json);
        let default_type = match resolved {
            _ if file => "application/octet-stream",
            Type::Scalar(Scalar::Bytes) => "application/octet-stream",
            Type::Scalar(_) | Type::Enum(_) => "text/plain",
            _ => "application/json",
        };
        let ty = if file {
            if repeated {
                "[]File".to_owned()
            } else {
                "File".to_owned()
            }
        } else {
            self.ty(source, ty, hint)
        };
        (
            Part {
                repeated,
                file,
                content_type: quote(concrete.unwrap_or(default_type)),
            },
            ty,
        )
    }

    fn response(&mut self, source: &mut Source, prefix: &str, method: Method<'f>) -> Success {
        let mut variants = Vec::new();
        let mut all_content = 0;
        let mut names = Names::default();
        for response in method.responses() {
            let contents = response.contents();
            all_content += contents.len();
            for content in contents.filter(|content| content.is_json()) {
                let status = response.status();
                if !valid_status(status) && status != "2XX" {
                    continue;
                }
                let base = media_base(content.media_type());
                let suffix = if response.contents().filter(|entry| entry.is_json()).count() > 1
                    && !base.eq_ignore_ascii_case("application/json")
                {
                    exported(&Name::new(base), "JSON")
                } else {
                    String::new()
                };
                let field = names.take(format!("Status{}{suffix}", status.to_ascii_uppercase()));
                let ty = self.ty(source, content.ty(), &format!("{prefix}{field}"));
                variants.push(Variant {
                    status: status.to_owned(),
                    field,
                    ty,
                    media_type: content.media_type().to_owned(),
                });
            }
        }
        if variants.len() == 1 && all_content == 1 && method.responses().len() == 1 {
            return Success::Json(variants.remove(0).ty);
        }
        if variants.is_empty() {
            return if all_content == 0 && method.responses().len() != 0 {
                Success::Empty
            } else {
                Success::Binary
            };
        }
        // Exact codes override ranges, including codes with no JSON body.
        let statuses = method
            .responses()
            .map(|response| response.status().to_owned())
            .collect();
        let name = self.names.take(format!("{prefix}Response"));
        writeln!(source.body, "\n// {name} contains the response metadata and decoded JSON variant.\ntype {name} struct {{\n\tBinaryResponse").unwrap();
        let fields = variants
            .iter()
            .map(|variant| file::Field::new(&variant.field, format!("*{}", variant.ty)))
            .collect::<Vec<_>>();
        file::fields(&mut source.body, &fields);
        source.body.push_str("}\n");
        Success::Multiple {
            name,
            variants,
            statuses,
        }
    }

    fn security(&self, out: &mut String, method: Method<'f>) {
        if method.security().is_empty() {
            out.push_str("nil");
            return;
        }
        out.push_str("[][]authScheme{\n");
        for alternative in method.security() {
            if alternative.is_empty() {
                out.push_str("\t\t{},\n");
                continue;
            }
            out.push_str("\t\t{\n");
            for name in alternative.keys() {
                let (kind, wire) = match self.forge.security_scheme(name).and_then(SecurityScheme::credential) {
                    Some(Credential::Bearer) => ("authBearer", None),
                    Some(Credential::Basic) => ("authBasic", None),
                    Some(Credential::Header(wire)) => ("authHeader", Some(wire)),
                    Some(Credential::Query(wire)) => ("authQuery", Some(wire)),
                    Some(Credential::Cookie(wire)) => ("authCookie", Some(wire)),
                    Some(Credential::MutualTls) => ("authTransport", None),
                    None => ("authUnsupported", None),
                };
                write!(out, "\t\t\t{{kind: {kind}, name: {}", quote(name)).unwrap();
                if let Some(wire) = wire {
                    write!(out, ", wire: {}", quote(wire)).unwrap();
                }
                out.push_str("},\n");
            }
            out.push_str("\t\t},\n");
        }
        out.push_str("\t}");
    }
}

fn valid_status(status: &str) -> bool {
    status.len() == 3 && status.bytes().all(|b| b.is_ascii_digit())
}

fn media_base(media_type: &str) -> &str {
    media_type.split(';').next().unwrap_or_default().trim()
}

fn parameters<'f>(ty: Type<'f>, method: Method<'f>, params: &mut Vec<(Field<'f>, Param)>) {
    match ty {
        Type::Object(object) => params.extend(object.fields().filter_map(|field| {
            let param = match method.location(field)? {
                Location::Path => Param::Path,
                Location::Query { exploded } => Param::Query(exploded),
            };
            Some((field, param))
        })),
        Type::Intersection(intersection) => {
            for member in intersection.members() {
                parameters(member, method, params);
            }
        }
        _ => {}
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Param {
    Path,
    Query(bool),
    Header,
}

struct Parameter<'f> {
    name: String,
    field: Field<'f>,
    param: Param,
    optional: bool,
}

struct Request<'f> {
    name: String,
    params: Vec<Parameter<'f>>,
    body: Option<RequestBody>,
}

impl Request<'_> {
    fn encode(&self, source: &mut Source, failure: &str) {
        if self.params.iter().any(|param| matches!(param.param, Param::Query(_))) {
            source.import("net/url");
            source.body.push_str("\tout.query = make(url.Values)\n");
        }
        if self.params.iter().any(|param| param.param == Param::Header) {
            source.import("net/http");
            source.body.push_str("\tout.headers = make(http.Header)\n");
        }
        if !self.params.is_empty() {
            source.import("fmt");
        }
        for (index, param) in self.params.iter().enumerate() {
            let name = &param.name;
            let wire = quote(param.field.wire_name());
            let value = format!("request.{name}");
            let out = &mut source.body;
            let error = format!("fmt.Errorf(\"encode parameter %q: %w\", {wire}, err)");
            match param.param {
                Param::Path => {
                    source.imports.insert("strings");
                    writeln!(out, "\tpath{index}, err := pathParameter({value})\n\tif err != nil {{\n\t\treturn {failure}{error}\n\t}}").unwrap();
                    let placeholder = quote(&format!("{{{}}}", param.field.wire_name()));
                    writeln!(
                        out,
                        "\tout.path = strings.ReplaceAll(out.path, {placeholder}, path{index})"
                    )
                    .unwrap();
                }
                Param::Query(exploded) => param.encode(
                    out,
                    &value,
                    &format!("queryParameter(out.query, {wire}, {value}, {exploded})"),
                    failure,
                    &error,
                ),
                Param::Header => param.encode(
                    out,
                    &value,
                    &format!("headerParameter(out.headers, {wire}, {value})"),
                    failure,
                    &error,
                ),
            }
        }
        if let Some(body) = &self.body {
            body.encode(source, failure);
        }
    }
}

impl Parameter<'_> {
    fn encode(&self, out: &mut String, value: &str, call: &str, failure: &str, error: &str) {
        let tab = if self.optional { "\t\t" } else { "\t" };
        if self.optional {
            let test = if is_nullable(self.field.ty()) {
                format!("len({value}) != 0")
            } else {
                format!("{value} != nil")
            };
            writeln!(out, "\tif {test} {{").unwrap();
        }
        writeln!(
            out,
            "{tab}if err := {call}; err != nil {{\n{tab}\treturn {failure}{error}\n{tab}}}"
        )
        .unwrap();
        if self.optional {
            out.push_str("\t}\n");
        }
    }
}

struct RequestBody {
    required: bool,
    variants: Vec<BodyVariant>,
}

struct BodyVariant {
    name: String,
    ty: String,
    kind: BodyKind,
}

enum BodyKind {
    Json(String),
    Multipart,
    Raw(String),
}

impl RequestBody {
    fn encode(&self, source: &mut Source, failure: &str) {
        let multiple = self.variants.len() > 1;
        if multiple {
            source.import("errors");
            source.body.push_str("\tbodies := 0\n");
            for variant in &self.variants {
                writeln!(
                    source.body,
                    "\tif request.{} != nil {{\n\t\tbodies++\n\t}}",
                    variant.name
                )
                .unwrap();
            }
            writeln!(
                source.body,
                "\tif bodies > 1 {{\n\t\treturn {failure}errors.New(\"select one request body\")\n\t}}"
            )
            .unwrap();
            if self.required {
                writeln!(
                    source.body,
                    "\tif bodies == 0 {{\n\t\treturn {failure}errors.New(\"request body is required\")\n\t}}"
                )
                .unwrap();
            }
        }
        let optional = multiple || !self.required;
        let tab = if optional { "\t\t" } else { "\t" };
        let out = &mut source.body;
        for variant in &self.variants {
            let value = format!("request.{}", variant.name);
            if optional {
                writeln!(out, "\tif {value} != nil {{").unwrap();
            }
            match &variant.kind {
                BodyKind::Json(media_type) => {
                    writeln!(out, "{tab}body, err := jsonBody({value})\n{tab}if err != nil {{\n{tab}\treturn {failure}err\n{tab}}}").unwrap();
                    writeln!(out, "{tab}out.body, out.contentType = body, {media_type}").unwrap();
                }
                BodyKind::Multipart => {
                    writeln!(out, "{tab}body, contentType := multipartBody({value}.writeMultipart)\n{tab}defer body.Close()\n{tab}out.body, out.contentType = body, contentType").unwrap();
                }
                BodyKind::Raw(types) => {
                    let dereference = if optional { "*" } else { "" };
                    writeln!(out, "{tab}body, contentType, err := rawBody({dereference}{value}, {types})\n{tab}if err != nil {{\n{tab}\treturn {failure}err\n{tab}}}").unwrap();
                    writeln!(out, "{tab}out.body, out.contentType = body, contentType").unwrap();
                }
            }
            if optional {
                out.push_str("\t}\n");
            }
        }
    }
}

struct Part {
    repeated: bool,
    file: bool,
    content_type: String,
}

impl Part {
    fn write(&self, out: &mut String, wire: &str, value: &str, depth: usize) {
        let tab = "\t".repeat(depth);
        let function = if self.file { "filePart" } else { "valuePart" };
        let content_type = &self.content_type;
        if self.repeated {
            writeln!(out, "{tab}for _, item := range {value} {{").unwrap();
        }
        let indent = if self.repeated { "\t" } else { "" };
        let value = if self.repeated { "item" } else { value };
        writeln!(out, "{tab}{indent}if err := {function}(form, {wire}, {content_type}, {value}); err != nil {{\n{tab}{indent}\treturn err\n{tab}{indent}}}").unwrap();
        if self.repeated {
            writeln!(out, "{tab}}}").unwrap();
        }
    }
}

enum Success {
    Empty,
    Binary,
    Json(String),
    Multiple {
        name: String,
        variants: Vec<Variant>,
        statuses: Vec<String>,
    },
}

struct Variant {
    status: String,
    field: String,
    ty: String,
    media_type: String,
}

impl Success {
    fn signature(&self) -> String {
        match self {
            Self::Empty => "error".to_owned(),
            Self::Binary => "(*BinaryResponse, error)".to_owned(),
            Self::Json(ty) => format!("({ty}, error)"),
            Self::Multiple { name, .. } => format!("(*{name}, error)"),
        }
    }

    fn failure(&self) -> &'static str {
        match self {
            Self::Empty => "",
            Self::Json(_) => "zero, ",
            _ => "nil, ",
        }
    }

    fn call(&self, source: &mut Source, call: &str) {
        let out = &mut source.body;
        match self {
            Self::Empty => {
                writeln!(
                    out,
                    "\tif _, err := {call}; err != nil {{\n\t\treturn err\n\t}}\n\treturn nil"
                )
                .unwrap();
            }
            Self::Binary => {
                writeln!(out, "\treturn {call}").unwrap();
            }
            Self::Json(ty) => {
                writeln!(out, "\tresponse, err := {call}\n\tif err != nil {{\n\t\treturn zero, err\n\t}}\n\treturn decodeJSON[{ty}](response)").unwrap();
            }
            Self::Multiple {
                name,
                variants,
                statuses,
            } => {
                writeln!(
                    out,
                    "\tresponse, err := {call}\n\tif err != nil {{\n\t\treturn nil, err\n\t}}"
                )
                .unwrap();
                writeln!(out, "\tresult := &{name}{{BinaryResponse: *response}}\n\tswitch {{").unwrap();
                let mut ordered: Vec<_> = statuses.iter().collect();
                ordered.sort_by_key(|status| status.ends_with("XX"));
                for status in ordered {
                    if status == "2XX" {
                        out.push_str("\tdefault:\n");
                    } else if valid_status(status) {
                        writeln!(out, "\tcase response.StatusCode == {status}:").unwrap();
                    } else {
                        continue;
                    }
                    let entries: Vec<_> = variants.iter().filter(|variant| variant.status == *status).collect();
                    for variant in entries {
                        let Variant {
                            field, ty, media_type, ..
                        } = variant;
                        writeln!(
                            out,
                            "\t\tif matchesMediaType(response.ContentType, {}) {{",
                            quote(media_type)
                        )
                        .unwrap();
                        writeln!(out, "\t\t\tvalue, err := decodeJSON[{ty}](response)\n\t\t\tif err != nil {{\n\t\t\t\treturn nil, err\n\t\t\t}}\n\t\t\tresult.{field} = &value\n\t\t}}").unwrap();
                    }
                }
                out.push_str("\t}\n\treturn result, nil\n");
            }
        }
    }
}
