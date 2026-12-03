using global::System;
using global::System.Collections.Generic;
using global::System.Net.Http;

namespace ForgeSdk;

public sealed class ClientOptions
{
    /// <summary>The absolute HTTP or HTTPS base URL for API requests.</summary>
    public string? BaseUrl { get; init; } = /* base URL */ null;

    /// <summary>The time allowed for a request, including reading its response.</summary>
    public TimeSpan Timeout { get; init; } = TimeSpan.FromSeconds(100);

    /// <summary>A caller-owned HTTP client whose handler must have redirects disabled.</summary>
    public HttpClient? HttpClient { get; init; }

    public string? BearerToken { get; init; }
    public IReadOnlyList<ApiKey> Credentials { get; init; } = Array.Empty<ApiKey>();
    public IReadOnlyDictionary<string, string>? DefaultHeaders { get; init; }

    /// <summary>Follow same-origin redirects for GET and HEAD requests without a body.</summary>
    public bool AllowAutoRedirect { get; init; }
}

public enum ApiKeyLocation
{
    Header,
    Query,
}

public sealed class ApiKey(string name, string value, ApiKeyLocation location = ApiKeyLocation.Header)
{
    public string Name { get; } = name;
    public string Value { get; } = value;
    public ApiKeyLocation Location { get; } = location;
}
