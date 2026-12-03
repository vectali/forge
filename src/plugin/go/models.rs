use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

use crate::{Enum, EnumValue, Field, Model, Name, Number, Scalar, Type, Union};

use super::file::{self, File, Source};
use super::{Names, Sdk, exported, quote};

impl<'f> Sdk<'f, '_> {
    pub(super) fn model(&mut self, model: Model<'f>) {
        let name = self.model_names[&model].clone();
        let ty = if cyclic_alias(model, &mut HashSet::new()) {
            Type::Scalar(Scalar::Unknown)
        } else {
            model.ty()
        };
        self.declare(&name, ty, model.description());
    }

    pub(super) fn models_file(&mut self) -> File {
        let mut source = Source::default();
        for declaration in std::mem::take(&mut self.models).into_values() {
            source.append(declaration);
        }
        File::source("models.go", self.package, source)
    }

    pub(super) fn ty(&mut self, source: &mut Source, ty: Type<'f>, hint: &str) -> String {
        if let Some(name) = self.active_intersection(ty) {
            return name.to_owned();
        }
        match ty {
            Type::Scalar(scalar) => scalar_type(source, scalar).to_owned(),
            Type::Model(model) => self.model_names[&model].clone(),
            Type::Array(array) => format!("[]{}", self.ty(source, array.elem(), &format!("{hint}Item"))),
            Type::Object(object) if object.fields().len() == 0 && object.extra().is_some() => {
                format!(
                    "map[string]{}",
                    self.ty(source, object.extra().unwrap(), &format!("{hint}Value"))
                )
            }
            Type::Union(union) if nullable_member(union).is_some() => {
                let member = self.ty(source, nullable_member(union).unwrap(), hint);
                format!("Nullable[{member}]")
            }
            _ => {
                let name = self.names.take(hint.to_owned());
                self.declare(&name, ty, "");
                name
            }
        }
    }

    // Flattening an allOf can bring back the same inline intersection through
    // a model it includes. Refer to the in-progress declaration in that case.
    fn active_intersection(&self, ty: Type<'f>) -> Option<&str> {
        let Type::Intersection(ty) = ty else { return None };
        self.intersections
            .iter()
            .rev()
            .find_map(|(active, name)| active.same_members(ty).then_some(name.as_str()))
    }

    fn declare(&mut self, name: &str, ty: Type<'f>, description: &str) {
        if let Type::Intersection(intersection) = ty {
            self.intersections.push((intersection, name.to_owned()));
        }
        let mut source = Source::default();
        source.body.push('\n');
        file::doc(&mut source.body, name, description);
        match ty {
            Type::Enum(values) => self.enumeration(&mut source, name, values),
            Type::Union(union) if nullable_member(union).is_none() => self.union(&mut source, name, union),
            Type::Object(_) | Type::Intersection(_) => {
                if let Some(shape) = object_shape(ty) {
                    self.object(&mut source, name, &shape);
                } else {
                    let raw = scalar_type(&mut source, Scalar::Unknown);
                    writeln!(source.body, "type {name} = {raw}").unwrap();
                }
            }
            _ => {
                let value = self.ty(&mut source, ty, name);
                // Arrays must be defined types to allow recursive element references.
                // Aliases preserve the JSON methods of time, raw messages and Nullable.
                let operator = if matches!(ty, Type::Array(_)) { "" } else { "= " };
                writeln!(source.body, "type {name} {operator}{value}").unwrap();
            }
        }
        if matches!(ty, Type::Intersection(_)) {
            self.intersections.pop();
        }
        self.models.insert(name.to_owned(), source);
    }

    fn enumeration(&mut self, source: &mut Source, name: &str, enumeration: Enum<'_>) {
        let values: Vec<_> = enumeration.values().collect();
        let base = match values[0] {
            EnumValue::String(_) if values.iter().all(|v| matches!(v, EnumValue::String(_))) => "string",
            EnumValue::Boolean(_) if values.iter().all(|v| matches!(v, EnumValue::Boolean(_))) => "bool",
            EnumValue::Number(_) if values.iter().all(|v| matches!(v, EnumValue::Number(_))) => {
                if values
                    .iter()
                    .all(|v| matches!(v, EnumValue::Number(n) if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0))
                {
                    "int64"
                } else {
                    "float64"
                }
            }
            _ => {
                let raw = scalar_type(source, Scalar::Unknown);
                writeln!(source.body, "type {name} = {raw}").unwrap();
                return;
            }
        };
        let mut entries = Vec::new();
        for value in values {
            let (suffix, value) = match value {
                EnumValue::String(value) => (exported(&Name::new(value), "Value"), quote(value)),
                EnumValue::Boolean(value) => ((if value { "True" } else { "False" }).to_owned(), value.to_string()),
                EnumValue::Number(value) => {
                    let suffix = exported(&Name::new(&value.abs().to_string()), "Value");
                    let sign = if value.is_sign_negative() { "Negative" } else { "" };
                    let literal = if base == "int64" {
                        format!("{value:.0}")
                    } else {
                        format!("{value:e}")
                    };
                    (format!("{sign}{suffix}"), literal)
                }
            };
            entries.push((self.names.take(format!("{name}{suffix}")), value));
        }
        entries.sort();
        let width = entries.iter().map(|(name, _)| name.len()).max().unwrap_or(0);
        writeln!(source.body, "type {name} {base}\n\nconst (").unwrap();
        for (constant, value) in entries {
            writeln!(source.body, "\t{constant:width$} {name} = {value}").unwrap();
        }
        source.body.push_str(")\n");
    }

    fn union(&mut self, source: &mut Source, name: &str, union: Union<'f>) {
        source.import("encoding/json");
        writeln!(source.body, "type {name} json.RawMessage").unwrap();
        writeln!(
            source.body,
            "\nfunc (v {name}) MarshalJSON() ([]byte, error) {{\n\treturn json.RawMessage(v).MarshalJSON()\n}}"
        )
        .unwrap();
        writeln!(source.body, "\nfunc (v *{name}) UnmarshalJSON(data []byte) error {{\n\treturn (*json.RawMessage)(v).UnmarshalJSON(data)\n}}").unwrap();
        let mut variants = Names::default();
        for (index, member) in union.members().enumerate() {
            if matches!(member, Type::Scalar(Scalar::Null)) {
                continue;
            }
            let default = format!("Variant{}", index + 1);
            let suffix = match member {
                Type::Model(model) => self.model_names[&model].clone(),
                Type::Scalar(Scalar::String | Scalar::Uuid | Scalar::Date) => "String".to_owned(),
                Type::Scalar(Scalar::Boolean) => "Bool".to_owned(),
                Type::Scalar(Scalar::Number(_)) => "Number".to_owned(),
                _ => default,
            };
            let suffix = variants.take(suffix);
            let ty = self.ty(source, member, &format!("{name}{suffix}"));
            let constructor = self.names.take(format!("New{name}From{suffix}"));
            let out = &mut source.body;
            writeln!(out, "\n// {constructor} encodes a union member.").unwrap();
            writeln!(out, "func {constructor}(value {ty}) ({name}, error) {{\n\tdata, err := json.Marshal(value)\n\treturn {name}(data), err\n}}").unwrap();
            writeln!(out, "\n// As{suffix} decodes the JSON as the {suffix} member.").unwrap();
            writeln!(out, "func (v {name}) As{suffix}() ({ty}, error) {{").unwrap();
            let discriminator = union.discriminator().and_then(|discriminator| {
                let Type::Model(target) = member else { return None };
                let cases: Vec<_> = discriminator
                    .cases()
                    .filter_map(|(tag, ty)| matches!(ty, Type::Model(model) if model == target).then_some(quote(tag)))
                    .collect();
                (!cases.is_empty()).then_some((discriminator.wire_name(), cases))
            });
            let required = object_shape(member)
                .map(|shape| {
                    shape
                        .fields
                        .iter()
                        .filter(|(_, field)| field.required)
                        .map(|(wire, _)| quote(wire))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if let Some((wire, cases)) = discriminator {
                writeln!(out, "\tif err := checkDiscriminator(v, {}, {}); err != nil {{\n\t\tvar zero {ty}\n\t\treturn zero, err\n\t}}", quote(wire), cases.join(", ")).unwrap();
            } else if !required.is_empty() {
                writeln!(
                    out,
                    "\tif err := checkRequired(v, {}); err != nil {{\n\t\tvar zero {ty}\n\t\treturn zero, err\n\t}}",
                    required.join(", ")
                )
                .unwrap();
            }
            writeln!(out, "\treturn decodeVariant[{ty}](json.RawMessage(v))\n}}").unwrap();
        }
    }

    fn object(&mut self, source: &mut Source, name: &str, shape: &ObjectShape<'f>) {
        if shape.fields.is_empty()
            && let Some(extra) = shape.extra
        {
            let ty = self.ty(source, extra, &format!("{name}Value"));
            writeln!(source.body, "type {name} map[string]{ty}").unwrap();
            return;
        }
        let mut names = Names::reserved(&["AdditionalProperties", "MarshalJSON", "UnmarshalJSON"]);
        let mut fields = Vec::new();
        let mut exotic = Vec::new();
        for (&wire, ObjectField { field, required }) in &shape.fields {
            let field_name = names.take(exported(field.name(), "Field"));
            let field_ty = field.ty();
            let indirect = self.active_intersection(field_ty).is_some()
                || matches!(field_ty, Type::Model(_)) && object_value(resolve(field_ty));
            let ty = self.ty(source, field_ty, &format!("{name}{field_name}"));
            let ty = if indirect || (!required && !is_nullable(field.ty()) && !is_raw(field.ty())) {
                format!("*{ty}")
            } else {
                ty
            };
            let field = file::Field::new(field_name, ty);
            if valid_json_tag(wire) {
                fields.push(field.json(wire, !required));
            } else {
                exotic.push((field.name.clone(), wire, !required));
                fields.push(field.json("-", false));
            }
        }
        let extra = shape
            .extra
            .map(|ty| self.ty(source, ty, &format!("{name}AdditionalProperty")));
        if let Some(ty) = &extra {
            fields.push(file::Field::new("AdditionalProperties", format!("map[string]{ty}")).json("-", false));
        }
        let out = &mut source.body;
        if fields.is_empty() {
            writeln!(out, "type {name} struct{{}}").unwrap();
            return;
        }
        writeln!(out, "type {name} struct {{").unwrap();
        file::fields(out, &fields);
        out.push_str("}\n");
        if extra.is_some() || !exotic.is_empty() {
            object_codec(source, name, shape.fields.keys().copied(), extra.as_deref(), &exotic);
        }
    }
}

fn object_codec<'a>(
    source: &mut Source,
    name: &str,
    known: impl Iterator<Item = &'a str>,
    extra: Option<&str>,
    exotic: &[(String, &str, bool)],
) {
    source.import("encoding/json");
    let known = known.map(quote).collect::<Vec<_>>().join(", ");
    let out = &mut source.body;
    write!(out, "\nfunc (v {name}) MarshalJSON() ([]byte, error) {{\n\ttype plain {name}\n\tfields, err := encodeObject(plain(v))\n\tif err != nil {{\n\t\treturn nil, err\n\t}}\n").unwrap();
    if extra.is_some() {
        writeln!(out, "\tif err := addProperties(fields, v.AdditionalProperties, {known}); err != nil {{\n\t\treturn nil, err\n\t}}").unwrap();
    }
    for (field, wire, optional) in exotic {
        writeln!(
            out,
            "\tif err := encodeProperty(fields, {}, v.{field}, {optional}); err != nil {{\n\t\treturn nil, err\n\t}}",
            quote(wire)
        )
        .unwrap();
    }
    out.push_str("\treturn json.Marshal(fields)\n}\n");
    write!(out, "\nfunc (v *{name}) UnmarshalJSON(data []byte) error {{\n\ttype plain {name}\n\tvar value plain\n\tfields, err := decodeObject(data, &value)\n\tif err != nil {{\n\t\treturn err\n\t}}\n").unwrap();
    for (field, wire, _) in exotic {
        writeln!(out, "\tif raw, ok := fields[{}]; ok {{\n\t\tif err := json.Unmarshal(raw, &value.{field}); err != nil {{\n\t\t\treturn err\n\t\t}}\n\t}}", quote(wire)).unwrap();
    }
    if let Some(extra) = extra {
        writeln!(out, "\tvalue.AdditionalProperties, err = decodeProperties[{extra}](fields, {known})\n\tif err != nil {{\n\t\treturn err\n\t}}").unwrap();
    }
    writeln!(out, "\t*v = {name}(value)\n\treturn nil\n}}").unwrap();
}

