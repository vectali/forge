use std::collections::BTreeMap;

use crate::{Enum, EnumValue, Field, Name, Number, Object, Scalar, Type};

use super::{Names, RESERVED_MEMBERS, Sdk, Source, identifier, literal};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct JavaType {
    kind: Kind,
    pub nullable: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Kind {
    Scalar(&'static str, &'static str),
    Model(String),
    List(Box<JavaType>),
    Map(Box<JavaType>),
    Bytes,
    Upload,
    MultipartMap,
    BinaryResponse,
}

impl JavaType {
    fn new(kind: Kind) -> Self {
        Self { kind, nullable: false }
    }

    pub fn scalar(name: &'static str, decoder: &'static str) -> Self {
        Self::new(Kind::Scalar(name, decoder))
    }

    pub fn multipart_map() -> Self {
        Self::new(Kind::MultipartMap)
    }

    pub fn binary_response() -> Self {
        Self::new(Kind::BinaryResponse)
    }

    pub fn bytes() -> Self {
        Self::new(Kind::Bytes)
    }

    pub fn model(name: &str) -> Self {
        Self::new(Kind::Model(name.to_owned()))
    }

    pub fn render(&self, out: &mut Source) -> String {
        match &self.kind {
            Kind::Scalar(name, _) => {
                if let Some((_, short)) = name.rsplit_once('.') {
                    out.import(name);
                    short.to_owned()
                } else {
                    (*name).to_owned()
                }
            }
            Kind::Model(name) => {
                out.sdk_import(&format!("models.{name}"));
                name.clone()
            }
            Kind::List(item) => {
                out.import("java.util.List");
                format!("List<{}>", item.render(out))
            }
            Kind::Map(item) => {
                out.import("java.util.Map");
                format!("Map<String, {}>", item.render(out))
            }
            Kind::Bytes => "byte[]".into(),
            Kind::BinaryResponse => {
                out.sdk_import("BinaryResponse");
                "BinaryResponse".into()
            }
            Kind::MultipartMap => {
                out.import("java.util.Map");
                "Map<String, ?>".into()
            }
            Kind::Upload => {
                out.sdk_import("FileUpload");
                "FileUpload".into()
            }
        }
    }

    pub fn decoder(&self, out: &mut Source) -> String {
        self.decoder_at(out, 0)
    }

    fn decoder_at(&self, out: &mut Source, depth: usize) -> String {
        out.sdk_import("Json");
        let decoder = match &self.kind {
            Kind::Scalar(_, decoder) => format!("Json::{decoder}"),
            Kind::Model(name) => {
                self.render(out);
                format!("{name}::fromJson")
            }
            Kind::List(item) | Kind::Map(item) => {
                let method = if matches!(self.kind, Kind::List(_)) {
                    "list"
                } else {
                    "map"
                };
                let item = item.decoder_at(out, depth + 1);
                format!("value{depth} -> Json.{method}(value{depth}, {item})")
            }
            Kind::Bytes => "Json::bytes".into(),
            Kind::Upload | Kind::MultipartMap | Kind::BinaryResponse => unreachable!("non-JSON body"),
        };
        if self.nullable {
            format!("value{depth}Nullable -> Json.nullable(value{depth}Nullable, {decoder})")
        } else {
            decoder
        }
    }

    fn decode(&self, out: &mut Source, value: &str) -> String {
        let decoder = self.decoder(out);
        format!("Json.decode({value}, {decoder})")
    }

    fn copy(&self, out: &mut Source, value: &str, depth: usize) -> String {
        match &self.kind {
            Kind::List(item) | Kind::Map(item) => {
                out.sdk_import("Json");
                let method = if matches!(self.kind, Kind::List(_)) {
                    "copyList"
                } else {
                    "copyMap"
                };
                let item_name = format!("item{depth}");
                let copy = item.copy(out, &item_name, depth + 1);
                format!("Json.{method}({value}, {item_name} -> {copy})")
            }
            Kind::MultipartMap => {
                out.import("java.util.Map");
                format!("{value} == null ? null : Map.copyOf({value})")
            }
            Kind::Bytes => {
                out.sdk_import("Json");
                format!("Json.copyBytes({value})")
            }
            Kind::Scalar(_, "any") => {
                out.sdk_import("Json");
                format!("Json.any({value})")
            }
            _ => value.to_owned(),
        }
    }

    fn read(&self, out: &mut Source, value: &str) -> String {
        if self.has_bytes() {
            self.copy(out, value, 0)
        } else {
            value.to_owned()
        }
    }

    fn has_bytes(&self) -> bool {
        match &self.kind {
            Kind::Bytes => true,
            Kind::List(item) | Kind::Map(item) => item.has_bytes(),
            _ => false,
        }
    }

    pub fn variant_name(&self) -> String {
        match &self.kind {
            Kind::Scalar(name, _) => name.rsplit('.').next().unwrap_or(name).to_owned(),
            Kind::Model(name) => name.clone(),
            Kind::List(_) => "List".into(),
            Kind::Map(_) => "Map".into(),
            Kind::Bytes => "Bytes".into(),
            Kind::Upload => "Upload".into(),
            Kind::MultipartMap => "Parts".into(),
            Kind::BinaryResponse => "BinaryResponse".into(),
        }
    }
}

fn scalar_type(scalar: Scalar, multipart: bool) -> JavaType {
    match scalar {
        Scalar::Unknown => JavaType {
            kind: Kind::Scalar("Object", "any"),
            nullable: true,
        },
        Scalar::Null => JavaType {
            kind: Kind::Scalar("Void", "nil"),
            nullable: true,
        },
        Scalar::String => JavaType::scalar("String", "string"),
        Scalar::Boolean => JavaType::scalar("Boolean", "bool"),
        Scalar::Uuid => JavaType::scalar("java.util.UUID", "uuid"),
        Scalar::Date => JavaType::scalar("java.time.LocalDate", "date"),
        Scalar::DateTime => JavaType::scalar("java.time.OffsetDateTime", "dateTime"),
        Scalar::Number(number) => match number {
            Number::Int | Number::Int64 | Number::Uint32 => JavaType::scalar("Long", "int64"),
            Number::Int8 | Number::Int16 | Number::Int32 | Number::Uint8 | Number::Uint16 => {
                JavaType::scalar("Integer", "int32")
            }
            Number::Uint64 => JavaType::scalar("java.math.BigInteger", "integer"),
            Number::Float => JavaType::scalar("Float", "float32"),
            Number::Double => JavaType::scalar("java.math.BigDecimal", "decimal"),
        },
        Scalar::Binary if multipart => JavaType::new(Kind::Upload),
        Scalar::Bytes | Scalar::Binary => JavaType::bytes(),
    }
}

fn enum_type(values: Enum<'_>) -> JavaType {
    let first = values.values().next().expect("nonempty enum");
    match first {
        EnumValue::String(_) if values.values().all(|v| matches!(v, EnumValue::String(_))) => {
            scalar_type(Scalar::String, false)
        }
        EnumValue::Boolean(_) if values.values().all(|v| matches!(v, EnumValue::Boolean(_))) => {
            scalar_type(Scalar::Boolean, false)
        }
        EnumValue::Number(_) if values.values().all(|v| matches!(v, EnumValue::Number(_))) => {
            scalar_type(Scalar::Number(Number::Double), false)
        }
        _ => scalar_type(Scalar::Unknown, false),
    }
}

fn enum_value(value: EnumValue<'_>) -> String {
    match value {
        EnumValue::String(value) => literal(value),
        EnumValue::Number(value) => format!("new BigDecimal({})", literal(&value.to_string())),
        EnumValue::Boolean(value) => value.to_string(),
    }
}

fn without_null(ty: Type<'_>) -> (Type<'_>, bool) {
    if let Type::Union(union) = ty {
        let members: Vec<_> = union
            .members()
            .filter(|member| !matches!(member, Type::Scalar(Scalar::Null)))
            .collect();
        if let [member] = members[..] {
            return (member, true);
        }
    }
    (ty, false)
}

fn allows_null(ty: Type<'_>, depth: usize) -> bool {
    if depth > 64 {
        return false;
    }
    match ty {
        Type::Scalar(Scalar::Null | Scalar::Unknown) => true,
        Type::Union(union) => union.members().any(|member| allows_null(member, depth + 1)),
        Type::Intersection(intersection) => intersection.members().all(|member| allows_null(member, depth + 1)),
        Type::Model(model) => allows_null(model.ty(), depth + 1),
        _ => false,
    }
}

/// Resolves aliases for a body whose media type determines its representation.
pub(super) fn wire_type(mut ty: Type<'_>) -> Type<'_> {
    for _ in 0..64 {
        let (inner, _) = without_null(ty);
        match inner {
            Type::Model(model) => ty = model.ty(),
            _ => return inner,
        }
    }
    ty
}

/// Returns object members for flattening an intersection. Distinct types of
/// the same property stay in an intersection so both types can be decoded.
fn object_members<'f>(ty: Type<'f>, objects: &mut Vec<Object<'f>>, depth: usize) -> bool {
    if depth > 64 {
        return false;
    }
    match ty {
        Type::Object(object) => {
            objects.push(object);
            true
        }
        Type::Intersection(intersection) => intersection.members().all(|ty| object_members(ty, objects, depth + 1)),
        Type::Model(model) => object_members(model.ty(), objects, depth + 1),
        _ => false,
    }
}

pub(super) fn object_fields(ty: Type<'_>) -> Option<Vec<Field<'_>>> {
    let mut objects = Vec::new();
    if !object_members(ty, &mut objects, 0) {
        return None;
    }
    let mut fields: BTreeMap<&str, Field<'_>> = BTreeMap::new();
    for field in objects.into_iter().flat_map(Object::fields) {
        if let Some(previous) = fields.get(field.wire_name()) {
            if shape_key(previous.ty()) != shape_key(field.ty()) {
                return None;
            }
            if previous.is_required() || !field.is_required() {
                continue;
            }
        }
        fields.insert(field.wire_name(), field);
    }
    Some(fields.into_values().collect())
}

fn extra_type(ty: Type<'_>) -> Option<Type<'_>> {
    match ty {
        Type::Object(object) => object.extra(),
        Type::Intersection(intersection) => {
            let mut types: Vec<_> = intersection.members().filter_map(extra_type).collect();
            types.sort_by_cached_key(|ty| (matches!(ty, Type::Scalar(Scalar::Unknown)), shape_key(*ty)));
            types.into_iter().next()
        }
        _ => None,
    }
}

/// Gives anonymous composition members a stable order without following
/// model references, which may be recursive.
fn shape_key(ty: Type<'_>) -> String {
    match ty {
        Type::Scalar(scalar) => format!("scalar {scalar:?}"),
        Type::Enum(values) => {
            let mut values: Vec<_> = values.values().map(enum_value).collect();
            values.sort();
            format!("enum {values:?}")
        }
        Type::Array(array) => format!("array {}", shape_key(array.elem())),
        Type::Object(object) => {
            let mut fields: Vec<_> = object
                .fields()
                .map(|field| (field.wire_name(), field.is_required(), shape_key(field.ty())))
                .collect();
            fields.sort();
            format!("object {fields:?} {:?}", object.extra().map(shape_key))
        }
        Type::Union(union) => composition_key("union", union.members()),
        Type::Intersection(intersection) => composition_key("intersection", intersection.members()),
        Type::Model(model) => format!("model {}", model.schema_name()),
    }
}

fn composition_key<'f>(kind: &str, members: impl Iterator<Item = Type<'f>>) -> String {
    let mut members: Vec<_> = members.map(shape_key).collect();
    members.sort();
    format!("{kind} {members:?}")
}

impl<'f> Sdk<'f> {
    pub fn java_type(&mut self, ty: Type<'f>, hint: &str, multipart: bool) -> JavaType {
        let (inner, nullable) = without_null(ty);
        let mut mapped = match inner {
            Type::Scalar(scalar) => scalar_type(scalar, multipart),
            Type::Model(model) if multipart => match wire_type(model.ty()) {
                Type::Scalar(Scalar::Binary) => scalar_type(Scalar::Binary, true),
                Type::Array(array) => JavaType::new(Kind::List(Box::new(self.java_type(array.elem(), hint, true)))),
                _ => JavaType::model(&self.models[&model]),
            },
            Type::Model(model) => JavaType::model(&self.models[&model]),
            Type::Array(array) => JavaType::new(Kind::List(Box::new(self.java_type(array.elem(), hint, multipart)))),
            Type::Object(object) if object.fields().len() == 0 && object.extra().is_some() => {
                let value = self.java_type(object.extra().unwrap(), &format!("{hint}Value"), multipart);
                JavaType::new(Kind::Map(Box::new(value)))
            }
            Type::Enum(values)
                if values.values().len() == 1 && !matches!(values.values().next(), Some(EnumValue::String(_))) =>
            {
                enum_type(values)
            }
            _ => {
                let name = self.class_names.take(identifier(hint.to_owned()));
                self.named_model(&name, inner, "");
                JavaType::model(&name)
            }
        };
        mapped.nullable |= nullable || allows_null(inner, 0);
        mapped
    }

    pub fn named_model(&mut self, name: &str, ty: Type<'f>, description: &str) {
        let (inner, nullable) = without_null(ty);
        if nullable {
            let value = self.java_type(inner, &format!("{name}Value"), false);
            let mut out = self.source("models");
            value_class(
                &mut out,
                name,
                description,
                JavaType {
                    nullable: true,
                    ..value
                },
                None,
            );
            self.add(name, out);
            return;
        }

        let mut out = self.source("models");
        match inner {
            Type::Enum(values) => value_class(&mut out, name, description, enum_type(values), Some(values)),
            Type::Union(union) => {
                let discriminator = union.discriminator();
                let mut members: Vec<_> = union
                    .members()
                    .filter(|ty| !matches!(ty, Type::Scalar(Scalar::Null)))
                    .map(|ty| (shape_key(ty), ty))
                    .collect();
                if let Some(discriminator) = discriminator {
                    members.extend(discriminator.cases().map(|(_, ty)| (shape_key(ty), ty)));
                }
                members.sort_by(|a, b| a.0.cmp(&b.0));
                members.dedup_by(|a, b| a.0 == b.0);
                let mut variants = Vec::new();
                let mut names = Names::default();
                for (i, (key, ty)) in members.into_iter().enumerate() {
                    let mapped = self.java_type(ty, &format!("{name}Variant{}", i + 1), false);
                    let cases = discriminator
                        .into_iter()
                        .flat_map(|discriminator| discriminator.cases())
                        .filter_map(|(value, ty)| (shape_key(ty) == key).then_some(value))
                        .collect();
                    variants.push(Variant {
                        name: names.take(mapped.variant_name()),
                        ty: mapped,
                        cases,
                    });
                }
                let fallback = discriminator
                    .and_then(|discriminator| discriminator.default())
                    .and_then(|model| {
                        let name = &self.models[&model];
                        variants
                            .iter()
                            .find(|variant| variant.ty == JavaType::model(name))
                            .map(|variant| variant.name.clone())
                    });
                union_class(
                    &mut out,
                    name,
                    description,
                    &variants,
                    discriminator.map(|discriminator| discriminator.wire_name()),
                    fallback.as_deref(),
                    allows_null(inner, 0),
                );
            }
            Type::Object(object) if object.fields().len() > 0 || object.extra().is_none() => {
                let fields = self.dto_fields(name, object.fields().collect(), object.extra());
                fields.render_model(&mut out, name, description);
            }
            Type::Intersection(intersection) => {
                if let Some(properties) = object_fields(inner) {
                    let fields = self.dto_fields(name, properties, extra_type(inner));
                    fields.render_model(&mut out, name, description);
                } else {
                    let mut members: Vec<_> = intersection.members().collect();
                    members.sort_by_cached_key(|ty| shape_key(*ty));
                    let variants: Vec<_> = members
                        .into_iter()
                        .enumerate()
                        .map(|(i, ty)| self.java_type(ty, &format!("{name}Part{}", i + 1), false))
                        .collect();
                    intersection_class(&mut out, name, description, &variants);
                }
            }
            _ => {
                let value = self.java_type(inner, &format!("{name}Value"), false);
                value_class(&mut out, name, description, value, None);
            }
        }
        self.add(name, out);
    }

    fn dto_fields(&mut self, name: &str, mut properties: Vec<Field<'f>>, extra: Option<Type<'f>>) -> Fields<'f> {
        properties.sort_by_key(|field| field.wire_name());
        let mut fields = Fields::new();
        if let Some(extra) = extra {
            fields.extra = Some(self.java_type(extra, &format!("{name}AdditionalProperty"), false));
        }
        for field in properties {
            let ty = self.java_type(field.ty(), &format!("{name}{}", field.name().pascal()), false);
            fields.push(FieldSpec::new(field, ty));
        }
        fields
    }
}

pub(super) struct FieldSpec<'f> {
    pub name: String,
    pub wire_name: &'f str,
    pub ty: JavaType,
    pub required: bool,
    readonly: bool,
    sensitive: bool,
    description: &'f str,
}

