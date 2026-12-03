use std::collections::HashSet;

use crate::Name;

pub(super) struct Names(HashSet<String>);

impl Names {
    pub(super) fn new(reserved: &[&str]) -> Self {
        Self(reserved.iter().map(|s| s.to_lowercase()).collect())
    }

    pub(super) fn types() -> Self {
        Self::new(&[
            "Activator",
            "ApiException",
            "ApiKey",
            "ApiKeyLocation",
            "ArgumentException",
            "ArgumentNullException",
            "ArgumentOutOfRangeException",
            "Array",
            "Ascii",
            "Attribute",
            "AttributeTargets",
            "AttributeUsage",
            "AttributeUsageAttribute",
            "BinaryResponse",
            "ByteArrayContent",
            "CancellationToken",
            "CancellationTokenSource",
            "Client",
            "ClientOptions",
            "ContentDispositionHeaderValue",
            "Converter",
            "CultureInfo",
            "DateOnly",
            "DateTimeOffset",
            "DefaultJsonTypeInfoResolver",
            "Dictionary",
            "Encoding",
            "Equals",
            "Exception",
            "FileName",
            "FileUpload",
            "FormUrlEncodedContent",
            "FormattableString",
            "FromNumber",
            "GetHashCode",
            "Guid",
            "HttpClient",
            "HttpClientHandler",
            "HttpCompletionOption",
            "HttpContent",
            "HttpMethod",
            "HttpRequestMessage",
            "HttpResponseMessage",
            "HttpStatusCode",
            "IDisposable",
            "IReadOnlyDictionary",
            "IReadOnlyList",
            "InvalidOperationException",
            "JsonConverter",
            "JsonConverterAttribute",
            "JsonConverterFactory",
            "JsonDocument",
            "JsonElement",
            "JsonException",
            "JsonExtensionData",
            "JsonExtensionDataAttribute",
            "JsonIgnore",
            "JsonIgnoreAttribute",
            "JsonIgnoreCondition",
            "JsonInclude",
            "JsonIncludeAttribute",
            "JsonPropertyName",
            "JsonPropertyNameAttribute",
            "JsonSerializer",
            "JsonSerializerOptions",
            "JsonTokenType",
            "JsonValueKind",
            "KeyValuePair",
            "MediaTypeHeaderValue",
            "MultipartFormDataContent",
            "Optional",
            "OptionalConverterFactory",
            "Payload",
            "RateLimitException",
            "ReadOnlyDictionary",
            "ResponseOnly",
            "ResponseOnlyAttribute",
            "Serialization",
            "Stream",
            "StringComparer",
            "StringComparison",
            "Task",
            "TimeSpan",
            "Timeout",
            "ToString",
            "Transport",
            "TransportContext",
            "Type",
            "Unknown",
            "Uri",
            "UriKind",
            "UriPartial",
            "Utf8JsonReader",
            "Utf8JsonWriter",
            "Value",
            "ValueKind",
            "Wire",
        ])
    }

    pub(super) fn take(&mut self, preferred: &str) -> String {
        if !reserved_path(preferred) && self.0.insert(preferred.to_lowercase()) {
            return preferred.to_owned();
        }
        for n in 2.. {
            let name = format!("{preferred}{n}");
            if self.0.insert(name.to_lowercase()) {
                return name;
            }
        }
        unreachable!()
    }
}

pub(super) fn identifier(name: &Name) -> String {
    let mut text = String::new();
    for ch in name.pascal().chars() {
        if ch.is_ascii_alphanumeric() {
            text.push(ch);
        } else {
            use std::fmt::Write;
            write!(text, "_{:X}", u32::from(ch)).unwrap();
        }
    }
    if text.is_empty() {
        text.push_str("Value");
    } else if text.starts_with(|c: char| c.is_ascii_digit()) {
        text.insert(0, '_');
    }
    text
}

pub(super) fn valid_namespace(namespace: &str) -> bool {
    namespace.split('.').all(|part| {
        let mut chars = part.chars();
        chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !KEYWORDS.split_whitespace().any(|keyword| part == keyword)
    })
}

pub(super) fn valid_package(package: &str) -> bool {
    !package.is_empty()
        && package.len() <= 100
        && package.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && package.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && package
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && !reserved_path(package.split('.').next().unwrap_or_default())
}

fn reserved_path(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    matches!(name.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || matches!(
            name.as_bytes(),
            [b'C', b'O', b'M', b'0'..=b'9'] | [b'L', b'P', b'T', b'0'..=b'9']
        )
}

const KEYWORDS: &str = "
    abstract as base bool break byte case catch char checked class const continue decimal default
    delegate do double else enum event explicit extern false finally fixed float for foreach goto if
    implicit in int interface internal is lock long namespace new null object operator out override
    params private protected public readonly ref return sbyte sealed short sizeof stackalloc static
    string struct switch this throw true try typeof uint ulong unchecked unsafe ushort using virtual
    void volatile while
";