fn object_value(ty: Type<'_>) -> bool {
    match ty {
        Type::Object(object) => object.fields().len() != 0 || object.extra().is_none(),
        Type::Intersection(_) => {
            object_shape(ty).is_some_and(|shape| !shape.fields.is_empty() || shape.extra.is_none())
        }
        _ => false,
    }
}

fn valid_json_tag(wire: &str) -> bool {
    wire != "-"
        && !wire.is_empty()
        && wire
            .chars()
            .all(|c| c.is_alphabetic() || c.is_numeric() || "!#$%&()*+-./:;<=>?@[]^_{|}~ ".contains(c))
}

pub(super) fn nullable_member(union: Union<'_>) -> Option<Type<'_>> {
    let mut members = union.members();
    let first = members.next()?;
    let second = members.next()?;
    if members.next().is_some() {
        return None;
    }
    match (first, second) {
        (Type::Scalar(Scalar::Null), member) | (member, Type::Scalar(Scalar::Null)) => Some(member),
        _ => None,
    }
}

// A cycle of aliases has no defined Go type to break it. Preserve its JSON
// as raw data, just as for other shapes without a concrete representation.
fn cyclic_alias<'f>(model: Model<'f>, visited: &mut HashSet<Model<'f>>) -> bool {
    if !visited.insert(model) {
        return true;
    }
    let cycle = match model.ty() {
        Type::Model(target) => cyclic_alias(target, visited),
        Type::Union(union) => nullable_member(union).is_some_and(|member| cyclic_alias_member(member, visited)),
        _ => false,
    };
    visited.remove(&model);
    cycle
}

