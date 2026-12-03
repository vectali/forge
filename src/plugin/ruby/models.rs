use std::collections::{BTreeMap, BTreeSet};

use crate::plugin::File as _;
use crate::{Enum, EnumValue, Field, Intersection, Name, Object, Scalar, Type};

use super::file::{File, string};
use super::{Sdk, name};

pub(super) struct Property {
    pub name: String,
    pub wire: String,
    pub schema: String,
    pub description: String,
    pub required: bool,
    pub read_only: bool,
    pub sensitive: bool,
}

impl Sdk<'_> {
    /// Renders a named model. Constants in generated schemas are looked up when
    /// a value is converted, after all the files have been loaded.
    pub(super) fn model(&mut self, name: &str, ty: Type<'_>, description: &str) {
        if let Some(shape) = object_shape(ty).filter(ObjectShape::is_record) {
            self.object_model(name, shape, description);
            return;
        }
        let path = format!("models/{}", name::file(name));
        let mut file = self.source(&path);
        let scope = self.module.clone();
        file.block(format_args!("module {scope}"), |file| {
            file.doc(description);
            if let Some((values, nullable)) = enum_model(ty) {
                enumeration(file, name, values, nullable);
            } else {
                let schema = self.schema(ty, name);
                alias(file, name, &schema);
            }
        });
        self.add(file.path().to_owned(), file);
    }

    fn object_model(&mut self, name: &str, shape: ObjectShape<'_>, description: &str) {
        let mut file = self.source(&format!("models/{}", name::file(name)));
        let properties = self.properties(name, shape.fields);
        let extra = self.extra_schema(shape.extra, &format!("{name}Value"));
        file.block(format_args!("module {}", self.module), |file| {
            file.doc(description);
            record(file, name, &properties, extra.as_deref(), None);
        });
        self.add(file.path().to_owned(), file);
    }

    /// Returns a Ruby expression describing the wire type and the conversion
    /// it needs. Extracts inline records and enums to their own files.
    pub(super) fn schema(&mut self, ty: Type<'_>, hint: &str) -> String {
        match ty {
            Type::Scalar(scalar) => scalar_schema(scalar).to_owned(),
            Type::Model(model) => self.reference(self.models[model.schema_name()].as_str()),
            Type::Array(array) => format!("[:array, {}]", self.schema(array.elem(), &format!("{hint}Item"))),
            Type::Object(object) if object.fields().len() == 0 && object.extra().is_some() => {
                let value = self.schema(object.extra().unwrap(), &format!("{hint}Value"));
                format!("[:map, {value}]")
            }
            Type::Enum(values)
                if values.values().len() == 1 && !matches!(values.values().next(), Some(EnumValue::String(_))) =>
            {
                format!("[:enum, [{}]]", literal(values.values().next().unwrap()))
            }
            Type::Object(_) | Type::Enum(_) => self.inline_model(ty, hint),
            Type::Union(union) => {
                if let Some(discriminator) = union.discriminator() {
                    let mut cases: Vec<_> = discriminator.cases().collect();
                    cases.sort_by_key(|&(wire, _)| wire);
                    let cases = cases
                        .into_iter()
                        .map(|(wire, ty)| {
                            let variant = self.schema(ty, &format!("{hint}{}", name::constant(&Name::new(wire))));
                            format!("{} => {variant}", string(wire))
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    let default = discriminator.default().map_or_else(
                        || String::from(":unknown"),
                        |model| self.schema(Type::Model(model), hint),
                    );
                    format!(
                        "[:tagged, {}, {{ {cases} }}, {default}]",
                        string(discriminator.wire_name())
                    )
                } else {
                    let members = union.members().collect::<Vec<_>>();
                    // Nullability alone does not change the useful name of the type.
                    let non_null = members
                        .iter()
                        .copied()
                        .filter(|ty| !matches!(ty, Type::Scalar(Scalar::Null)))
                        .collect::<Vec<_>>();
                    if let [member] = non_null.as_slice() {
                        return format!("[:union, {}, :null]", self.schema(*member, hint));
                    }
                    self.members("union", members.into_iter(), hint)
                }
            }
            Type::Intersection(intersection) => match object_shape(ty) {
                Some(shape) if shape.is_record() => self.inline_model(ty, hint),
                Some(shape) => {
                    let extra = self.extra_schema(shape.extra, &format!("{hint}Value")).unwrap();
                    format!("[:map, {extra}]")
                }
                None => self
                    .object_union(intersection, hint)
                    .unwrap_or_else(|| self.members("intersection", intersection.members(), hint)),
            },
        }
    }

    /// An object alongside a union contributes its fields to each variant.
    /// Keep a typed record for the shared fields when a new variant arrives.
    fn object_union(&mut self, intersection: Intersection<'_>, hint: &str) -> Option<String> {
        let mut common = ObjectShape::default();
        let mut union = None;
        for member in intersection.members() {
            match object_shape(member) {
                Some(shape) => common.extend(shape),
                None if union.is_none() => {
                    let Type::Union(member) = member else { return None };
                    union = Some(member);
                }
                None => return None,
            }
        }
        let union = union?;
        let mut render = |suffix: &str, extra: ObjectShape<'_>| {
            let mut shape = common.clone();
            shape.extend(extra);
            let model = self.reserve(format!("{hint}{suffix}"));
            self.object_model(&model, shape, "");
            self.reference(&model)
        };
        if let Some(discriminator) = union.discriminator() {
            let mut cases: Vec<_> = discriminator.cases().collect();
            cases.sort_by_key(|&(wire, _)| wire);
            let cases = cases
                .into_iter()
                .map(|(wire, ty)| Some((wire, object_shape(ty)?)))
                .collect::<Option<Vec<_>>>()?
                .into_iter()
                .map(|(wire, shape)| {
                    let variant = render(&name::constant(&Name::new(wire)), shape);
                    format!("{} => {variant}", string(wire))
                })
                .collect::<Vec<_>>()
                .join(", ");
            let default = discriminator
                .default()
                .and_then(|model| object_shape(Type::Model(model)));
            let default = render("Default", default.unwrap_or_default());
            Some(format!(
                "[:tagged, {}, {{ {cases} }}, {default}]",
                string(discriminator.wire_name())
            ))
        } else {
            let shapes = union.members().map(object_shape).collect::<Option<Vec<_>>>()?;
            let mut variants: Vec<_> = shapes
                .into_iter()
                .enumerate()
                .map(|(i, shape)| render(&format!("Variant{}", i + 1), shape))
                .collect();
            variants.push(render("Default", ObjectShape::default()));
            Some(format!("[:union, {}]", variants.join(", ")))
        }
    }

    fn extra_schema(&mut self, types: Vec<Type<'_>>, hint: &str) -> Option<String> {
        match types.as_slice() {
            [] => None,
            [ty] => Some(self.schema(*ty, hint)),
            _ => Some(self.members("intersection", types.into_iter(), hint)),
        }
    }

    pub(super) fn properties(&mut self, owner: &str, fields: ObjectFields<'_>) -> Vec<Property> {
        let mut taken = BTreeSet::new();
        let mut properties: Vec<_> = fields
            .into_iter()
            .map(|(wire, fields)| {
                let field = fields[0];
                let hint = format!("{owner}{}", name::constant(field.name()));
                let schema = match fields.as_slice() {
                    [field] => self.schema(field.ty(), &hint),
                    _ => self.members("intersection", fields.iter().map(|field| field.ty()), &hint),
                };
                Property {
                    name: name::take(&mut taken, name::snake(field.name()), "_"),
                    wire: wire.to_owned(),
                    schema,
                    description: field.description().to_owned(),
                    required: fields.iter().any(|field| field.is_required()),
                    read_only: fields.iter().any(|field| field.is_read_only()),
                    sensitive: fields.iter().any(|field| field.is_sensitive()),
                }
            })
            .collect();
        properties.sort_by(|a, b| a.name.cmp(&b.name));
        properties
    }

    fn inline_model(&mut self, ty: Type<'_>, hint: &str) -> String {
        let name = self.reserve(hint.to_owned());
        self.model(&name, ty, "");
        self.reference(&name)
    }

    fn reference(&self, name: &str) -> String {
        format!("-> {{ {} }}", self.qualified(name))
    }

    fn members<'f>(&mut self, kind: &str, types: impl Iterator<Item = Type<'f>>, hint: &str) -> String {
        let members = types
            .enumerate()
            .map(|(i, ty)| self.schema(ty, &format!("{hint}Variant{}", i + 1)))
            .collect::<Vec<_>>()
            .join(", ");
        format!("[:{kind}, {members}]")
    }
}

