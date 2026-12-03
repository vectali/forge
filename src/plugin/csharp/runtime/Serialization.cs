using global::System;
using global::System.Collections.Generic;
using global::System.Text.Json;
using global::System.Text.Json.Serialization.Metadata;

namespace ForgeSdk;

[AttributeUsage(AttributeTargets.Property)]
internal sealed class ResponseOnlyAttribute : Attribute;

internal static class Serialization
{
    internal static readonly JsonSerializerOptions Response = new();
    internal static readonly JsonSerializerOptions Request = new()
    {
        TypeInfoResolver = new DefaultJsonTypeInfoResolver
        {
            Modifiers =
            {
                static type =>
                {
                    foreach (var property in type.Properties)
                    {
                        if (property.AttributeProvider?.IsDefined(typeof(ResponseOnlyAttribute), inherit: false) == true)
                            property.ShouldSerialize = static (_, _) => false;
                    }
                },
            },
        },
    };

    internal static bool TryRead<T>(JsonElement element, JsonSerializerOptions options, out T? value)
    {
        try
        {
            value = element.Deserialize<T>(options);
            return value is not null;
        }
        catch (JsonException)
        {
            value = default;
            return false;
        }
    }

    internal static Dictionary<string, T> ReadExtra<T>(Dictionary<string, JsonElement> source)
    {
        var result = new Dictionary<string, T>(source.Count, StringComparer.Ordinal);
        foreach (var (key, value) in source)
            result.Add(key, value.Deserialize<T>(Response)!);
        return result;
    }

    internal static Dictionary<string, JsonElement> WriteExtra<T>(IReadOnlyDictionary<string, T> source)
    {
        var result = new Dictionary<string, JsonElement>(source.Count, StringComparer.Ordinal);
        foreach (var (key, value) in source)
            result.Add(key, JsonSerializer.SerializeToElement(value, Request));
        return result;
    }
}
