use std::collections::{BTreeSet, HashMap, HashSet};

use crate::{Body, Field, Forge, Location, Method, Name, SecurityScheme};

use super::models::{Mode, Models};
use super::{Names, doc, line, literal, pascal, snake};

pub(super) fn client<'f>(forge: &'f Forge, models: &mut Models<'f>) -> String {
    let groups: Vec<_> = forge.groups().collect();
    let mut classes = Names::new(&["Client"]);
    let mut operations = Names::new(&[]);
    let class_names: HashMap<_, _> = groups
        .iter()
        .map(|&group| {
            let name = if group.parent().is_none() {
                "Client".into()
            } else {
                let name: String = group.path().map(pascal).collect();
                classes.claim(&name)
            };
            (group, name)
        })
        .collect();
    let mut constants = String::new();
    let mut body = String::new();
    for &group in groups.iter().rev() {
        let class = &class_names[&group];
        let mut attrs = Names::new(&[]);
        let methods: Vec<_> = group
            .methods()
            .map(|method| {
                let name = attrs.claim(&snake(method.name()));
                let hint = format!("{class}{}", pascal(method.name()));
                let constant = operations.claim(&format!("_{}", snake(&Name::new(&hint)).to_ascii_uppercase()));
                (method, name, hint, constant)
            })
            .collect();

        line(&mut body, 0, format_args!("class {class}:"));
        let description = if group.parent().is_none() {
            forge.description.as_str()
        } else {
            group.description()
        };
        doc(&mut body, 1, description);
        if group.parent().is_none() {
            constructor(&mut body, &forge.base_url);
        } else {
            line(&mut body, 1, "def __init__(self, transport: Transport) -> None:");
            line(&mut body, 2, "self._transport = transport");
        }
        for child in group.children() {
            let attr = attrs.claim(&snake(child.name()));
            let class = &class_names[&child];
            line(&mut body, 2, format_args!("self.{attr} = {class}(self._transport)"));
        }
        for (method, name, hint, constant) in methods {
            body.push('\n');
            let response = operation(&mut constants, models, forge, method, &hint, &constant);
            method_source(&mut body, models, method, &name, &hint, &constant, &response);
        }
        body.push_str("\n\n");
    }

    let mut out = String::from("from __future__ import annotations\n\n");
    if !constants.is_empty() {
        out.push_str("import typing as _t\n");
    }
    out.push_str("from collections.abc import Mapping\n\n");
    match (
        body.contains("_types."),
        body.contains("models.") || constants.contains("models."),
    ) {
        (true, true) => out.push_str("from . import _types, models\n"),
        (true, false) => out.push_str("from . import _types\n"),
        (false, true) => out.push_str("from . import models\n"),
        (false, false) => {}
    }
    if constants.is_empty() {
        out.push_str("from ._transport import Transport\n");
    } else {
        out.push_str("from ._transport import Operation, Transport\n");
    }
    out.push_str("\n\n");
    if !constants.is_empty() {
        out.push_str(&constants);
        out.push('\n');
    }
    out.push_str(body.trim_end());
    out.push('\n');
    out
}

fn constructor(out: &mut String, base_url: &str) {
    line(out, 1, "def __init__(");
    line(out, 2, "self,");
    line(out, 2, "*,");
    if base_url.starts_with("https://") || base_url.starts_with("http://") {
        line(out, 2, format_args!("base_url: str = {},", literal(base_url)));
    } else {
        line(out, 2, "base_url: str,");
    }
    line(out, 2, "timeout: float = 30.0,");
    line(out, 2, "token: str | None = None,");
    line(out, 2, "api_keys: Mapping[str, str] | None = None,");
    line(out, 2, "headers: Mapping[str, str] | None = None,");
    line(out, 1, ") -> None:");
    line(
        out,
        2,
        "self._transport = Transport(base_url, timeout, token, api_keys, headers)",
    );
}