fn cyclic_alias_member<'f>(ty: Type<'f>, visited: &mut HashSet<Model<'f>>) -> bool {
    match ty {
        Type::Model(model) => cyclic_alias(model, visited),
        Type::Array(array) => cyclic_alias_member(array.elem(), visited),
        Type::Union(union) => nullable_member(union).is_some_and(|member| cyclic_alias_member(member, visited)),
        Type::Object(object) if object.fields().len() == 0 => {
            object.extra().is_some_and(|extra| cyclic_alias_member(extra, visited))
        }
        _ => false,
    }
}

pub(super) fn resolve(mut ty: Type<'_>) -> Type<'_> {
    let mut seen = HashSet::new();
    while let Type::Model(model) = ty {
        if !seen.insert(model) {
            return Type::Scalar(Scalar::Unknown);
        }
        ty = model.ty();
    }
    ty
}

pub(super) fn is_nullable(ty: Type<'_>) -> bool {
    matches!(resolve(ty), Type::Union(u) if u.members().any(|member| matches!(member, Type::Scalar(Scalar::Null))))
}

fn is_raw(ty: Type<'_>) -> bool {
    matches!(resolve(ty), Type::Scalar(Scalar::Unknown | Scalar::Null))
}

pub(super) struct ObjectShape<'f> {
    pub fields: BTreeMap<&'f str, ObjectField<'f>>,
    pub extra: Option<Type<'f>>,
}

