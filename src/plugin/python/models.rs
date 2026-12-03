use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use crate::{EnumValue, Field, Forge, Model, Scalar, Type};

use super::{Names, doc, line, literal, pascal, snake, wrap};

/// Request models omit read-only fields. Multipart models also accept Uploads
/// for binary fields.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Mode {
    Wire,
    Request,
    Multipart,
}

pub(super) struct Models<'f> {
    names: Names,
    named: HashMap<(Model<'f>, Mode), String>,
    definitions: VecDeque<Definition<'f>>,
}

struct Definition<'f> {
    name: String,
    ty: Type<'f>,
    mode: Mode,
    description: &'f str,
}

impl<'f> Models<'f> {
    pub(super) fn new(forge: &'f Forge) -> Self {
        let mut models = Self {
            names: Names::new(&["False", "None", "True"]),
            named: HashMap::new(),
            definitions: VecDeque::new(),
        };
        let mut named: Vec<_> = forge.groups().flat_map(|group| group.models()).collect();
        named.sort_by_key(|m| m.schema_name());
        for model in named {
            models.model(model, Mode::Wire);
        }
        models
    }

    /// Returns the annotation used at a method boundary in the client module.
    pub(super) fn annotation(&mut self, ty: Type<'f>, hint: &str, mode: Mode) -> String {
        match ty {
            Type::Scalar(value) => scalar(value, mode).into(),
            Type::Model(model) => format!("models.{}", self.model(model, mode)),
            ty => format!("models.{}", self.define(ty, hint, mode, "")),
        }
    }

    fn model(&mut self, model: Model<'f>, mode: Mode) -> String {
        let wire = (model, Mode::Wire);
        if !self.named.contains_key(&wire) {
            let name = self.define(model.ty(), &pascal(model.name()), Mode::Wire, model.description());
            self.named.insert(wire, name);
        }
        let mode = if mode == Mode::Multipart && !needs_projection(model.ty(), mode, &mut HashSet::new()) {
            Mode::Request
        } else {
            mode
        };
        if mode == Mode::Wire || (mode == Mode::Request && !needs_projection(model.ty(), mode, &mut HashSet::new())) {
            return self.named[&wire].clone();
        }
        if let Some(name) = self.named.get(&(model, mode)) {
            return name.clone();
        }
        let suffix = if mode == Mode::Multipart { "Multipart" } else { "Input" };
        let hint = format!("{}{suffix}", self.named[&wire]);
        let name = self.define(model.ty(), &hint, mode, model.description());
        self.named.insert((model, mode), name.clone());
        name
    }

    fn define(&mut self, ty: Type<'f>, hint: &str, mode: Mode, description: &'f str) -> String {
        let name = self.names.claim(if hint.is_empty() { "Model" } else { hint });
        self.definitions.push_back(Definition {
            name: name.clone(),
            ty,
            mode,
            description,
        });
        name
    }

    pub(super) fn render(mut self) -> String {
        let mut body = String::new();
        while let Some(Definition {
            name,
            ty,
            mode,
            description,
        }) = self.definitions.pop_front()
        {
            if !body.is_empty() {
                body.push_str("\n\n");
            }
            if !description.trim().is_empty() {
                for text in description.trim().lines() {
                    let text = text.trim_end().replace('\r', "\\r").replace('\0', "\\0");
                    if text.is_empty() {
                        line(&mut body, 0, "#");
                    } else {
                        for piece in wrap(&text, 77) {
                            line(&mut body, 0, format_args!("# {}", piece.trim_end()));
                        }
                    }
                }
            }
            if let Some(shape) = Shape::of(ty)
                && (!shape.fields.is_empty() || shape.extra.is_none())
            {
                self.dataclass(&mut body, &name, shape, mode);
                continue;
            }
            let annotation = self.expression(ty, &name, mode);
            line(&mut body, 0, format_args!("{name}: _t.TypeAlias = {annotation}"));
        }
        if body.is_empty() {
            doc(&mut body, 0, "API models.");
            return body;
        }
        let mut out = String::from("from __future__ import annotations\n\n");
        if body.contains("@_dc.dataclass") {
            out.push_str("import dataclasses as _dc\n");
        }
        if body.contains("_t.") {
            out.push_str("import typing as _t\n");
        }
        // Forward references in aliases also resolve in the client module,
        // where the models module is imported under the same name.
        match (body.contains("_types."), body.contains("\"models.")) {
            (true, true) => out.push_str("\nfrom . import _types, models\n"),
            (true, false) => out.push_str("\nfrom . import _types\n"),
            (false, true) => out.push_str("\nfrom . import models\n"),
            (false, false) => {}
        }
        out.push_str("\n\n");
        out.push_str(&body);
        out
    }

