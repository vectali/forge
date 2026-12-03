use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::{Enum, EnumValue, Field, Forge, Model, Name, Number, Scalar, Type};

use super::file::{Class, PackageFile, Source, literal};
use super::{Names, class_name, member_name};

pub(super) fn codec() -> Class {
    Class::new("Internal", "Codec")
}

pub(super) fn omitted() -> Class {
    Class::new("", "Omitted")
}

#[derive(Clone, Debug)]
pub(super) enum Kind {
    Scalar(&'static str),
    Class(Class),
    List(Box<Kind>),
    Map(Box<Kind>),
    Union(Vec<Kind>),
    Tagged {
        key: String,
        cases: BTreeMap<String, Kind>,
        fallback: Option<Box<Kind>>,
    },
}

impl Kind {
    fn names(&self, out: &mut Source<'_>, docs: bool, names: &mut BTreeSet<String>) {
        match self {
            Kind::Scalar(name) => {
                names.insert((*name).into());
            }
            Kind::Class(class) => {
                names.insert(out.ident(class));
            }
            Kind::List(element) if docs => {
                names.insert(format!("list<{}>", element.hint(out, true, None)));
            }
            Kind::Map(element) if docs => {
                names.insert(format!("array<string, {}>", element.hint(out, true, None)));
            }
            Kind::List(_) | Kind::Map(_) => {
                names.insert("array".into());
            }
            Kind::Union(members) => {
                for member in members {
                    member.names(out, docs, names);
                }
            }
            Kind::Tagged { cases, fallback, .. } => {
                for member in cases.values().chain(fallback.iter().map(Box::as_ref)) {
                    member.names(out, docs, names);
                }
            }
        }
    }

    pub fn hint(&self, out: &mut Source<'_>, docs: bool, default: Option<DefaultValue>) -> String {
        let mut names = BTreeSet::new();
        self.names(out, docs, &mut names);
        if names.contains("mixed") || names.is_empty() {
            return "mixed".into();
        }
        match default {
            Some(DefaultValue::Null) => {
                names.insert("null".into());
            }
            Some(DefaultValue::Omitted) => {
                names.insert(out.ident(&omitted()));
            }
            None => {}
        }
        if !docs && names.len() == 2 && names.remove("null") {
            return format!("?{}", names.first().unwrap());
        }
        names.into_iter().collect::<Vec<_>>().join("|")
    }

    pub fn descriptor(&self, out: &mut Source<'_>) -> String {
        match self {
            Kind::Scalar(name) => literal(name),
            Kind::Class(class) => format!("{}::class", out.ident(class)),
            Kind::List(element) => format!("['list', {}]", element.descriptor(out)),
            Kind::Map(element) => format!("['map', {}]", element.descriptor(out)),
            Kind::Union(members) => {
                let members = members.iter().map(|member| member.descriptor(out)).collect::<Vec<_>>();
                format!("['union', [{}]]", members.join(", "))
            }
            Kind::Tagged { key, cases, fallback } => {
                let cases = cases
                    .iter()
                    .map(|(tag, kind)| format!("{} => {}", literal(tag), kind.descriptor(out)))
                    .collect::<Vec<_>>()
                    .join(", ");
                let fallback = fallback
                    .as_ref()
                    .map_or_else(|| "null".into(), |kind| kind.descriptor(out));
                format!("['tagged', {}, [{cases}], {fallback}]", literal(key))
            }
        }
    }

