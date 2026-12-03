use crate::{Discriminator, EnumValue, Name, Scalar, Type, Union};

use super::{Shape, is_null, object_shape, scalar, underlying};
use crate::csharp::Sdk;
use crate::csharp::file::{Source, literal};
use crate::csharp::names::{Names, identifier};

impl<'f> Sdk<'f, '_> {
    pub(super) fn union_model(&mut self, name: &str, union: Union<'f>, description: &str, shape: Option<&Shape<'f>>) {
        let mut names = Names::new(&[name, "Unknown", "Converter"]);
        let discriminator = union.discriminator();
        let mut variants = Vec::new();
        if let Some(d) = discriminator {
            let mut cases: Vec<_> = d.cases().collect();
            cases.sort_by_key(|&(wire, _)| wire);
            for (wire, ty) in cases {
                let variant = variant_name(ty, &mut names);
                variants.push(self.variant(name, variant, ty, shape, Some(wire)));
            }
            if let Some(model) = d.default() {
                let ty = Type::Model(model);
                variants.push(self.variant(name, variant_name(ty, &mut names), ty, shape, None));
            }
        } else {
            let mut members: Vec<_> = union.members().filter(|ty| !is_null(*ty)).collect();
            members.sort_by_cached_key(|&ty| (priority(ty), type_label(ty)));
            for ty in members {
                let variant = variant_name(ty, &mut names);
                variants.push(self.variant(name, variant, ty, shape, None));
            }
        }

        let mut f = self.source(&["System", "System.Text.Json", "System.Text.Json.Serialization"]);
        f.doc(description);
        f.line(format_args!("[JsonConverter(typeof({name}.Converter))]"));
        f.block(format_args!("public abstract record {name}"), |f| {
            f.line(format_args!("private {name}() {{ }}"));
            f.blank();
            for variant in &variants {
                f.line(format_args!(
                    "public sealed record {}({} Value) : {name};",
                    variant.name, variant.ty,
                ));
            }
            f.line(format_args!("public sealed record Unknown(JsonElement Value) : {name};"));
            f.blank();
            f.block(format_args!("internal sealed class Converter : JsonConverter<{name}>"), |f| {
                f.block(format_args!(
                    "public override {name} Read(ref Utf8JsonReader reader, Type typeToConvert, JsonSerializerOptions options)"
                ), |f| {
                    f.line("using var document = JsonDocument.ParseValue(ref reader);");
                    f.line("var json = document.RootElement;");
                    if let Some(d) = discriminator {
                        print_discriminator(f, d, &variants);
                    } else {
                        for (i, variant) in variants.iter().enumerate() {
                            f.block(
                                format_args!(
                                    "if ({} && Serialization.TryRead<{}>(json, options, out var value{i}))",
                                    variant.condition, variant.ty,
                                ),
                                |f| f.line(format_args!("return new {}(value{i}!);", variant.name)),
                            );
                        }
                    }
                    f.line("return new Unknown(json.Clone());");
                });
                f.blank();
                f.block(format_args!(
                    "public override void Write(Utf8JsonWriter writer, {name} value, JsonSerializerOptions options)"
                ), |f| {
                    f.block("switch (value)", |f| {
                        for variant in &variants {
                            f.line(format_args!(
                                "case {} item: JsonSerializer.Serialize(writer, item.Value, options); break;",
                                variant.name,
                            ));
                        }
                        f.line("case Unknown item: item.Value.WriteTo(writer); break;");
                        f.line("default: throw new JsonException(\"Unknown union variant.\");");
                    });
                });
            });
        });
        self.add("Models", name, f);
    }

    fn variant(
        &mut self,
        owner: &str,
        variant: String,
        ty: Type<'f>,
        shape: Option<&Shape<'f>>,
        wire: Option<&'f str>,
    ) -> Variant<'f> {
        let hint = format!("{owner}{variant}");
        let mut condition = condition(ty, &variant);
        let spelled = if let Some(shape) = shape {
            let mut merged = shape.clone();
            if let Some(branch) = object_shape(ty) {
                merged.merge(branch);
            }
            condition = object_condition(&merged, &variant);
            let name = self.names.take(&hint);
            self.object_model(&name, merged, "");
            name
        } else {
            self.ty(ty, &hint).spelling()
        };
        Variant {
            name: variant,
            ty: spelled,
            condition,
            wire,
        }
    }
}

struct Variant<'f> {
    name: String,
    ty: String,
    condition: String,
    wire: Option<&'f str>,
}