impl<'f> FieldSpec<'f> {
    pub fn new(field: Field<'f>, ty: JavaType) -> Self {
        Self {
            name: identifier(field.name().camel()),
            wire_name: field.wire_name(),
            ty,
            required: field.is_required(),
            readonly: field.is_read_only(),
            sensitive: field.is_sensitive(),
            description: field.description(),
        }
    }

    pub fn body(name: String, ty: JavaType, required: bool, description: &'f str) -> Self {
        Self {
            name,
            wire_name: "body",
            ty,
            required,
            readonly: false,
            sensitive: false,
            description,
        }
    }

    pub fn presence(&self) -> String {
        format!("has{}", Name::new(&self.name).pascal())
    }
}

pub(super) struct Fields<'f> {
    pub entries: Vec<FieldSpec<'f>>,
    names: Names,
    extra: Option<JavaType>,
}

impl<'f> Fields<'f> {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            names: Names::with_reserved(RESERVED_MEMBERS),
            extra: None,
        }
    }

    pub fn push(&mut self, mut field: FieldSpec<'f>) -> usize {
        if self.extra.is_some() {
            self.names.0.insert("additionalProperties".into());
            self.names.0.insert("additionalProperty".into());
        }
        let base = field.name.clone();
        let mut suffix = 2;
        loop {
            let presence = field.presence();
            if !self.names.0.contains(&field.name) && !self.names.0.contains(&presence) {
                self.names.0.insert(field.name.clone());
                self.names.0.insert(presence);
                break;
            }
            field.name = format!("{base}{suffix}");
            suffix += 1;
        }
        self.entries.push(field);
        self.entries.len() - 1
    }

    pub fn render_request(&self, out: &mut Source, name: &str, description: &str) {
        self.start(out, name, description, false);
        self.builder(out, name);
        out.close();
    }

    fn render_model(&self, out: &mut Source, name: &str, description: &str) {
        self.start(out, name, description, true);
        self.codec(out, name);
        equality(out, name);
        out.blank();
        out.line("@Override");
        out.open("public String toString()");
        out.import("java.util.LinkedHashMap");
        out.import("java.util.Map");
        out.line("Map<String, Object> values = new LinkedHashMap<>();");
        for field in &self.entries {
            if !field.sensitive {
                let wire = literal(field.wire_name);
                let id = &field.name;
                out.open(format_args!("if (present.contains({}))", literal(id)));
                out.line(format_args!("values.put({wire}, this.{id});"));
                out.close();
            }
        }
        out.line(format_args!("return \"{name}\" + values;"));
        out.close();
        out.blank();
        self.builder(out, name);
        out.close();
    }

    fn start(&self, out: &mut Source, name: &str, description: &str, model: bool) {
        let implements = if model { " implements Json.Value" } else { "" };
        if model {
            out.sdk_import("Json");
        }
        out.doc(description);
        out.open(format_args!("public final class {name}{implements}"));
        if !self.entries.is_empty() {
            out.import("java.util.Set");
            out.line("private final Set<String> present;");
        }
        for field in &self.entries {
            let ty = field.ty.render(out);
            out.line(format_args!("private final {ty} {};", field.name));
        }
        if let Some(extra) = &self.extra {
            out.import("java.util.Map");
            let ty = extra.render(out);
            out.line(format_args!("private final Map<String, {ty}> additionalProperties;"));
        }
        if !self.entries.is_empty() || self.extra.is_some() {
            out.blank();
        }
        out.open(format_args!("private {name}(Builder builder)"));
        if !self.entries.is_empty() {
            out.line("this.present = Set.copyOf(builder.present);");
        }
        for field in &self.entries {
            let id = &field.name;
            let source = format!("builder.{id}");
            if field.required && !field.readonly {
                out.open(format_args!("if (!present.contains(\"{id}\"))"));
                out.line(format_args!(
                    "throw new IllegalStateException(\"Missing required field {id}\");"
                ));
                out.close();
            }
            let copy = field.ty.copy(out, &source, 0);
            out.line(format_args!("this.{id} = {copy};"));
        }
        if let Some(extra) = &self.extra {
            let copy = extra.copy(out, "item", 1);
            out.sdk_import("Json");
            out.line(format_args!(
                "this.additionalProperties = Json.copyMap(builder.additionalProperties, item -> {copy});"
            ));
        }
        out.close();
        out.blank();
        out.open("public static Builder builder()");
        out.line("return new Builder();");
        out.close();
        for field in &self.entries {
            out.blank();
            out.doc(field.description);
            let ty = field.ty.render(out);
            let id = &field.name;
            out.open(format_args!("public {ty} {id}()"));
            let value = field.ty.read(out, &format!("this.{id}"));
            out.line(format_args!("return {value};"));
            out.close();
            if !field.required || field.readonly {
                out.blank();
                out.open(format_args!("public boolean {}()", field.presence()));
                out.line(format_args!("return present.contains(\"{id}\");"));
                out.close();
            }
        }
        if let Some(extra) = &self.extra {
            out.blank();
            let ty = extra.render(out);
            out.open(format_args!("public Map<String, {ty}> additionalProperties()"));
            let copy = extra.read(out, "item");
            if extra.has_bytes() {
                out.line(format_args!(
                    "return Json.copyMap(additionalProperties, item -> {copy});"
                ));
            } else {
                out.line("return additionalProperties;");
            }
            out.close();
        }
        out.blank();
    }

    fn builder(&self, out: &mut Source, name: &str) {
        out.open("public static final class Builder");
        for field in &self.entries {
            let ty = field.ty.render(out);
            out.line(format_args!("private {ty} {};", field.name));
        }
        if !self.entries.is_empty() {
            out.import("java.util.HashSet");
            out.line("private final Set<String> present = new HashSet<>();");
        }
        if let Some(extra) = &self.extra {
            let ty = extra.render(out);
            out.line(format_args!(
                "private final Map<String, {ty}> additionalProperties = new LinkedHashMap<>();"
            ));
        }
        if !self.entries.is_empty() || self.extra.is_some() {
            out.blank();
        }
        out.line("private Builder() {}");
        for field in &self.entries {
            out.blank();
            let ty = field.ty.render(out);
            let id = &field.name;
            out.open(format_args!("public Builder {id}({ty} value)"));
            let value = if field.ty.nullable {
                "value".to_owned()
            } else {
                out.import("java.util.Objects");
                format!("Objects.requireNonNull(value, \"{id}\")")
            };
            out.line(format_args!("this.{id} = {value};"));
            out.line(format_args!("present.add(\"{id}\");"));
            out.line("return this;");
            out.close();
        }
        if let Some(extra) = &self.extra {
            out.blank();
            let ty = extra.render(out);
            out.open(format_args!(
                "public Builder additionalProperty(String key, {ty} value)"
            ));
            if !self.entries.is_empty() {
                let keys: Vec<_> = self.entries.iter().map(|field| literal(field.wire_name)).collect();
                out.open(format_args!("if (Set.of({}).contains(key))", keys.join(", ")));
                out.line("throw new IllegalArgumentException(\"Additional property is a declared field\");");
                out.close();
            }
            out.line("additionalProperties.put(key, value);");
            out.line("return this;");
            out.close();
        }
        out.blank();
        out.open(format_args!("public {name} build()"));
        out.line(format_args!("return new {name}(this);"));
        out.close();
        out.close();
    }

    fn codec(&self, out: &mut Source, name: &str) {
        out.import("java.util.Map");
        out.open(format_args!("public static {name} fromJson(Object value)"));
        if self.entries.is_empty() && self.extra.is_none() {
            out.line("Json.object(value);");
            out.line("return builder().build();");
        } else {
            out.line("Map<String, Object> json = Json.object(value);");
            out.line("Builder builder = builder();");
            for field in &self.entries {
                let wire = literal(field.wire_name);
                let id = &field.name;
                out.open(format_args!("if (json.containsKey({wire}))"));
                let decoded = field.ty.decode(out, &format!("json.get({wire})"));
                out.line(format_args!("builder.{id}({decoded});"));
                out.close();
                if field.required && !field.readonly {
                    out.open(format_args!("if (!json.containsKey({wire}))"));
                    out.line(format_args!(
                        "throw new IllegalArgumentException(\"Missing required field {id}\");"
                    ));
                    out.close();
                }
            }
            if let Some(extra) = &self.extra {
                let keys: Vec<_> = self.entries.iter().map(|field| literal(field.wire_name)).collect();
                out.line(format_args!("Set<String> known = Set.of({});", keys.join(", ")));
                out.open("for (Map.Entry<String, Object> entry : json.entrySet())");
                out.open("if (!known.contains(entry.getKey()))");
                let decoded = extra.decode(out, "entry.getValue()");
                out.line(format_args!("builder.additionalProperty(entry.getKey(), {decoded});"));
                out.close();
                out.close();
            }
            out.line("return builder.build();");
        }
        out.close();
        out.blank();
        out.line("@Override");
        out.open("public Map<String, Object> toJson()");
        out.line("return json(false);");
        out.close();
        out.blank();
        out.line("@Override");
        out.open("public Map<String, Object> toRequestJson()");
        out.line("return json(true);");
        out.close();
        out.blank();
        out.open("private Map<String, Object> json(boolean request)");
        out.import("java.util.LinkedHashMap");
        out.line("Map<String, Object> json = new LinkedHashMap<>();");
        for field in &self.entries {
            let id = &field.name;
            let wire = literal(field.wire_name);
            let guard = if field.readonly { "!request && " } else { "" };
            out.open(format_args!("if ({guard}present.contains(\"{id}\"))"));
            let value = field.ty.read(out, &format!("this.{id}"));
            out.line(format_args!("json.put({wire}, {value});"));
            out.close();
        }
        if self.extra.is_some() {
            out.line("json.putAll(additionalProperties());");
        }
        out.line("return json;");
        out.close();
    }
}