    fn accepts_null(&self) -> bool {
        match self {
            Kind::Scalar("null" | "mixed") => true,
            Kind::Union(members) => members.iter().any(Self::accepts_null),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Mode {
    Response,
    Input,
    Multipart,
}

pub(super) struct Models<'f> {
    pub namespace: &'f str,
    pub names: Names,
    pub files: Vec<PackageFile>,
    declared: HashMap<Model<'f>, Class>,
    directional: HashMap<(Model<'f>, Mode), Class>,
    written: BTreeSet<Class>,
    aliases: Vec<Model<'f>>,
    resolved_aliases: HashMap<(Model<'f>, Mode), Kind>,
}

impl<'f> Models<'f> {
    pub fn new(namespace: &'f str, mut names: Names, forge: &'f Forge) -> Self {
        let mut models: Vec<_> = forge.groups().flat_map(|group| group.models()).collect();
        models.sort_by_key(|model| model.schema_name());
        let declared = models
            .into_iter()
            .filter(|model| is_class(non_null(model.ty()).0))
            .map(|model| {
                let name = names.take(class_name(model.name().pascal()));
                (model, Class::new("Models", name))
            })
            .collect();
        Self {
            namespace,
            names,
            files: Vec::new(),
            declared,
            directional: HashMap::new(),
            written: BTreeSet::new(),
            aliases: Vec::new(),
            resolved_aliases: HashMap::new(),
        }
    }

    pub fn model_files(&mut self, forge: &'f Forge) {
        let mut models: Vec<_> = forge.groups().flat_map(|group| group.models()).collect();
        models.sort_by_key(|model| model.schema_name());
        for model in models {
            self.model(model, Mode::Response);
        }
    }

    pub fn kind(&mut self, ty: Type<'f>, name: &str, mode: Mode) -> Kind {
        self.plan(ty, name, mode, None)
    }

    fn plan(&mut self, ty: Type<'f>, name: &str, mode: Mode, declared: Option<&Class>) -> Kind {
        match ty {
            Type::Model(model) => self.model(model, mode),
            Type::Scalar(Scalar::Binary) if mode == Mode::Multipart => Kind::Class(Class::new("", "Upload")),
            Type::Scalar(scalar) => Kind::Scalar(scalar_name(scalar)),
            Type::Enum(values) if enum_type(values).is_none() => Kind::Scalar("bool"),
            Type::Enum(values) => {
                let class = self.class(name, declared);
                self.files.push(enum_file(self.namespace, &class, values));
                Kind::Class(class)
            }
            Type::Array(array) => Kind::List(Box::new(self.kind(array.elem(), &format!("{name}Item"), mode))),
            Type::Object(object) if object.fields().len() == 0 && object.extra().is_some() => {
                let element = self.kind(object.extra().unwrap(), &format!("{name}Value"), mode);
                Kind::Map(Box::new(element))
            }
            Type::Object(_) | Type::Intersection(_) => {
                let mut shape = Shape::default();
                if !shape.collect(ty, &mut Vec::new()) {
                    return Kind::Scalar("mixed");
                }
                let class = self.class(name, declared);
                self.object(&class, shape, mode);
                Kind::Class(class)
            }
            Type::Union(union) => {
                let (inner, nullable) = non_null(ty);
                if nullable {
                    let kind = self.plan(inner, name, mode, declared);
                    return Kind::Union(vec![Kind::Scalar("null"), kind]);
                }
                if let Some(discriminator) = union.discriminator() {
                    let mut cases: Vec<_> = discriminator.cases().collect();
                    cases.sort_by_key(|&(tag, _)| tag);
                    return Kind::Tagged {
                        key: discriminator.wire_name().into(),
                        cases: cases
                            .into_iter()
                            .map(|(tag, ty)| {
                                let name = format!("{name}{}", Name::new(tag).pascal());
                                (tag.into(), self.kind(ty, &name, mode))
                            })
                            .collect(),
                        fallback: discriminator.default().map(|model| Box::new(self.model(model, mode))),
                    };
                }
                let mut members = union.members().collect::<Vec<_>>();
                members.sort_by_key(|member| match member {
                    Type::Scalar(Scalar::Unknown) => 2,
                    Type::Scalar(Scalar::Number(Number::Float | Number::Double)) => 1,
                    _ => 0,
                });
                Kind::Union(
                    members
                        .into_iter()
                        .enumerate()
                        .map(|(index, member)| self.kind(member, &format!("{name}Variant{}", index + 1), mode))
                        .collect(),
                )
            }
        }
    }

    fn class(&mut self, name: &str, declared: Option<&Class>) -> Class {
        declared
            .cloned()
            .unwrap_or_else(|| Class::new("Models", self.names.take(class_name(name.into()))))
    }

    fn model(&mut self, model: Model<'f>, mode: Mode) -> Kind {
        let mode = if mode == Mode::Response || !needs_input(model.ty(), mode, &mut vec![model]) {
            Mode::Response
        } else {
            mode
        };
        let Some(mut class) = self.declared.get(&model).cloned() else {
            if let Some(kind) = self.resolved_aliases.get(&(model, mode)) {
                return kind.clone();
            }
            // Alias schemas have no PHP class to refer to in a recursive type.
            if self.aliases.contains(&model) {
                return Kind::Scalar("mixed");
            }
            self.aliases.push(model);
            let result = self.kind(model.ty(), &model.name().pascal(), mode);
            self.aliases.pop();
            self.resolved_aliases.insert((model, mode), result.clone());
            return result;
        };
        if mode != Mode::Response {
            class = self
                .directional
                .entry((model, mode))
                .or_insert_with(|| {
                    let suffix = if mode == Mode::Multipart { "Multipart" } else { "Input" };
                    Class::new("Models", self.names.take(format!("{}{suffix}", class.name)))
                })
                .clone();
        }
        let (ty, nullable) = non_null(model.ty());
        let mut kind = Kind::Class(class.clone());
        if self.written.insert(class.clone()) {
            match ty {
                Type::Enum(values) => self.files.push(enum_file(self.namespace, &class, values)),
                _ => {
                    let mut shape = Shape {
                        description: model.description(),
                        ..Shape::default()
                    };
                    if shape.collect(ty, &mut Vec::new()) {
                        self.object(&class, shape, mode);
                    } else {
                        kind = Kind::Scalar("mixed");
                    }
                }
            }
        }
        if nullable {
            Kind::Union(vec![Kind::Scalar("null"), kind])
        } else {
            kind
        }
    }

    fn object(&mut self, class: &Class, shape: Shape<'f>, mode: Mode) {
        let mut names = Names::default();
        let properties = shape
            .fields
            .into_values()
            .filter(|(field, _)| mode == Mode::Response || !field.is_read_only())
            .map(|(field, required)| {
                let name = names.take(member_name(field.name().camel()));
                let kind = self.kind(field.ty(), &format!("{}{}", class.name, field.name().pascal()), mode);
                Property::new(
                    name,
                    field.wire_name(),
                    field.description(),
                    kind,
                    required,
                    field.is_read_only(),
                )
            })
            .collect::<Vec<_>>();

        let extra = shape.extra.map(|ty| {
            let name = names.take("additionalProperties".into());
            let kind = self.kind(ty, &format!("{}Value", class.name), mode);
            Extra { name, kind }
        });
        self.files.push(dto_file(
            self.namespace,
            class,
            shape.description,
            &properties,
            extra.as_ref(),
            true,
        ));
    }
}

fn scalar_name(scalar: Scalar) -> &'static str {
    match scalar {
        Scalar::Unknown => "mixed",
        Scalar::Null => "null",
        Scalar::Boolean => "bool",
        Scalar::Number(number) if number.is_integer() => "int",
        Scalar::Number(_) => "float",
        Scalar::String | Scalar::Uuid | Scalar::DateTime | Scalar::Date | Scalar::Bytes | Scalar::Binary => "string",
    }
}

fn non_null(ty: Type<'_>) -> (Type<'_>, bool) {
    if let Type::Union(union) = ty {
        let mut members = union.members().filter(|ty| !matches!(ty, Type::Scalar(Scalar::Null)));
        if let Some(inner) = members.next()
            && members.next().is_none()
            && union.members().len() > 1
        {
            return (inner, true);
        }
    }
    (ty, false)
}

fn is_class(ty: Type<'_>) -> bool {
    match ty {
        Type::Enum(values) => enum_type(values).is_some(),
        Type::Object(object) => object.fields().len() != 0 || object.extra().is_none(),
        Type::Intersection(_) => Shape::default().collect(ty, &mut Vec::new()),
        _ => false,
    }
}

fn needs_input<'f>(ty: Type<'f>, mode: Mode, seen: &mut Vec<Model<'f>>) -> bool {
    match ty {
        Type::Scalar(Scalar::Binary) => mode == Mode::Multipart,
        Type::Model(model) if !seen.contains(&model) => {
            seen.push(model);
            let needs = needs_input(model.ty(), mode, seen);
            seen.pop();
            needs
        }
        Type::Object(object) => {
            object
                .fields()
                .any(|field| field.is_read_only() || needs_input(field.ty(), mode, seen))
                || object.extra().is_some_and(|ty| needs_input(ty, mode, seen))
        }
        Type::Array(array) => needs_input(array.elem(), mode, seen),
        Type::Union(union) => union.members().any(|member| needs_input(member, mode, seen)),
        Type::Intersection(intersection) => intersection.members().any(|member| needs_input(member, mode, seen)),
        _ => false,
    }
}

#[derive(Default)]
struct Shape<'f> {
    description: &'f str,
    fields: BTreeMap<&'f str, (Field<'f>, bool)>,
    extra: Option<Type<'f>>,
}

impl<'f> Shape<'f> {
    fn collect(&mut self, ty: Type<'f>, seen: &mut Vec<Model<'f>>) -> bool {
        match ty {
            Type::Object(object) => {
                for field in object.fields() {
                    let (_, required) = self.fields.entry(field.wire_name()).or_insert((field, false));
                    *required |= field.is_required();
                }
                self.extra = self.extra.or(object.extra());
                true
            }
            Type::Model(model) if !seen.contains(&model) => {
                seen.push(model);
                let result = self.collect(model.ty(), seen);
                seen.pop();
                result
            }
            Type::Intersection(intersection) => intersection.members().all(|member| self.collect(member, seen)),
            _ => false,
        }
    }
}

fn enum_type(values: Enum<'_>) -> Option<String> {
    let names = values
        .values()
        .map(|value| match value {
            EnumValue::String(_) => "string",
            EnumValue::Number(n) if n.fract() == 0.0 && n >= i64::MIN as f64 && n < -(i64::MIN as f64) => "int",
            EnumValue::Number(_) => "float",
            EnumValue::Boolean(_) => "bool",
        })
        .collect::<BTreeSet<_>>();
    (names != BTreeSet::from(["bool"])).then(|| names.into_iter().collect::<Vec<_>>().join("|"))
}

fn enum_file(namespace: &str, class: &Class, values: Enum<'_>) -> PackageFile {
    let mut out = Source::new(namespace, class.clone());
    let ty = enum_type(values).unwrap();
    out.block(
        format_args!("final readonly class {} implements \\JsonSerializable", class.name),
        |out| {
            let mut names = Names::default();
            names.take("class".into());
            let constants = values
                .values()
                .map(|value| {
                    let (name, value) = match value {
                        EnumValue::String(value) => (Name::new(value).snake().to_ascii_uppercase(), literal(value)),
                        EnumValue::Number(n) if n == i64::MIN as f64 => {
                            ("NEGATIVE_9223372036854775808".into(), "\\PHP_INT_MIN".into())
                        }
                        EnumValue::Number(n) => {
                            let value = if n.fract() == 0.0 && n.abs() < -(i64::MIN as f64) {
                                format!("{n:.0}")
                            } else {
                                format!("{n:?}")
                            };
                            let sign = if n.is_sign_negative() { "NEGATIVE_" } else { "VALUE_" };
                            (
                                format!("{sign}{}", Name::new(&value).snake().to_ascii_uppercase()),
                                value,
                            )
                        }
                        EnumValue::Boolean(b) => (b.to_string().to_ascii_uppercase(), b.to_string()),
                    };
                    let name = if name.is_empty() {
                        "VALUE".into()
                    } else if name.starts_with(|c: char| c.is_ascii_digit()) {
                        format!("VALUE_{name}")
                    } else {
                        name
                    };
                    (name, value)
                })
                .collect::<BTreeSet<_>>();
            for (name, value) in constants {
                let name = names.take(name);
                out.line(format_args!("public const {name} = {value};"));
            }
            out.blank();
            out.block(
                format_args!("private function __construct(private {ty} $value)"),
                |_| {},
            );
            out.blank();
            out.block(format_args!("public static function from({ty} $value): self"), |out| {
                out.line("return new self($value);");
            });
            out.blank();
            out.block(format_args!("public function value(): {ty}"), |out| {
                out.line("return $this->value;");
            });
            out.blank();
            out.block(format_args!("public function jsonSerialize(): {ty}"), |out| {
                out.line("return $this->value;");
            });
        },
    );
    out.finish()
}

#[derive(Clone, Copy)]
pub(super) enum DefaultValue {
    Null,
    Omitted,
}

pub(super) struct Property<'f> {
    pub name: String,
    pub wire: &'f str,
    description: &'f str,
    pub kind: Kind,
    pub default: Option<DefaultValue>,
    pub read_only: bool,
}

