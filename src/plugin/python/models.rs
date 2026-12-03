use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use crate::{EnumValue, Field, Forge, Model, Scalar, Type};

use super::{Names, doc, line, literal, pascal, wrap};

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
        if mode == Mode::Wire || !needs_projection(model.ty(), mode, &mut HashSet::new()) {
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
                self.typed_dict(&mut body, &name, shape, mode);
                continue;
            }
            let annotation = self.expression(ty, &name, mode);
            line(&mut body, 0, format_args!("{name}: _t.TypeAlias = {annotation}"));
        }
        if body.is_empty() {
            doc(&mut body, 0, "API models.");
            return body;
        }
        let mut out = String::from("import typing as _t\n");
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

    fn typed_dict(&mut self, out: &mut String, name: &str, shape: Shape<'f>, mode: Mode) {
        let mut fields = Vec::new();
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
            let ty = match types.first() {
                Some(first) if types.iter().all(|ty| ty == first) => first.clone(),
                _ => "_t.Any".into(),
            };
            let required = definitions.iter().any(|field| field.is_required());
            fields.push((wire, ty, required));
        }
        if fields.is_empty() {
            line(out, 0, format_args!("{name} = _t.TypedDict({}, {{}})", literal(name)));
            return;
        }
        let all_optional = fields.iter().all(|(_, _, required)| !required);
        line(out, 0, format_args!("{name} = _t.TypedDict("));
        line(out, 1, format_args!("{},", literal(name)));
        line(out, 1, "{");
        let mut optional = Vec::new();
        for (wire, ty, required) in fields {
            let wire = literal(wire);
            let ty = if required || all_optional {
                ty
            } else {
                optional.push(wire.clone());
                format!("_types.NotRequired[{ty}]")
            };
            line(out, 2, format_args!("{wire}: {ty},"));
        }
        line(out, 1, "},");
        if all_optional {
            line(out, 1, "total=False,");
        }
        line(out, 0, ")");
        if !optional.is_empty() {
            line(out, 0, "_types.set_optional_keys(");
            line(out, 1, format_args!("{name},"));
            for key in optional {
                line(out, 1, format_args!("{key},"));
            }
            line(out, 0, ")");
        }
    }

    fn expression(&mut self, ty: Type<'f>, hint: &str, mode: Mode) -> String {
        match ty {
            Type::Scalar(value) => scalar(value, mode).into(),
            Type::Enum(values) => {
                let mut literals = Vec::new();
                let mut floats = false;
                for value in values.values() {
                    if let EnumValue::Number(n) = value
                        && n.fract() != 0.0
                    {
                        floats = true;
                    } else {
                        literals.push(enum_value(value));
                    }
                }
                match (literals.is_empty(), floats) {
                    (true, _) => "float".into(),
                    (false, true) => format!("_t.Union[_t.Literal[{}], float]", literals.join(", ")),
                    (false, false) => format!("_t.Literal[{}]", literals.join(", ")),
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
        Type::Array(array) => needs_projection(array.elem(), mode, visited),
        Type::Object(object) => {
            object
                .fields()
                .any(|field| field.is_read_only() || needs_projection(field.ty(), mode, visited))
                || object.extra().is_some_and(|ty| needs_projection(ty, mode, visited))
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