fn operation<'f>(
    out: &mut String,
    models: &mut Models<'f>,
    forge: &Forge,
    method: Method<'f>,
    hint: &str,
    constant: &str,
) -> String {
    line(out, 0, format_args!("{constant} = Operation("));
    line(
        out,
        1,
        format_args!("method={},", literal(method.http_method().as_str())),
    );
    line(out, 1, format_args!("path={},", literal(method.path())));
    let mut accept = BTreeSet::new();
    let mut types = Vec::new();
    if method.responses().len() > 0 {
        line(out, 1, "responses={");
        for (i, response) in method.responses().enumerate() {
            let status = literal(response.status());
            if response.contents().len() == 0
                || matches!(response.status(), "204" | "205")
                || method.http_method().as_str() == "HEAD"
            {
                accept.extend(response.contents().map(|content| content.media_type()));
                line(out, 2, format_args!("{status}: {{}},"));
                types.push("None".to_owned());
                continue;
            }
            if response.status() == "2XX" {
                // The range covers HTTP statuses that never carry a body.
                types.push("None".to_owned());
            }
            line(out, 2, format_args!("{status}: {{"));
            for (j, content) in response.contents().enumerate() {
                let media = content.media_type();
                accept.insert(media);
                let decoder = if content.is_json() {
                    let hint = if method.responses().len() == 1 && response.contents().len() == 1 {
                        format!("{hint}Response")
                    } else {
                        format!("{hint}Response{}Media{}", i + 1, j + 1)
                    };
                    let ty = models.annotation(content.ty(), &hint, Mode::Wire);
                    types.push(ty.clone());
                    ty
                } else {
                    types.push(if media.contains('*') {
                        "_t.Any".into()
                    } else {
                        "_types.BinaryResponse".into()
                    });
                    "object".into()
                };
                line(out, 3, format_args!("{}: {decoder},", literal(media)));
            }
            line(out, 2, "},");
        }
        line(out, 1, "},");
    }
    if !accept.is_empty() {
        line(
            out,
            1,
            format_args!(
                "accept={},",
                literal(&accept.into_iter().collect::<Vec<_>>().join(", "))
            ),
        );
    }
    if !method.security().is_empty() {
        line(out, 1, "security=(");
        for requirement in method.security() {
            if requirement.is_empty() {
                line(out, 2, "(),");
                continue;
            }
            line(out, 2, "(");
            for name in requirement.keys() {
                let (kind, wire) = match forge.security_scheme(name) {
                    Some(SecurityScheme::Http(scheme)) if scheme.eq_ignore_ascii_case("bearer") => ("bearer", ""),
                    Some(SecurityScheme::OAuth2 | SecurityScheme::OpenIdConnect) => ("bearer", ""),
                    Some(SecurityScheme::ApiKey {
                        name,
                        location: "header",
                    }) => ("header", name),
                    Some(SecurityScheme::ApiKey {
                        name,
                        location: "query",
                    }) => ("query", name),
                    Some(SecurityScheme::Http(scheme)) => ("http", scheme),
                    _ => ("unsupported", ""),
                };
                line(
                    out,
                    3,
                    format_args!("(\"{kind}\", {}, {}),", literal(name), literal(wire)),
                );
            }
            line(out, 2, "),");
        }
        line(out, 1, "),");
    }
    line(out, 0, ")");
    out.push('\n');
    if types.is_empty() {
        "_t.NoReturn".into()
    } else {
        distinct(types)
    }
}

struct Parameter<'f> {
    field: Field<'f>,
    location: Option<Location>,
    name: String,
}

