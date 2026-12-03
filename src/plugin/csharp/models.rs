use std::collections::{BTreeMap, HashSet};

use crate::{Field, Model, Number, Object, Scalar, Type, Union};

use super::Sdk;
use super::file::{Source, literal};
use super::names::{Names, identifier};

mod enums;
mod unions;

#[derive(Clone)]
pub(super) struct CsType {
    // The type without its outer nullability annotation.
    pub(super) name: String,
    pub(super) nullable: bool,
}

impl CsType {
    pub(super) fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            nullable: false,
        }
    }

    pub(super) fn spelling(&self) -> String {
        if self.nullable {
            format!("{}?", self.name)
        } else {
            self.name.clone()
        }
    }

    pub(super) fn optional(&self) -> String {
        if self.nullable {
            format!("Optional<{}>", self.spelling())
        } else {
            format!("{}?", self.name)
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Property<'f> {
    pub(super) field: Field<'f>,
    pub(super) required: bool,
}

#[derive(Clone, Default)]
pub(super) struct Shape<'f> {
    pub(super) fields: BTreeMap<&'f str, Property<'f>>,
    pub(super) extra: Option<Type<'f>>,
}

impl<'f> Shape<'f> {
    fn new(object: Object<'f>) -> Self {
        Self {
            fields: object
                .fields()
                .map(|field| {
                    (
                        field.wire_name(),
                        Property {
                            field,
                            required: field.is_required(),
                        },
                    )
                })
                .collect(),
            extra: object.extra(),
        }
    }

    fn merge(&mut self, other: Self) {
        for (wire, property) in other.fields {
            self.fields
                .entry(wire)
                .and_modify(|previous| {
                    previous.required |= property.required;
                    if matches!(previous.field.ty(), Type::Scalar(Scalar::Unknown)) {
                        previous.field = property.field;
                    }
                })
                .or_insert(property);
        }
        if other.extra.is_some() && !matches!(other.extra, Some(Type::Scalar(Scalar::Unknown))) {
            self.extra = other.extra;
        }
    }

    fn is_map(&self) -> bool {
        self.fields.is_empty() && self.extra.is_some()
    }
}