pub(super) struct ObjectField<'f> {
    pub field: Field<'f>,
    pub required: bool,
}

pub(super) fn object_shape(ty: Type<'_>) -> Option<ObjectShape<'_>> {
    let mut shape = ObjectShape {
        fields: BTreeMap::new(),
        extra: None,
    };
    object_members(ty, &mut shape, &mut HashSet::new()).then_some(shape)
}

fn object_members<'f>(ty: Type<'f>, shape: &mut ObjectShape<'f>, visited: &mut HashSet<Model<'f>>) -> bool {
    match ty {
        Type::Model(model) => {
            if !visited.insert(model) {
                return false;
            }
            let ok = object_members(model.ty(), shape, visited);
            visited.remove(&model);
            ok
        }
        Type::Intersection(intersection) => intersection.members().all(|ty| object_members(ty, shape, visited)),
        Type::Object(object) => {
            for field in object.fields() {
                shape
                    .fields
                    .entry(field.wire_name())
                    .and_modify(|previous| previous.required |= field.is_required())
                    .or_insert(ObjectField {
                        field,
                        required: field.is_required(),
                    });
            }
            if let Some(extra) = object.extra() {
                shape.extra = Some(extra);
            }
            true
        }
        _ => false,
    }
}

fn scalar_type(source: &mut Source, scalar: Scalar) -> &'static str {
    match scalar {
        Scalar::Unknown | Scalar::Null => {
            source.import("encoding/json");
            "json.RawMessage"
        }
        Scalar::Boolean => "bool",
        Scalar::String | Scalar::Uuid | Scalar::Date => "string",
        Scalar::DateTime => {
            source.import("time");
            "time.Time"
        }
        Scalar::Bytes | Scalar::Binary => "[]byte",
        Scalar::Number(number) => match number {
            Number::Int | Number::Int64 => "int64",
            Number::Int8 => "int8",
            Number::Int16 => "int16",
            Number::Int32 => "int32",
            Number::Uint8 => "uint8",
            Number::Uint16 => "uint16",
            Number::Uint32 => "uint32",
            Number::Uint64 => "uint64",
            Number::Float => "float32",
            Number::Double => "float64",
        },
    }
}