type ObjectFields<'f> = BTreeMap<&'f str, Vec<Field<'f>>>;

#[derive(Clone, Default)]
pub(super) struct ObjectShape<'f> {
    pub fields: ObjectFields<'f>,
    pub extra: Vec<Type<'f>>,
}

impl<'f> ObjectShape<'f> {
    fn is_record(&self) -> bool {
        !self.fields.is_empty() || self.extra.is_empty()
    }

    fn extend(&mut self, other: Self) {
        for (wire, fields) in other.fields {
            self.fields.entry(wire).or_default().extend(fields);
        }
        self.extra.extend(other.extra);
    }
}

/// Collects fields of objects and object intersections. References are
/// followed only at the top level, so recursive fields remain references.
pub(super) fn object_shape(ty: Type<'_>) -> Option<ObjectShape<'_>> {
    fn collect<'f>(ty: Type<'f>, shape: &mut ObjectShape<'f>, seen: &mut BTreeSet<&'f str>) -> Option<()> {
        match ty {
            Type::Object(object) => {
                for field in object.fields() {
                    shape.fields.entry(field.wire_name()).or_default().push(field);
                }
                shape.extra.extend(object.extra());
            }
            Type::Model(model) if seen.insert(model.schema_name()) => {
                collect(model.ty(), shape, seen)?;
                seen.remove(model.schema_name());
            }
            Type::Intersection(intersection) => {
                for member in intersection.members() {
                    collect(member, shape, seen)?;
                }
            }
            _ => return None,
        }
        Some(())
    }

    let mut shape = ObjectShape::default();
    collect(ty, &mut shape, &mut BTreeSet::new())?;
    Some(shape)
}