    fn dataclass(&mut self, out: &mut String, name: &str, shape: Shape<'f>, mode: Mode) {
        let mut attrs = Names::new(&["from_dict", "to_dict"]);
        let extra = shape.extra.map(|ty| {
            attrs.claim("additional_properties");
            self.expression(ty, &format!("{name}Value"), mode)
        });
        line(out, 0, "@_dc.dataclass(frozen=True, kw_only=True)");
        line(out, 0, format_args!("class {name}(_types.Model):"));
        let mut empty = true;
        for (wire, definitions) in shape.fields {
            if mode != Mode::Wire && definitions.iter().any(|field| field.is_read_only()) {
                continue;
            }
            let hint = format!("{name}{}", pascal(definitions[0].name()));
            let mut types: Vec<_> = definitions
                .iter()
                .map(|field| self.expression(field.ty(), &hint, mode))
                .collect();
            // The IR merges common allOf properties. Repeated definitions
            // that still reach the target have to agree to share an annotation.
            types.retain(|ty| ty != "_t.Any");
            let mut ty = match types.first() {
                Some(first) if types.iter().all(|ty| ty == first) => first.clone(),
                _ => "_t.Any".into(),
            };
            let attr = snake(definitions[0].name());
            let attr = attrs.claim(if attr.is_empty() { "field" } else { &attr });
            let default = if definitions.iter().any(|field| field.is_required()) {
                ""
            } else if mode == Mode::Wire {
                ty = format!("_t.Optional[{ty}]");
                "None"
            } else {
                ty = format!("_t.Union[{ty}, _types.Unset]");
                "_types.UNSET"
            };
            if attr != wire {
                let wire = literal(wire);
                line(out, 1, format_args!("{attr}: {ty} = _dc.field("));
                if !default.is_empty() {
                    line(out, 2, format_args!("default={default},"));
                }
                line(out, 2, format_args!("metadata={{\"wire_name\": {wire}}},"));
                line(out, 1, ")");
            } else if default.is_empty() {
                line(out, 1, format_args!("{attr}: {ty}"));
            } else {
                line(out, 1, format_args!("{attr}: {ty} = {default}"));
            }
            empty = false;
        }
        if let Some(extra) = extra {
            line(
                out,
                1,
                format_args!("additional_properties: dict[str, {extra}] = _dc.field("),
            );
            line(out, 2, "default_factory=lambda: {},");
            line(out, 2, "metadata={\"additional_properties\": True},");
            line(out, 1, ")");
        } else if empty {
            line(out, 1, "pass");
        }
    }

    fn expression(&mut self, ty: Type<'f>, hint: &str, mode: Mode) -> String {
        match ty {
            Type::Scalar(value) => scalar(value, mode).into(),
            Type::Enum(values) => {
                let mut literals = Vec::new();
                let mut strings = false;
                let mut integers = false;
                let mut floats = false;
                for value in values.values() {
                    if matches!(value, EnumValue::Number(n) if n.fract() != 0.0) {
                        floats = true;
                    } else {
                        strings |= matches!(value, EnumValue::String(_));
                        integers |= matches!(value, EnumValue::Number(_));
                        literals.push(enum_value(value));
                    }
                }
                let mut alternatives = Vec::new();
                if !literals.is_empty() {
                    alternatives.push(format!("_t.Literal[{}]", literals.join(", ")));
                }
                if mode == Mode::Wire && strings {
                    alternatives.push("str".into());
                }
                if mode == Mode::Wire && integers && !floats {
                    alternatives.push("int".into());
                }
                if floats {
                    alternatives.push("float".into());
                }
                match alternatives.as_slice() {
                    [] => "_t.NoReturn".into(),
                    [only] => only.clone(),
                    _ => format!("_t.Union[{}]", alternatives.join(", ")),
                }
            }
            Type::Array(array) => {
                let elem = self.expression(array.elem(), &format!("{hint}Item"), mode);
                format!("list[{elem}]")
            }
            Type::Union(union) => {
                let mut seen = HashSet::new();
                let members: Vec<_> = union
                    .members()
                    .enumerate()
                    .map(|(i, member)| self.expression(member, &format!("{hint}Variant{}", i + 1), mode))
                    .filter(|ty| seen.insert(ty.clone()))
                    .collect();
                match members.as_slice() {
                    [member] => member.clone(),
                    _ => format!("_t.Union[{}]", members.join(", ")),
                }
            }
            Type::Model(model) => literal(&format!("models.{}", self.model(model, mode))),
            Type::Object(_) | Type::Intersection(_) => match Shape::of(ty) {
                Some(shape) if shape.fields.is_empty() && shape.extra.is_some() => {
                    let extra = self.expression(shape.extra.unwrap(), &format!("{hint}Value"), mode);
                    format!("dict[str, {extra}]")
                }
                Some(_) => literal(&format!("models.{}", self.define(ty, hint, mode, ""))),
                None => "_t.Any".into(),
            },
        }
    }
}

