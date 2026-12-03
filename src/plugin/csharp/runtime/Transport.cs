using global::System;
using global::System.Collections.Generic;
using global::System.Collections.ObjectModel;
using global::System.Linq;
using global::System.Net;
using global::System.Net.Http;
using global::System.Text.Json;
using global::System.Threading;
using global::System.Threading.Tasks;

namespace ForgeSdk;

internal sealed class Transport : IDisposable
{
    private readonly HttpClient _http;
    private readonly bool _ownsHttp;
    private readonly Uri _baseUrl;
    private readonly TimeSpan _timeout;
    private readonly string? _bearer;
    private readonly ApiKey[] _credentials;
    private readonly KeyValuePair<string, string>[] _headers;
    private readonly bool _followRedirects;

    internal Transport(ClientOptions options)
    {
        if (!Uri.TryCreate(options.BaseUrl, UriKind.Absolute, out var url)
            || url.Scheme is not ("http" or "https")
            || url.UserInfo.Length != 0 || url.Query.Length != 0 || url.Fragment.Length != 0)
            throw new ArgumentException("BaseUrl must be an absolute HTTP or HTTPS URL without user info, a query, or a fragment.", nameof(options));
        if (options.Timeout != Timeout.InfiniteTimeSpan && (options.Timeout <= TimeSpan.Zero
            || options.Timeout.TotalMilliseconds > uint.MaxValue - 1))
            throw new ArgumentOutOfRangeException(nameof(options), "Timeout is outside the supported range.");

        _baseUrl = url;
        _timeout = options.Timeout;
        _bearer = options.BearerToken;
        _credentials = options.Credentials.ToArray();
        _headers = options.DefaultHeaders?.ToArray() ?? [];
        _followRedirects = options.AllowAutoRedirect;
        _ownsHttp = options.HttpClient is null;
        _http = options.HttpClient ?? new HttpClient(new HttpClientHandler
        {
            AllowAutoRedirect = false,
            UseCookies = false,
        })
        {
            Timeout = Timeout.InfiniteTimeSpan,
        };
    }

    internal HttpRequestMessage Request(string method, string path, List<string> query)
    {
        if (!path.StartsWith('/') || path.Contains('\\') || path.Contains('?') || path.Contains('#')
            || path.Split('/').Any(static part => Uri.UnescapeDataString(part)
                .Split('/', '\\').Any(static segment => segment is "." or "..")))
            throw new ArgumentException("The request path contains an invalid segment.", nameof(path));

        foreach (var key in _credentials)
        {
            if (key.Location == ApiKeyLocation.Query)
                Wire.Query(query, key.Name, key.Value, explode: false);
        }
        var suffix = query.Count == 0 ? "" : "?" + string.Join("&", query);
        var uri = new Uri(_baseUrl.AbsoluteUri.TrimEnd('/') + path + suffix);
        return new HttpRequestMessage(new HttpMethod(method), uri);
    }

    internal void ApplyHeaders(HttpRequestMessage request)
    {
        foreach (var (name, value) in _headers)
            Wire.SetHeader(request, name, value);
        if (_bearer is not null)
            Wire.SetHeader(request, "Authorization", "Bearer " + _bearer);
        foreach (var key in _credentials)
        {
            if (key.Location == ApiKeyLocation.Header)
                Wire.SetHeader(request, key.Name, key.Value);
        }
    }

    internal async Task<Payload> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
    {
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        deadline.CancelAfter(_timeout);

        HttpRequestMessage? redirect = null;
        try
        {
            for (var hop = 0; ; hop++)
            {
                var current = redirect ?? request;
                using var response = await _http.SendAsync(current, HttpCompletionOption.ResponseHeadersRead, deadline.Token)
                    .ConfigureAwait(false);
                var target = _followRedirects && hop < 10 ? RedirectTarget(current, response) : null;
                if (target is null)
                    return await Payload.ReadAsync(response, deadline.Token).ConfigureAwait(false);

                var next = new HttpRequestMessage(request.Method, target);
                foreach (var header in request.Headers)
                    next.Headers.TryAddWithoutValidation(header.Key, header.Value);
                redirect?.Dispose();
                redirect = next;
            }
        }
        finally
        {
            redirect?.Dispose();
        }
    }

    private static Uri? RedirectTarget(HttpRequestMessage request, HttpResponseMessage response)
    {
        if ((request.Method != HttpMethod.Get && request.Method != HttpMethod.Head) || request.Content is not null
            || response.StatusCode is not (HttpStatusCode.MovedPermanently or HttpStatusCode.Found
                or HttpStatusCode.SeeOther or HttpStatusCode.TemporaryRedirect or HttpStatusCode.PermanentRedirect)
            || response.Headers.Location is not Uri location)
            return null;

        var origin = request.RequestUri!;
        return Uri.TryCreate(origin, location, out var target) && target.UserInfo.Length == 0
            && origin.GetLeftPart(UriPartial.Authority).Equals(target.GetLeftPart(UriPartial.Authority), StringComparison.OrdinalIgnoreCase)
            ? target
            : null;
    }

    public void Dispose()
    {
        if (_ownsHttp)
            _http.Dispose();
    }
}

internal sealed record Payload(
    int StatusCode,
    byte[] Body,
    string? ContentType,
    string? MediaType,
    IReadOnlyDictionary<string, IReadOnlyList<string>> Headers)
{
    internal bool IsSuccess => StatusCode is >= 200 and <= 299;

    internal static async Task<Payload> ReadAsync(HttpResponseMessage response, CancellationToken cancellationToken)
    {
        var body = await response.Content.ReadAsByteArrayAsync(cancellationToken).ConfigureAwait(false);
        var headers = new Dictionary<string, IReadOnlyList<string>>(StringComparer.OrdinalIgnoreCase);
        foreach (var (name, values) in response.Headers.Concat(response.Content.Headers).Concat(response.TrailingHeaders))
        {
            headers[name] = Array.AsReadOnly(headers.TryGetValue(name, out var prior)
                ? prior.Concat(values).ToArray()
                : values.ToArray());
        }
        var contentType = response.Content.Headers.ContentType;
        return new Payload((int)response.StatusCode, body, contentType?.ToString(), contentType?.MediaType,
            new ReadOnlyDictionary<string, IReadOnlyList<string>>(headers));
    }

    internal bool IsMedia(string value) => MediaType is not null
        && (value == "*/*" || (value.EndsWith("/*", StringComparison.Ordinal)
            ? MediaType.StartsWith(value[..^1], StringComparison.OrdinalIgnoreCase)
            : MediaType.Equals(value, StringComparison.OrdinalIgnoreCase)));

    internal BinaryResponse Binary() => new(Body, StatusCode, ContentType, Headers);

    internal T ReadJson<T>() => JsonSerializer.Deserialize<T>(Body, Serialization.Response)!;

    internal Optional<T> TryReadJson<T>()
    {
        try
        {
            return new(ReadJson<T>());
        }
        catch (JsonException)
        {
            return default;
        }
    }

    internal ApiException Error() =>
        StatusCode == 429 ? new RateLimitException(this) : new ApiException(this);

    internal ApiException Error<T>() =>
        StatusCode == 429 ? new RateLimitException<T>(this) : new ApiException<T>(this);
}