fn print_discriminator(f: &mut Source, discriminator: Discriminator<'_>, variants: &[Variant<'_>]) {
    let wire = literal(discriminator.wire_name());
    if variants.iter().any(|variant| variant.wire.is_some()) {
        f.block(format_args!(
            "if (json.ValueKind == JsonValueKind.Object && json.TryGetProperty({wire}, out var tag) && tag.ValueKind == JsonValueKind.String)"
        ), |f| {
            f.block("switch (tag.GetString())", |f| {
                for (i, variant) in variants.iter().enumerate() {
                    if let Some(wire) = variant.wire {
                        f.line(format_args!("case {}:", literal(wire)));
                        f.line(format_args!(
                            "    return Serialization.TryRead<{}>(json, options, out var item{i}) ? new {}(item{i}!) : new Unknown(json.Clone());",
                            variant.ty, variant.name,
                        ));
                    }
                }
            });
        });
    }
    if let Some(default) = variants.iter().find(|variant| variant.wire.is_none()) {
        f.block(
            format_args!(
                "if (Serialization.TryRead<{}>(json, options, out var fallback))",
                default.ty
            ),
            |f| f.line(format_args!("return new {}(fallback!);", default.name)),
        );
    }
}

fn type_label(ty: Type<'_>) -> String {
    match ty {
        Type::Model(model) => identifier(model.name()),
        Type::Scalar(value) => match value {
            Scalar::Boolean => "Boolean".to_owned(),
            Scalar::Bytes => "Bytes".to_owned(),
            Scalar::Binary => "Binary".to_owned(),
            Scalar::Number(n) if n.is_integer() => "Integer".to_owned(),
            Scalar::Number(_) => "Number".to_owned(),
            _ => identifier(&Name::new(scalar(value))),
        },
        Type::Array(_) => "List".to_owned(),
        Type::Enum(_) => "Enum".to_owned(),
        Type::Object(_) | Type::Intersection(_) => "Object".to_owned(),
        Type::Union(_) => "Union".to_owned(),
    }
}

fn variant_name(ty: Type<'_>, names: &mut Names) -> String {
    names.take(&format!("As{}", type_label(ty)))
}

fn priority(ty: Type<'_>) -> (u8, usize) {
    match underlying(ty) {
        Type::Enum(_) => (0, 0),
        Type::Object(_) | Type::Intersection(_) => {
            let required = object_shape(ty).map_or(0, |shape| shape.fields.values().filter(|p| p.required).count());
            (1, usize::MAX - required)
        }
        Type::Scalar(Scalar::Number(n)) if n.is_integer() => (2, 0),
        Type::Scalar(Scalar::String | Scalar::Unknown) => (4, 0),
        _ => (3, 0),
    }
}

fn object_condition(shape: &Shape<'_>, branch: &str) -> String {
    let mut condition = String::from("json.ValueKind == JsonValueKind.Object");
    for (i, property) in shape.fields.values().filter(|p| p.required).enumerate() {
        use std::fmt::Write;
        let wire = literal(property.field.wire_name());
        if let Type::Enum(values) = underlying(property.field.ty())
            && values.values().len() == 1
        {
            let value = values.values().next().unwrap();
            let matches = enum_match(&format!("field{branch}{i}"), value);
            write!(
                condition,
                " && json.TryGetProperty({wire}, out var field{branch}{i}) && ({matches})"
            )
            .unwrap();
        } else {
            write!(condition, " && json.TryGetProperty({wire}, out _)").unwrap();
        }
    }
    condition
}

fn condition(ty: Type<'_>, branch: &str) -> String {
    if let Some(shape) = object_shape(ty) {
        return object_condition(&shape, branch);
    }
    match underlying(ty) {
        Type::Enum(values) => format!(
            "({})",
            values
                .values()
                .map(|value| enum_match("json", value))
                .collect::<Vec<_>>()
                .join(" || ")
        ),
        Type::Array(_) => "json.ValueKind == JsonValueKind.Array".into(),
        Type::Scalar(Scalar::Boolean) => "json.ValueKind is JsonValueKind.True or JsonValueKind.False".into(),
        Type::Scalar(Scalar::Number(_)) => "json.ValueKind == JsonValueKind.Number".into(),
        Type::Scalar(Scalar::Null) => "json.ValueKind == JsonValueKind.Null".into(),
        Type::Scalar(
            Scalar::Uuid | Scalar::DateTime | Scalar::Date | Scalar::String | Scalar::Bytes | Scalar::Binary,
        ) => "json.ValueKind == JsonValueKind.String".into(),
        _ => "true".into(),
    }
}

fn enum_match(json: &str, value: EnumValue<'_>) -> String {
    match value {
        EnumValue::String(value) => format!(
            "{json}.ValueKind == JsonValueKind.String && {json}.ValueEquals({})",
            literal(value)
        ),
        EnumValue::Number(value) => {
            format!("{json}.ValueKind == JsonValueKind.Number && {json}.GetDouble() == {value:e}")
        }
        EnumValue::Boolean(value) => {
            let kind = if value { "True" } else { "False" };
            format!("{json}.ValueKind == JsonValueKind.{kind}")
        }
    }
}