impl<'f> Property<'f> {
    pub fn new(name: String, wire: &'f str, description: &'f str, kind: Kind, required: bool, read_only: bool) -> Self {
        let default = (!required).then(|| {
            if kind.accepts_null() {
                DefaultValue::Omitted
            } else {
                DefaultValue::Null
            }
        });
        Self {
            name,
            wire,
            description,
            kind,
            default,
            read_only,
        }
    }

    pub fn condition(&self, out: &mut Source<'_>, value: &str) -> Option<String> {
        match self.default {
            Some(DefaultValue::Null) => Some(format!("{value} !== null")),
            Some(DefaultValue::Omitted) => Some(format!("{value} !== {}::Value", out.ident(&omitted()))),
            None => None,
        }
    }
}

struct Extra {
    name: String,
    kind: Kind,
}

pub(super) fn request_file(
    namespace: &str,
    class: &Class,
    description: &str,
    properties: &[Property<'_>],
) -> PackageFile {
    dto_file(namespace, class, description, properties, None, false)
}

fn dto_file(
    namespace: &str,
    class: &Class,
    description: &str,
    properties: &[Property<'_>],
    extra: Option<&Extra>,
    model: bool,
) -> PackageFile {
    let mut props: Vec<_> = properties.iter().collect();
    props.sort_by(|a, b| (a.default.is_some(), &a.name).cmp(&(b.default.is_some(), &b.name)));
    let mut out = Source::new(namespace, class.clone());
    let interface = if model { " implements \\JsonSerializable" } else { "" };
    out.doc(description, &[]);
    out.block(format_args!("final readonly class {}{interface}", class.name), |out| {
        constructor(out, &props, extra);
        if model {
            out.blank();
            hydration(out, &props, extra);
            out.blank();
            serialization(out, &props, extra);
        }
    });
    out.finish()
}

fn constructor(out: &mut Source<'_>, props: &[&Property<'_>], extra: Option<&Extra>) {
    let mut tags = Vec::new();
    for prop in props {
        let hint = prop.kind.hint(out, false, prop.default);
        let doc = prop.kind.hint(out, true, prop.default);
        let description = prop
            .description
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace("*/", "* /");
        if doc != hint || !description.is_empty() {
            tags.push(
                format!("@param {doc} ${} {description}", prop.name)
                    .trim_end()
                    .to_owned(),
            );
        }
    }
    if let Some(extra) = extra {
        let hint = extra.kind.hint(out, true, None);
        tags.push(format!("@param array<string, {hint}> ${}", extra.name));
    }
    out.doc("", &tags);
    if props.is_empty() && extra.is_none() {
        out.block("public function __construct()", |_| {});
        return;
    }
    out.line("public function __construct(");
    out.indent(|out| {
        for prop in props {
            let hint = prop.kind.hint(out, false, prop.default);
            let default = default_value(out, prop.default);
            let default = default.as_ref().map_or(String::new(), |value| format!(" = {value}"));
            out.line(format_args!("public {hint} ${}{default},", prop.name));
        }
        if let Some(extra) = extra {
            out.line(format_args!("public array ${} = [],", extra.name));
        }
    });
    out.line(") {");
    out.line("}");
}

fn default_value(out: &mut Source<'_>, default: Option<DefaultValue>) -> Option<String> {
    match default {
        Some(DefaultValue::Null) => Some("null".into()),
        Some(DefaultValue::Omitted) => Some(format!("{}::Value", out.ident(&omitted()))),
        None => None,
    }
}

fn hydration(out: &mut Source<'_>, props: &[&Property<'_>], extra: Option<&Extra>) {
    out.block("public static function fromArray(array $data): self", |out| {
        if props.is_empty() && extra.is_none() {
            out.line("return new self();");
            return;
        }
        let codec = out.ident(&codec());
        out.line("return new self(");
        out.indent(|out| {
            for prop in props {
                let key = literal(prop.wire);
                let descriptor = prop.kind.descriptor(out);
                let name = &prop.name;
                if let Some(default) = default_value(out, prop.default) {
                    out.line(format_args!("{name}: array_key_exists({key}, $data)"));
                    out.indent(|out| {
                        out.line(format_args!("? {codec}::decode($data[{key}], {descriptor})"));
                        out.line(format_args!(": {default},"));
                    });
                } else {
                    out.call(
                        &format!("{name}: {codec}::decode"),
                        &[&format!("{codec}::required($data, {key})"), &descriptor],
                        ",",
                    );
                }
            }
            if let Some(extra) = extra {
                let keys = known_keys(props);
                let descriptor = extra.kind.descriptor(out);
                out.line(format_args!("{}: {codec}::decode(", extra.name));
                out.indent(|out| {
                    out.line(format_args!("(object) array_diff_key($data, {keys}),"));
                    out.line(format_args!("['map', {descriptor}],"));
                });
                out.line("),");
            }
        });
        out.line(");");
    });
}

