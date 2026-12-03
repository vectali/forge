using global::System.Collections.Generic;

namespace ForgeSdk;

public sealed record BinaryResponse(
    byte[] Data,
    int StatusCode,
    string? ContentType,
    IReadOnlyDictionary<string, IReadOnlyList<string>> Headers);