fn method_source<'f>(
    out: &mut String,
    models: &mut Models<'f>,
    method: Method<'f>,
    name: &str,
    hint: &str,
    constant: &str,
    response: &str,
) {
    let mut names = Names::new(&["self", "body", "headers", "content_type"]);
    let mut params: Vec<_> = method
        .parameters()
        .map(|(field, location)| Parameter {
            field,
            location: Some(location),
            name: names.claim(&snake(field.name())),
        })
        .collect();
    if let Some(headers) = method.headers() {
        params.extend(headers.fields().map(|field| Parameter {
            field,
            location: None,
            name: names.claim(&snake(field.name())),
        }));
    }

    line(out, 1, format_args!("def {name}("));
    line(out, 2, "self,");
    line(out, 2, "*,");
    for param in &params {
        let field = param.field;
        let param_hint = format!("{hint}{}Param", pascal(field.name()));
        let mut ty = models.annotation(field.ty(), &param_hint, Mode::Request);
        if !field.is_required() {
            ty.push_str(" | None = None");
        }
        line(out, 2, format_args!("{}: {ty},", param.name));
    }
    let body_content = method.body().and_then(|body| body_signature(out, models, body, hint));
    line(out, 2, "headers: Mapping[str, str] | None = None,");
    line(out, 1, format_args!(") -> {response}:"));
    let description = if method.description().is_empty() {
        method.summary()
    } else {
        method.description()
    };
    doc(out, 2, description);
    line(out, 2, "return _t.cast(");
    line(out, 3, format_args!("{},", literal(response)));
    line(out, 3, "self._transport.request(");
    line(out, 4, format_args!("{constant},"));
    if params.iter().any(|param| param.location == Some(Location::Path)) {
        line(out, 4, "path={");
        for param in params.iter().filter(|param| param.location == Some(Location::Path)) {
            line(
                out,
                5,
                format_args!("{}: {},", literal(param.field.wire_name()), param.name),
            );
        }
        line(out, 4, "},");
    }
    if params
        .iter()
        .any(|param| matches!(param.location, Some(Location::Query { .. })))
    {
        line(out, 4, "query=(");
        for param in &params {
            if let Some(Location::Query { exploded }) = param.location {
                let wire = literal(param.field.wire_name());
                let exploded = if exploded { "True" } else { "False" };
                line(out, 5, format_args!("({wire}, {}, {exploded}),", param.name));
            }
        }
        line(out, 4, "),");
    }
    if params.iter().any(|param| param.location.is_none()) {
        line(out, 4, "header_params={");
        for param in params.iter().filter(|param| param.location.is_none()) {
            line(
                out,
                5,
                format_args!("{}: {},", literal(param.field.wire_name()), param.name),
            );
        }
        line(out, 4, "},");
    }
    line(out, 4, "headers=headers,");
    if let Some(content_type) = body_content {
        line(out, 4, "body=body,");
        line(out, 4, format_args!("content_type={content_type},"));
    }
    line(out, 3, "),");
    line(out, 2, ")");
}

fn body_signature<'f>(out: &mut String, models: &mut Models<'f>, body: Body<'f>, hint: &str) -> Option<String> {
    let default = body.json().or_else(|| body.contents().next())?;
    let mut annotations = Vec::new();
    let mut media = Vec::new();
    for (i, content) in body.contents().enumerate() {
        let mime = content.media_type();
        let base = mime.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
        let hint = if body.contents().len() == 1 {
            format!("{hint}Body")
        } else {
            format!("{hint}Body{}", i + 1)
        };
        let ty = match base.as_str() {
            "multipart/form-data" => models.annotation(content.ty(), &hint, Mode::Multipart),
            "application/x-www-form-urlencoded" => models.annotation(content.ty(), &hint, Mode::Request),
            _ if content.is_json() => models.annotation(content.ty(), &hint, Mode::Request),
            _ => "bytes | str".into(),
        };
        annotations.push(ty);
        media.push(literal(mime));
    }
    let mut ty = distinct(annotations);
    if !body.is_required() {
        ty.push_str(" | _types.Unset = _types.UNSET");
    }
    line(out, 2, format_args!("body: {ty},"));
    let default = literal(default.media_type());
    if let [only] = media.as_slice() {
        return Some(only.clone());
    }
    line(out, 2, "content_type: _t.Literal[");
    for media_type in media {
        line(out, 3, format_args!("{media_type},"));
    }
    line(out, 2, format_args!("] = {default},"));
    Some("content_type".into())
}

fn distinct(mut types: Vec<String>) -> String {
    let mut seen = HashSet::new();
    types.retain(|ty| seen.insert(ty.clone()));
    types.join(" | ")
}