impl<'f> Sdk<'f, '_> {
    pub(super) fn model(&mut self, model: Model<'f>) {
        // Alias schemas are expressed as their underlying C# type.
        if let Some(name) = self.model_names.get(&model).cloned()
            && self.named(&name, model.ty(), model.description()).is_none()
        {
            // A recursive collection alias needs a declaration to refer to itself.
            let value = self.ty(peel_null(model.ty()).0, &name).spelling();
            self.collection_model(&name, &value, model.description());
        }
    }

    pub(super) fn ty(&mut self, ty: Type<'f>, hint: &str) -> CsType {
        self.resolve(ty, hint, &mut HashSet::new())
    }

    fn resolve(&mut self, ty: Type<'f>, hint: &str, aliases: &mut HashSet<Model<'f>>) -> CsType {
        let (ty, nullable) = peel_null(ty);
        let mut result = match ty {
            Type::Model(model) => {
                if !aliases.insert(model) {
                    return CsType::new("JsonElement");
                }
                let (target, null) = peel_null(model.ty());
                let mut result = match self.model_names.get(&model) {
                    Some(name) => CsType::new(name),
                    None => self.resolve(target, hint, aliases),
                };
                result.nullable |= null;
                aliases.remove(&model);
                result
            }
            Type::Scalar(value) => CsType::new(scalar(value)),
            Type::Array(array) => {
                let elem = self.resolve(array.elem(), &format!("{hint}Item"), aliases).spelling();
                CsType::new(format!("IReadOnlyList<{elem}>"))
            }
            _ => {
                if let Some(shape) = object_shape(ty)
                    && shape.is_map()
                {
                    let value = self
                        .resolve(shape.extra.unwrap(), &format!("{hint}Value"), aliases)
                        .spelling();
                    CsType::new(format!("IReadOnlyDictionary<string, {value}>"))
                } else if declaration(ty) {
                    let name = self.names.take(hint);
                    self.named(&name, ty, "").unwrap()
                } else {
                    CsType::new("JsonElement")
                }
            }
        };
        result.nullable |= nullable;
        result
    }

    fn named(&mut self, name: &str, ty: Type<'f>, description: &str) -> Option<CsType> {
        let (ty, nullable) = peel_null(ty);
        match ty {
            Type::Enum(values) => self.enum_model(name, values, description),
            Type::Union(union) => self.union_model(name, union, description, None),
            Type::Object(_) | Type::Intersection(_) => {
                if let Some(shape) = object_shape(ty).filter(|shape| !shape.is_map()) {
                    self.object_model(name, shape, description);
                } else if let Some((union, shape)) = object_union(ty) {
                    self.union_model(name, union, description, Some(&shape));
                } else {
                    return None;
                }
            }
            _ => return None,
        }
        Some(CsType {
            name: name.to_owned(),
            nullable,
        })
    }

    fn collection_model(&mut self, name: &str, value: &str, description: &str) {
        let mut f = self.source(&[
            "System",
            "System.Collections.Generic",
            "System.Text.Json",
            "System.Text.Json.Serialization",
        ]);
        f.doc(description);
        f.line(format_args!("[JsonConverter(typeof({name}.Converter))]"));
        f.block(format_args!("public sealed record {name}({value} Value)"), |f| {
            f.block(format_args!("internal sealed class Converter : JsonConverter<{name}>"), |f| {
                f.line(format_args!(
                    "public override {name} Read(ref Utf8JsonReader reader, Type typeToConvert, JsonSerializerOptions options) =>"
                ));
                f.line(format_args!("    new(JsonSerializer.Deserialize<{value}>(ref reader, options)!);"));
                f.blank();
                f.line(format_args!(
                    "public override void Write(Utf8JsonWriter writer, {name} value, JsonSerializerOptions options) =>"
                ));
                f.line("    JsonSerializer.Serialize(writer, value.Value, options);");
            });
        });
        self.add("Models", name, f);
    }

    fn object_model(&mut self, name: &str, shape: Shape<'f>, description: &str) {
        let mut f = self.source(&[
            "System",
            "System.Collections.Generic",
            "System.Text.Json",
            "System.Text.Json.Serialization",
        ]);
        let mut names = record_names(name);
        let extra = shape.extra.map(|ty| self.ty(ty, &format!("{name}ExtraValue")));
        f.doc(description);
        f.block(format_args!("public sealed record {name}"), |f| {
            let mut first = true;
            for property in shape.fields.values() {
                if !first {
                    f.blank();
                }
                first = false;
                let field = property.field;
                let prop = names.take(&identifier(field.name()));
                let value = self.ty(field.ty(), &format!("{name}{prop}"));
                let required = property.required && !field.is_read_only();
                f.doc(field.description());
                f.line(format_args!("[JsonPropertyName({})]", literal(field.wire_name())));
                if field.is_read_only() {
                    f.line("[ResponseOnly]");
                }
                if !required {
                    let condition = if value.nullable {
                        "WhenWritingDefault"
                    } else {
                        "WhenWritingNull"
                    };
                    f.line(format_args!(
                        "[JsonIgnore(Condition = JsonIgnoreCondition.{condition})]"
                    ));
                }
                property_line(f, &prop, &value, required);
            }
            if let Some(extra) = &extra {
                if !first {
                    f.blank();
                }
                let value = extra.spelling();
                if value == "JsonElement" {
                    f.line("[JsonExtensionData]");
                    f.line("public Dictionary<string, JsonElement> AdditionalProperties { get; init; } = new();");
                } else {
                    f.line("[JsonInclude]");
                    f.line("[JsonExtensionData]");
                    f.line("internal Dictionary<string, JsonElement> WireExtra { get; init; } = new();");
                    f.blank();
                    f.line("[JsonIgnore]");
                    f.block(
                        format_args!("public IReadOnlyDictionary<string, {value}> AdditionalProperties"),
                        |f| {
                            f.line(format_args!("get => Serialization.ReadExtra<{value}>(WireExtra);"));
                            f.line("init => WireExtra = Serialization.WriteExtra(value);");
                        },
                    );
                }
            }
        });
        self.add("Models", name, f);
    }
}

pub(super) fn property_line(f: &mut Source, name: &str, ty: &CsType, required: bool) {
    if required {
        f.line(format_args!(
            "public required {} {name} {{ get; init; }}",
            ty.spelling()
        ));
    } else {
        f.line(format_args!("public {} {name} {{ get; init; }}", ty.optional()));
    }
}

pub(super) fn record_names(name: &str) -> Names {
    Names::new(&[
        name,
        "AdditionalProperties",
        "Clone",
        "Converter",
        "Deconstruct",
        "EqualityContract",
        "Equals",
        "GetHashCode",
        "GetType",
        "PrintMembers",
        "ToString",
        "WireExtra",
    ])
}

