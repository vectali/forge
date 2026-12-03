using global::System;
using global::System.Collections.Generic;

namespace ForgeSdk;

public class ApiException : Exception
{
    internal ApiException(Payload response)
        : base(FormattableString.Invariant($"The API returned HTTP {response.StatusCode}."))
    {
        StatusCode = response.StatusCode;
        Body = response.Body;
        Headers = response.Headers;
    }

    public int StatusCode { get; }
    public byte[] Body { get; }
    public IReadOnlyDictionary<string, IReadOnlyList<string>> Headers { get; }
}

public sealed class ApiException<T> : ApiException
{
    internal ApiException(Payload response) : base(response) => Details = response.TryReadJson<T>();

    public Optional<T> Details { get; }
}

public class RateLimitException : ApiException
{
    internal RateLimitException(Payload response) : base(response) { }
}

public sealed class RateLimitException<T> : RateLimitException
{
    internal RateLimitException(Payload response) : base(response) => Details = response.TryReadJson<T>();

    public Optional<T> Details { get; }
}
