use crate::{Enum, EnumValue, Name};

use super::record_names;
use crate::csharp::Sdk;
use crate::csharp::file::{Source, literal};
use crate::csharp::names::identifier;

impl Sdk<'_, '_> {
    pub(super) fn enum_model(&mut self, name: &str, values: Enum<'_>, description: &str) {
        let values: Vec<_> = values.values().collect();
        let kind = EnumKind::of(&values);
        let mut imports = vec!["System", "System.Text.Json", "System.Text.Json.Serialization"];
        if matches!(kind, EnumKind::Number) {
            imports.push("System.Globalization");
        }
        let mut f = self.source(&imports);
        let mut names = record_names(name);
        for reserved in ["Value", "ValueKind", "FromNumber"] {
            names.take(reserved);
        }
        f.doc(description);
        f.line(format_args!("[JsonConverter(typeof({name}.Converter))]"));
        f.block(format_args!("public readonly record struct {name}"), |f| {
            kind.members(f, name);
            for &value in &values {
                let label = enum_label(value);
                let member = names.take(&label);
                let create = kind.create(name, value);
                f.line(format_args!("public static readonly {name} {member} = {create};"));
            }
            f.blank();
            kind.converter(f, name);
        });
        self.add("Models", name, f);
    }
}

fn enum_label(value: EnumValue<'_>) -> String {
    match value {
        EnumValue::String(value) => identifier(&Name::new(value)),
        EnumValue::Number(value) => {
            let prefix = if value < 0.0 { "Negative" } else { "Value" };
            format!(
                "{prefix}{}",
                identifier(&Name::new(&value.abs().to_string())).trim_start_matches('_')
            )
        }
        EnumValue::Boolean(value) => if value { "True" } else { "False" }.into(),
    }
}

enum EnumKind {
    String,
    Number,
    Boolean,
    Mixed,
}

impl EnumKind {
    fn of(values: &[EnumValue<'_>]) -> Self {
        if values.iter().all(|v| matches!(v, EnumValue::String(_))) {
            Self::String
        } else if values.iter().all(|v| matches!(v, EnumValue::Number(_))) {
            Self::Number
        } else if values.iter().all(|v| matches!(v, EnumValue::Boolean(_))) {
            Self::Boolean
        } else {
            Self::Mixed
        }
    }

    fn members(&self, f: &mut Source, name: &str) {
        match self {
            Self::String => {
                f.line("private readonly string? _value;");
                f.line("public string Value => _value ?? string.Empty;");
                f.line(format_args!(
                    "public {name}(string value) => _value = value ?? throw new ArgumentNullException(nameof(value));"
                ));
            }
            Self::Boolean => {
                f.line("public bool Value { get; }");
                f.line(format_args!("public {name}(bool value) => Value = value;"));
            }
            Self::Number => {
                f.line("private readonly string? _value;");
                f.line("public string Value => _value ?? \"0\";");
                f.line(format_args!("private {name}(string value) => _value = value;"));
                f.line(format_args!(
                    "public {name}(long value) : this(value.ToString(CultureInfo.InvariantCulture)) {{ }}"
                ));
                f.line(format_args!(
                    "public {name}(ulong value) : this(value.ToString(CultureInfo.InvariantCulture)) {{ }}"
                ));
            }
            Self::Mixed => {
                f.line("private readonly string? _value;");
                f.line("private readonly JsonValueKind _kind;");
                f.line("public string Value => _value ?? string.Empty;");
                f.line("public JsonValueKind ValueKind => _kind == JsonValueKind.Undefined ? JsonValueKind.String : _kind;");
                f.block(format_args!("private {name}(string value, JsonValueKind kind)"), |f| {
                    f.line("_value = value;");
                    f.line("_kind = kind;");
                });
                f.line(format_args!(
                    "public {name}(string value) : this(value ?? throw new ArgumentNullException(nameof(value)), JsonValueKind.String) {{ }}"
                ));
                f.line(format_args!("public {name}(bool value) : this(value ? \"true\" : \"false\", value ? JsonValueKind.True : JsonValueKind.False) {{ }}"));
            }
        }
        if matches!(self, Self::Number | Self::Mixed) {
            f.blank();
            f.doc("Creates a value from the text of a JSON number.");
            f.block(format_args!("public static {name} FromNumber(string value)"), |f| {
                f.line("using var json = JsonDocument.Parse(value);");
                f.line("if (json.RootElement.ValueKind != JsonValueKind.Number)");
                f.line("    throw new ArgumentException(\"Expected a JSON number.\", nameof(value));");
                let argument = if matches!(self, Self::Mixed) {
                    ", JsonValueKind.Number"
                } else {
                    ""
                };
                f.line(format_args!(
                    "return new {name}(json.RootElement.GetRawText(){argument});"
                ));
            });
        }
        f.blank();
        let text = if matches!(self, Self::Boolean) {
            "Value ? \"true\" : \"false\""
        } else {
            "Value"
        };
        f.line(format_args!("public override string ToString() => {text};"));
        f.blank();
    }

    fn create(&self, name: &str, value: EnumValue<'_>) -> String {
        match value {
            EnumValue::String(value) => format!("new({})", literal(value)),
            EnumValue::Boolean(value) => format!("new({value})"),
            EnumValue::Number(value) => format!("{name}.FromNumber({})", literal(&value.to_string())),
        }
    }

    fn converter(&self, f: &mut Source, name: &str) {
        f.block(format_args!("internal sealed class Converter : JsonConverter<{name}>"), |f| {
            let signature = format!("public override {name} Read(ref Utf8JsonReader reader, Type typeToConvert, JsonSerializerOptions options)");
            match self {
                Self::String => {
                    f.line(format_args!("{signature} =>"));
                    f.line("    reader.TokenType == JsonTokenType.String ? new(reader.GetString()!) : throw new JsonException(\"Expected a string.\");");
                }
                Self::Boolean => {
                    f.line(format_args!("{signature} =>"));
                    f.line("    reader.TokenType is JsonTokenType.False or JsonTokenType.True ? new(reader.GetBoolean()) : throw new JsonException(\"Expected a boolean.\");");
                }
                Self::Number | Self::Mixed => f.block(signature, |f| {
                    if matches!(self, Self::Mixed) {
                        f.line("if (reader.TokenType == JsonTokenType.String) return new(reader.GetString()!);");
                        f.line("if (reader.TokenType is JsonTokenType.False or JsonTokenType.True) return new(reader.GetBoolean());");
                    }
                    f.line("if (reader.TokenType != JsonTokenType.Number) throw new JsonException(\"Expected an enum value.\");");
                    f.line("using var json = JsonDocument.ParseValue(ref reader);");
                    let argument = if matches!(self, Self::Mixed) { ", JsonValueKind.Number" } else { "" };
                    f.line(format_args!("return new(json.RootElement.GetRawText(){argument});"));
                }),
            }
            f.blank();
            let signature = format!("public override void Write(Utf8JsonWriter writer, {name} value, JsonSerializerOptions options)");
            let write = match self {
                Self::String => "writer.WriteStringValue(value.Value);",
                Self::Boolean => "writer.WriteBooleanValue(value.Value);",
                Self::Number => "writer.WriteRawValue(value.Value);",
                Self::Mixed => {
                    f.block(signature, |f| {
                        f.line("if (value.ValueKind == JsonValueKind.String) writer.WriteStringValue(value.Value);");
                        f.line("else writer.WriteRawValue(value.Value);");
                    });
                    return;
                }
            };
            f.line(format_args!("{signature} =>"));
            f.line(format_args!("    {write}"));
        });
    }
}