fn equality(out: &mut Source, name: &str) {
    out.import("java.util.Objects");
    out.blank();
    out.line("@Override");
    out.open("public boolean equals(Object other)");
    out.line(format_args!(
        "return this == other || other instanceof {name} && Objects.equals(Json.any(this), Json.any(other));"
    ));
    out.close();
    out.blank();
    out.line("@Override");
    out.open("public int hashCode()");
    out.line("return Objects.hashCode(Json.any(this));");
    out.close();
}

fn value_class(out: &mut Source, name: &str, description: &str, ty: JavaType, values: Option<Enum<'_>>) {
    out.sdk_import("Json");
    let java = ty.render(out);
    out.doc(description);
    out.open(format_args!("public final class {name} implements Json.Value"));
    if let Some(values) = values {
        let mut values: Vec<_> = values.values().collect();
        values.sort_by_cached_key(|&value| enum_value(value));
        let mut names = Names::default();
        for value in values {
            let word = match value {
                EnumValue::String(value) => value.to_owned(),
                EnumValue::Boolean(value) => value.to_string(),
                EnumValue::Number(value) => format!(
                    "{}{}",
                    if value.is_sign_negative() {
                        "negative_"
                    } else {
                        "value_"
                    },
                    value.abs()
                ),
            };
            let word = Name::new(&word).snake().to_uppercase();
            let word = if word.is_empty() {
                "EMPTY".into()
            } else {
                identifier(word)
            };
            let constant = names.take(word);
            if matches!(value, EnumValue::Number(_)) {
                out.import("java.math.BigDecimal");
            }
            out.line(format_args!(
                "public static final {name} {constant} = of({});",
                enum_value(value)
            ));
        }
        out.blank();
    }
    out.line(format_args!("private final {java} value;"));
    out.blank();
    out.open(format_args!("private {name}({java} value)"));
    let value = if ty.nullable {
        "value"
    } else {
        out.import("java.util.Objects");
        "Objects.requireNonNull(value, \"value\")"
    };
    let value = ty.copy(out, value, 0);
    out.line(format_args!("this.value = {value};"));
    out.close();
    out.blank();
    out.open(format_args!("public static {name} of({java} value)"));
    out.line(format_args!("return new {name}(value);"));
    out.close();
    out.blank();
    out.open(format_args!("public {java} value()"));
    let value = ty.read(out, "value");
    out.line(format_args!("return {value};"));
    out.close();
    out.blank();
    out.open(format_args!("public static {name} fromJson(Object value)"));
    let value = ty.decode(out, "value");
    out.line(format_args!("return of({value});"));
    out.close();
    out.blank();
    out.line("@Override");
    out.open("public Object toJson()");
    out.line("return value();");
    out.close();
    out.blank();
    out.line("@Override");
    out.open("public Object toRequestJson()");
    out.line("return Json.request(value);");
    out.close();
    equality(out, name);
    out.blank();
    out.line("@Override");
    out.open("public String toString()");
    out.line("return Objects.toString(value);");
    out.close();
    out.close();
}