fn scalar(value: Scalar, mode: Mode) -> &'static str {
    match value {
        Scalar::Unknown => "_t.Any",
        Scalar::Null => "None",
        Scalar::Boolean => "bool",
        Scalar::String | Scalar::Uuid | Scalar::DateTime | Scalar::Date | Scalar::Bytes => "str",
        Scalar::Number(number) if number.is_integer() => "int",
        Scalar::Number(_) => "float",
        Scalar::Binary if mode == Mode::Multipart => "_types.Upload",
        Scalar::Binary => "bytes",
    }
}

fn enum_value(value: EnumValue<'_>) -> String {
    match value {
        EnumValue::String(value) => literal(value),
        EnumValue::Number(value) => format!("{value:.0}"),
        EnumValue::Boolean(value) => if value { "True" } else { "False" }.into(),
    }
}

fn needs_projection<'f>(ty: Type<'f>, mode: Mode, visited: &mut HashSet<Model<'f>>) -> bool {
    match ty {
        Type::Model(model) => visited.insert(model) && needs_projection(model.ty(), mode, visited),
        Type::Scalar(Scalar::Binary) => mode == Mode::Multipart,
        Type::Enum(values) if mode == Mode::Request => values
            .values()
            .any(|value| matches!(value, EnumValue::String(_) | EnumValue::Number(_))),
        Type::Array(array) => needs_projection(array.elem(), mode, visited),
        Type::Object(object) => {
            object.fields().any(|field| {
                if field.is_read_only() {
                    return mode == Mode::Request;
                }
                (mode == Mode::Request && !field.is_required()) || needs_projection(field.ty(), mode, visited)
            }) || object.extra().is_some_and(|ty| needs_projection(ty, mode, visited))
        }
        Type::Union(union) => union.members().any(|ty| needs_projection(ty, mode, visited)),
        Type::Intersection(intersection) => intersection.members().any(|ty| needs_projection(ty, mode, visited)),
        _ => false,
    }
}

/// The properties of an object or an allOf of objects.
#[derive(Default)]
struct Shape<'f> {
    fields: BTreeMap<&'f str, Vec<Field<'f>>>,
    extra: Option<Type<'f>>,
}

impl<'f> Shape<'f> {
    fn of(ty: Type<'f>) -> Option<Self> {
        let mut shape = Self::default();
        shape.add(ty, &mut HashSet::new()).then_some(shape)
    }

    fn add(&mut self, ty: Type<'f>, visiting: &mut HashSet<Model<'f>>) -> bool {
        match ty {
            Type::Object(object) => {
                for field in object.fields() {
                    self.fields.entry(field.wire_name()).or_default().push(field);
                }
                if let Some(extra) = object.extra() {
                    self.extra = Some(extra);
                }
                true
            }
            Type::Intersection(intersection) => intersection.members().all(|ty| self.add(ty, visiting)),
            Type::Model(model) if visiting.insert(model) => {
                let ok = self.add(model.ty(), visiting);
                visiting.remove(&model);
                ok
            }
            _ => false,
        }
    }
}
