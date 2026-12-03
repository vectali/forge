using global::System;
using global::System.Collections.Generic;
using global::System.Linq;
using global::System.Net.Http;
using global::System.Net.Http.Headers;
using global::System.Text;
using global::System.Text.Json;

namespace ForgeSdk;

internal static class Wire
{
    internal static string Path<T>(T value)
    {
        ArgumentNullException.ThrowIfNull(value);
        return Simple(JsonSerializer.SerializeToElement(value, Serialization.Request), Uri.EscapeDataString);
    }

    internal static void Query<T>(List<string> query, string name, T value, bool explode)
    {
        var json = JsonSerializer.SerializeToElement(value, Serialization.Request);
        var key = Uri.EscapeDataString(name);
        if (explode && json.ValueKind == JsonValueKind.Array)
        {
            foreach (var item in json.EnumerateArray())
                query.Add($"{key}={Uri.EscapeDataString(Text(item))}");
        }
        else if (explode && json.ValueKind == JsonValueKind.Object)
        {
            foreach (var field in json.EnumerateObject())
                query.Add($"{Uri.EscapeDataString(field.Name)}={Uri.EscapeDataString(Text(field.Value))}");
        }
        else
        {
            query.Add($"{key}={Simple(json, Uri.EscapeDataString)}");
        }
    }

    internal static void Header<T>(HttpRequestMessage request, string name, T value) =>
        SetHeader(request, name, Simple(JsonSerializer.SerializeToElement(value, Serialization.Request), static s => s));

    internal static void SetHeader(HttpRequestMessage request, string name, string value)
    {
        CheckHeaderValue(value);
        if (name.Equals("Host", StringComparison.OrdinalIgnoreCase))
            throw new ArgumentException("Set the request host with BaseUrl.", nameof(name));
        // A per-request header replaces a client default or credential header.
        if (request.Headers.TryGetValues(name, out _))
            request.Headers.Remove(name);
        if (request.Headers.TryAddWithoutValidation(name, value))
            return;

        if (request.Content is null)
            throw new ArgumentException($"HTTP header {name} requires request content.", nameof(name));
        if (request.Content.Headers.TryGetValues(name, out _))
            request.Content.Headers.Remove(name);
        if (!request.Content.Headers.TryAddWithoutValidation(name, value))
            throw new ArgumentException($"Unsupported HTTP header {name}.", nameof(name));
    }

    internal static void CheckHeaderValue(string value)
    {
        ArgumentNullException.ThrowIfNull(value);
        if (value.Any(static ch => char.IsControl(ch)))
            throw new ArgumentException("HTTP header values must not contain control characters.", nameof(value));
    }

    internal static HttpContent Json<T>(T value, string mediaType) =>
        Bytes(JsonSerializer.SerializeToUtf8Bytes(value, Serialization.Request), mediaType);

    internal static HttpContent TextBody(string value, string mediaType) => Bytes(Encoding.UTF8.GetBytes(value), mediaType);

    internal static HttpContent Bytes(byte[] value, string mediaType)
    {
        var type = MediaTypeHeaderValue.Parse(mediaType);
        return new ByteArrayContent(value) { Headers = { ContentType = type } };
    }

    internal static HttpContent Form<T>(T value)
    {
        var json = JsonSerializer.SerializeToElement(value, Serialization.Request);
        return new FormUrlEncodedContent(json.EnumerateObject().SelectMany(static property => property.Value.ValueKind == JsonValueKind.Array
            ? property.Value.EnumerateArray().Select(item => KeyValuePair.Create(property.Name, Text(item)))
            : new[] { KeyValuePair.Create(property.Name, Text(property.Value)) }));
    }

    internal static void AddPart<T>(MultipartFormDataContent multipart, string name, T value)
    {
        CheckHeaderValue(name);
        HttpContent part;
        var disposition = new ContentDispositionHeaderValue("form-data") { Name = Quote(name) };
        if (value is FileUpload file)
        {
            disposition.FileName = Quote(string.Concat(file.FileName.Select(static ch => ch <= 127 ? ch : '_')));
            disposition.FileNameStar = file.FileName;
            part = file.Open();
        }
        else
        {
            var json = JsonSerializer.SerializeToElement(value, Serialization.Request);
            part = json.ValueKind is JsonValueKind.Object or JsonValueKind.Array
                ? Json(json, "application/json")
                : TextBody(Text(json), "text/plain; charset=utf-8");
        }
        part.Headers.ContentDisposition = disposition;
        try
        {
            multipart.Add(part);
        }
        catch
        {
            part.Dispose();
            throw;
        }
    }

    private static string Quote(string value) =>
        "\"" + value.Replace("\\", "\\\\", StringComparison.Ordinal).Replace("\"", "\\\"", StringComparison.Ordinal) + "\"";

    private static string Simple(JsonElement json, Func<string, string> encode) => json.ValueKind switch
    {
        JsonValueKind.Array => string.Join(",", json.EnumerateArray().Select(item => encode(Text(item)))),
        JsonValueKind.Object => string.Join(",", json.EnumerateObject().SelectMany(field =>
            new[] { encode(field.Name), encode(Text(field.Value)) })),
        _ => encode(Text(json)),
    };

    private static string Text(JsonElement json) =>
        json.ValueKind == JsonValueKind.String ? json.GetString()! : json.GetRawText();
}