pub(super) struct Variant<'f> {
    pub name: String,
    pub ty: JavaType,
    cases: Vec<&'f str>,
}

impl Variant<'_> {
    pub fn new(name: String, ty: JavaType) -> Self {
        Self {
            name,
            ty,
            cases: Vec::new(),
        }
    }
}

fn variant_class(out: &mut Source, name: &str, description: &str, variants: &[Variant<'_>], json: bool) {
    if json {
        out.sdk_import("Json");
    }
    out.import("java.util.Objects");
    out.import("java.util.Optional");
    out.doc(description);
    let implements = if json { " implements Json.Value" } else { "" };
    out.open(format_args!("public final class {name}{implements}"));
    out.line("private final int variant;");
    out.line("private final Object value;");
    out.blank();
    out.open(format_args!("private {name}(int variant, Object value)"));
    out.line("this.variant = variant;");
    out.line("this.value = value;");
    out.close();
    for (i, variant) in variants.iter().enumerate() {
        let id = &variant.name;
        let java = variant.ty.render(out);
        out.blank();
        out.open(format_args!("public static {name} of{id}({java} value)"));
        let value = if variant.ty.nullable {
            "value"
        } else {
            "Objects.requireNonNull(value, \"value\")"
        };
        let value = variant.ty.copy(out, value, 0);
        out.line(format_args!("return new {name}({i}, {value});"));
        out.close();
        out.blank();
        if java.contains('<') {
            out.line("@SuppressWarnings(\"unchecked\")");
        }
        out.open(format_args!("public Optional<{java}> as{id}()"));
        out.open(format_args!("if (variant != {i})"));
        out.line("return Optional.empty();");
        out.close();
        let value = variant.ty.read(out, &format!("({java}) value"));
        out.line(format_args!("return Optional.ofNullable({value});"));
        out.close();
    }
    if !json {
        return;
    }
    out.blank();
    out.line("@Override");
    out.open("public Object toJson()");
    out.line("return Json.any(value);");
    out.close();
    out.blank();
    out.line("@Override");
    out.open("public Object toRequestJson()");
    out.line("return Json.request(value);");
    out.close();
    equality(out, name);
    out.blank();
    out.line("@Override");
    out.open("public String toString()");
    out.line("return Objects.toString(value);");
    out.close();
}

fn union_class(
    out: &mut Source,
    name: &str,
    description: &str,
    variants: &[Variant<'_>],
    discriminator: Option<&str>,
    fallback: Option<&str>,
    nullable: bool,
) {
    variant_class(out, name, description, variants, true);
    out.blank();
    out.open(format_args!("public static {name} fromJson(Object value)"));
    if nullable {
        out.open("if (value == null)");
        out.line("return null;");
        out.close();
    }
    if let Some(discriminator) = discriminator {
        out.line(format_args!(
            "Object tag = Json.object(value).get({});",
            literal(discriminator)
        ));
        for variant in variants {
            let mut cases = variant.cases.clone();
            cases.sort_unstable();
            for case in cases {
                out.open(format_args!("if ({}.equals(tag))", literal(case)));
                let decoded = variant.ty.decode(out, "value");
                out.line(format_args!("return of{}({decoded});", variant.name));
                out.close();
            }
        }
        if let Some(variant) = variants.iter().find(|variant| Some(variant.name.as_str()) == fallback) {
            let decoded = variant.ty.decode(out, "value");
            out.line(format_args!("return of{}({decoded});", variant.name));
        } else {
            out.line("throw new IllegalArgumentException(\"Unknown union discriminator\");");
        }
    } else {
        for variant in variants {
            out.open("try");
            let decoded = variant.ty.decode(out, "value");
            out.line(format_args!("return of{}({decoded});", variant.name));
            out.close();
            out.open("catch (IllegalArgumentException ignored)");
            out.line("// Try the next member.");
            out.close();
        }
        out.line("throw new IllegalArgumentException(\"Value does not match any union member\");");
    }
    out.close();
    out.close();
}

pub(super) fn response_class(out: &mut Source, name: &str, variants: &[Variant<'_>]) {
    variant_class(out, name, "The body of a successful response.", variants, false);
    out.close();
}

fn intersection_class(out: &mut Source, name: &str, description: &str, variants: &[JavaType]) {
    out.sdk_import("Json");
    out.doc(description);
    out.open(format_args!("public final class {name} implements Json.Value"));
    out.line("private final Object value;");
    out.blank();
    out.open(format_args!("private {name}(Object value)"));
    out.line("this.value = Json.any(value);");
    out.close();
    out.blank();
    out.open(format_args!("public static {name} fromJson(Object value)"));
    for ty in variants {
        let decoded = ty.decode(out, "value");
        out.line(format_args!("{decoded};"));
    }
    out.line(format_args!("return new {name}(value);"));
    out.close();
    for (i, ty) in variants.iter().enumerate() {
        let java = ty.render(out);
        out.blank();
        out.open(format_args!("public {java} part{}()", i + 1));
        let decoded = ty.decode(out, "value");
        out.line(format_args!("return {decoded};"));
        out.close();
    }
    out.blank();
    out.line("@Override");
    out.open("public Object toJson()");
    out.line("return value;");
    out.close();
    equality(out, name);
    out.blank();
    out.line("@Override");
    out.open("public String toString()");
    out.line("return Objects.toString(value);");
    out.close();
    out.close();
}