pub(super) fn object_shape(ty: Type<'_>) -> Option<Shape<'_>> {
    fn collect<'f>(ty: Type<'f>, seen: &mut HashSet<Model<'f>>) -> Option<Shape<'f>> {
        match ty {
            Type::Object(object) => Some(Shape::new(object)),
            Type::Model(model) if seen.insert(model) => {
                let shape = collect(model.ty(), seen);
                seen.remove(&model);
                shape
            }
            Type::Intersection(all) => {
                let mut shape = Shape::default();
                for member in all.members() {
                    shape.merge(collect(member, seen)?);
                }
                Some(shape)
            }
            _ => None,
        }
    }
    collect(peel_null(ty).0, &mut HashSet::new())
}

fn object_union(ty: Type<'_>) -> Option<(Union<'_>, Shape<'_>)> {
    let Type::Intersection(all) = ty else { return None };
    let mut union = None;
    let mut shape = Shape::default();
    for member in all.members() {
        if let Type::Union(branches) = underlying(member) {
            if union.replace(branches).is_some() {
                return None;
            }
        } else {
            shape.merge(object_shape(member)?);
        }
    }
    let union = union?;
    union
        .members()
        .all(|member| object_shape(member).is_some())
        .then_some((union, shape))
}

/// A named object, enum, union, or collection whose element refers back to it.
pub(super) fn model_declaration(model: Model<'_>) -> bool {
    if declaration(model.ty()) {
        return true;
    }
    collection_element(model.ty()).is_some_and(|element| refers_to(element, model, &mut HashSet::new()))
}

fn collection_element(ty: Type<'_>) -> Option<Type<'_>> {
    match peel_null(ty).0 {
        Type::Array(array) => Some(array.elem()),
        ty @ (Type::Object(_) | Type::Intersection(_)) => object_shape(ty).filter(Shape::is_map)?.extra,
        _ => None,
    }
}

fn refers_to<'f>(ty: Type<'f>, target: Model<'f>, seen: &mut HashSet<Model<'f>>) -> bool {
    match peel_null(ty).0 {
        Type::Model(model) => model == target || (seen.insert(model) && refers_to(model.ty(), target, seen)),
        ty => collection_element(ty).is_some_and(|element| refers_to(element, target, seen)),
    }
}

fn declaration(ty: Type<'_>) -> bool {
    match peel_null(ty).0 {
        Type::Enum(_) | Type::Union(_) => true,
        Type::Object(_) | Type::Intersection(_) => {
            object_shape(ty).is_some_and(|shape| !shape.is_map()) || object_union(ty).is_some()
        }
        _ => false,
    }
}

pub(super) fn underlying(mut ty: Type<'_>) -> Type<'_> {
    let mut seen = HashSet::new();
    loop {
        ty = peel_null(ty).0;
        match ty {
            Type::Model(model) if seen.insert(model) => ty = model.ty(),
            _ => return ty,
        }
    }
}

fn peel_null(ty: Type<'_>) -> (Type<'_>, bool) {
    if let Type::Union(union) = ty {
        let mut non_null = union.members().filter(|member| !is_null(*member));
        if let Some(single) = non_null.next() {
            if non_null.next().is_none() {
                return (single, true);
            }
            return (ty, union.members().any(is_null));
        }
    }
    (ty, false)
}

fn is_null(ty: Type<'_>) -> bool {
    matches!(ty, Type::Scalar(Scalar::Null))
}

fn scalar(value: Scalar) -> &'static str {
    match value {
        Scalar::Unknown | Scalar::Null => "JsonElement",
        Scalar::Boolean => "bool",
        Scalar::String => "string",
        Scalar::Uuid => "Guid",
        Scalar::DateTime => "DateTimeOffset",
        Scalar::Date => "DateOnly",
        Scalar::Bytes | Scalar::Binary => "byte[]",
        Scalar::Number(number) => match number {
            Number::Int | Number::Int64 => "long",
            Number::Int8 => "sbyte",
            Number::Int16 => "short",
            Number::Int32 => "int",
            Number::Uint8 => "byte",
            Number::Uint16 => "ushort",
            Number::Uint32 => "uint",
            Number::Uint64 => "ulong",
            Number::Float => "float",
            Number::Double => "double",
        },
    }
}