pub(super) fn fields(object: Object<'_>) -> Vec<Field<'_>> {
    let mut fields: Vec<_> = object.fields().collect();
    fields.sort_by_key(|field| field.wire_name());
    fields
}

pub(super) fn record(
    file: &mut File,
    name: &str,
    properties: &[Property],
    extra: Option<&str>,
    operation: Option<&str>,
) {
    file.block(format_args!("class {name} < Codec::Record"), |file| {
        if let Some(operation) = operation {
            file.source(operation);
            file.blank();
        }
        if let Some(extra) = extra {
            file.line(format_args!("EXTRA = Codec.immutable({extra})"));
        }
        if properties.is_empty() {
            file.line("FIELDS = {}.freeze");
            return;
        }
        file.line("FIELDS = Codec.immutable({");
        for prop in properties {
            file.line(format_args!(
                "  {}: [{}, {}, {}, {}, {}],",
                prop.name,
                string(&prop.wire),
                prop.schema,
                prop.required,
                prop.read_only,
                prop.sensitive
            ));
        }
        file.line("})");
        file.blank();
        for prop in properties {
            file.doc(&prop.description);
            file.line(format_args!("attr_reader :{}", prop.name));
        }
        file.blank();
        file.line("def initialize(");
        for (i, prop) in properties.iter().enumerate() {
            let default = if operation.is_some() && prop.required {
                ""
            } else {
                " UNSET"
            };
            let comma = if i + 1 == properties.len() { "" } else { "," };
            file.line(format_args!("  {}:{default}{comma}", prop.name));
        }
        file.line(")");
        file.line("  super(");
        for (i, prop) in properties.iter().enumerate() {
            let comma = if i + 1 == properties.len() { "" } else { "," };
            file.line(format_args!("    {}: {}{comma}", prop.name, prop.name));
        }
        file.line("  )");
        file.line("end");
    });
}

fn scalar_schema(scalar: Scalar) -> &'static str {
    match scalar {
        Scalar::Unknown => ":unknown",
        Scalar::Null => ":null",
        Scalar::Boolean => ":boolean",
        Scalar::Number(number) if number.is_integer() => ":integer",
        Scalar::Number(_) => ":number",
        Scalar::String | Scalar::Uuid | Scalar::Date | Scalar::DateTime => ":string",
        Scalar::Bytes => ":bytes",
        Scalar::Binary => ":binary",
    }
}

fn literal(value: EnumValue<'_>) -> String {
    match value {
        EnumValue::String(value) => string(value),
        EnumValue::Number(value) => value.to_string(),
        EnumValue::Boolean(value) => value.to_string(),
    }
}

fn enum_model(ty: Type<'_>) -> Option<(Enum<'_>, bool)> {
    match ty {
        Type::Enum(values) => Some((values, false)),
        Type::Union(union) if union.members().len() == 2 => {
            let mut members = union.members().filter(|ty| !matches!(ty, Type::Scalar(Scalar::Null)));
            match (members.next(), members.next()) {
                (Some(Type::Enum(values)), None) => Some((values, true)),
                _ => None,
            }
        }
        _ => None,
    }
}

fn enumeration(file: &mut File, name: &str, values: Enum<'_>, nullable: bool) {
    let mut entries = BTreeMap::new();
    let mut taken = ["BEGIN", "END", "SCHEMA"].map(String::from).into_iter().collect();
    for value in values.values() {
        let label = match value {
            EnumValue::String(value) => value.to_owned(),
            EnumValue::Number(number) if number < 0.0 => format!("negative {}", -number),
            _ => literal(value),
        };
        let constant = name::enum_constant(&Name::new(&label));
        let constant = name::take(&mut taken, constant, "_");
        entries.insert(constant, literal(value));
    }
    file.block(format_args!("module {name}"), |file| {
        for (key, value) in &entries {
            file.line(format_args!("{key} = {value}"));
        }
        let constants = entries.into_keys().collect::<Vec<_>>().join(", ");
        let schema = format!("[:enum, [{constants}]]");
        let schema = if nullable {
            format!("[:union, {schema}, :null]")
        } else {
            schema
        };
        file.line(format_args!("SCHEMA = Codec.immutable({schema})"));
        file.blank();
        parser(file);
    });
}

fn alias(file: &mut File, name: &str, schema: &str) {
    file.block(format_args!("module {name}"), |file| {
        file.line(format_args!("SCHEMA = Codec.immutable({schema})"));
        file.blank();
        parser(file);
    });
}

fn parser(file: &mut File) {
    file.block("class << self", |file| {
        file.block("def parse(value)", |file| file.line("Codec.decode(value, SCHEMA)"));
        file.line("alias_method :from_h, :parse");
    });
}