fn known_keys(props: &[&Property<'_>]) -> String {
    let keys = props
        .iter()
        .map(|prop| format!("{} => true", literal(prop.wire)))
        .collect::<Vec<_>>();
    format!("[{}]", keys.join(", "))
}

fn serialization(out: &mut Source<'_>, props: &[&Property<'_>], extra: Option<&Extra>) {
    out.block("public function toArray(bool $forRequest = false): array", |out| {
        out.line("$data = [];");
        for prop in props {
            let codec = out.ident(&codec());
            let key = literal(prop.wire);
            let value = format!("$this->{}", prop.name);
            let descriptor = prop.kind.descriptor(out);
            let mut guards = Vec::new();
            if prop.read_only {
                guards.push("!$forRequest".into());
            }
            guards.extend(prop.condition(out, &value));
            let assignment = |out: &mut Source<'_>| {
                out.call(
                    &format!("$data[{key}] = {codec}::encode"),
                    &[&value, &descriptor, "$forRequest"],
                    ";",
                );
            };
            if guards.is_empty() {
                assignment(out);
            } else {
                out.line(format_args!("if ({}) {{", guards.join(" && ")));
                out.indent(assignment);
                out.line("}");
            }
        }
        if let Some(extra) = extra {
            let codec = out.ident(&codec());
            let descriptor = extra.kind.descriptor(out);
            let keys = known_keys(props);
            out.line(format_args!(
                "foreach (array_diff_key($this->{}, {keys}) as $key => $value) {{",
                extra.name
            ));
            out.indent(|out| {
                out.line(format_args!(
                    "$data[$key] = {codec}::encode($value, {descriptor}, $forRequest);"
                ))
            });
            out.line("}");
        }
        out.blank();
        out.line("return $data;");
    });
    out.blank();
    out.block("public function jsonSerialize(): object", |out| {
        out.line("return (object) $this->toArray();");
    });
}
