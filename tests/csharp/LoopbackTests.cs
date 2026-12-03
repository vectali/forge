using System.Net;
using System.Text;
using System.Text.Json;
using Example.Api;
using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Hosting;
using Microsoft.AspNetCore.Http;
using Microsoft.AspNetCore.Http.Features;
using Microsoft.Extensions.Logging;
using Xunit;

namespace Forge.CSharp.Tests;

public sealed class LoopbackTests
{
    private const string ArtifactJson = """
        {
          "id": "a1",
          "phase": "future",
          "revision": 18446744073709551616,
          "comment": null,
          "server_id": "returned",
          "size": 9007199254740993,
          "created_at": "2024-03-01T10:00:00Z",
          "date": "2024-03-01",
          "digest": "aGVsbG8=",
          "choice": true,
          "tree": [[], [[]]],
          "typed_extra": {"name": "counts", "other": 37},
          "future_field": {"enabled": true}
        }
        """;
    private static readonly byte[] Bytes = [0x00, 0xFF, 0xFE, 0x80, 0x0A];

    [Fact]
    public async Task JsonRoundTripsWireNamesAndSkipsUnknownFields()
    {
        await using var server = await StartAsync(async http =>
        {
            Assert.Equal("Bearer example-token", http.Request.Headers.Authorization);
            Assert.Equal("client", http.Request.Headers["X-Default"]);
            if (http.Request.Method == "POST")
            {
                Assert.Equal("/v1/artifacts", http.Request.Path);
                using var body = await JsonDocument.ParseAsync(http.Request.Body);
                var model = body.RootElement;
                Assert.Equal("a1", model.GetProperty("id").GetString());
                Assert.Equal("future", model.GetProperty("phase").GetString());
                Assert.Equal("18446744073709551616", model.GetProperty("revision").GetRawText());
                Assert.Equal(JsonValueKind.Null, model.GetProperty("comment").ValueKind);
                Assert.Equal(JsonValueKind.Null, model.GetProperty("display_name").ValueKind);
                Assert.True(model.GetProperty("choice").GetBoolean());
                Assert.Equal("[[],[[]]]", model.GetProperty("tree").GetRawText());
                Assert.Equal(37, model.GetProperty("typed_extra").GetProperty("other").GetInt64());
                Assert.False(model.TryGetProperty("server_id", out _));
                Assert.False(model.TryGetProperty("future_field", out _));
                http.Response.StatusCode = 201;
            }
            else
            {
                var raw = http.Features.Get<IHttpRequestFeature>()!.RawTarget;
                Assert.Equal("/v1/artifacts/a%2Fb%3F%23%25?fields=a%2Cb,c&tag%5B%5D=one&tag%5B%5D=two%26three", raw);
            }
            await JsonAsync(http, ArtifactJson);
        });

        using var client = CreateClient(server);
        var artifact = await client.Artifacts.GetAsync(new ArtifactsGetRequest
        {
            ArtifactId = "a/b?#%",
            Fields = ["a,b", "c"],
            Tag = ["one", "two&three"],
        });
        Assert.Equal("future", artifact.Phase.Value);
        Assert.Equal(Phase.Ready, JsonSerializer.Deserialize<Phase>("\"ready\""));
        Assert.Equal("18446744073709551616", artifact.Revision.Value);
        Assert.Equal(9_007_199_254_740_993L, artifact.Size);
        Assert.Equal(DateOnly.Parse("2024-03-01"), artifact.Date);
        Assert.Equal(DateTimeOffset.Parse("2024-03-01T10:00:00Z"), artifact.CreatedAt);
        Assert.Equal("hello"u8.ToArray(), artifact.Digest);
        Assert.IsType<ArtifactChoice.AsBoolean>(artifact.Choice);
        Assert.Equal("returned", artifact.ServerId);
        Assert.Empty(Assert.Single(artifact.Tree!.Value[1].Value).Value);
        Assert.Equal(37L, artifact.TypedExtra!.AdditionalProperties["other"]);
        Assert.Null(artifact.Comment);
        Assert.False(artifact.DisplayName.HasValue);

        var created = await client.Artifacts.CreateAsync(new ArtifactsCreateRequest
        {
            Body = artifact with { DisplayName = new Optional<string?>(null) },
        });
        Assert.Equal("a1", created.Id);
    }

    [Fact]
    public async Task MultipartPreservesFileBytesAndCallerOwnsTheStream()
    {
        await using var server = await StartAsync(async http =>
        {
            Assert.Equal("/v1/uploads", http.Request.Path);
            Assert.Equal("POST", http.Request.Method);
            Assert.Equal("header-secret", http.Request.Headers["X-Api-Key"]);
            Assert.Equal("query /+&", http.Request.Query["api_key"]);
            Assert.Equal("request", http.Request.Headers["Idempotency-Key"]);
            var form = await http.Request.ReadFormAsync();
            Assert.Equal("plain text", form["label"]);
            var upload = Assert.IsAssignableFrom<IFormFile>(form.Files.GetFile("file"));
            Assert.Contains("photo", upload.FileName, StringComparison.Ordinal);
            Assert.Equal("application/octet-stream", upload.ContentType);
            await using var received = new MemoryStream();
            await upload.CopyToAsync(received);
            Assert.Equal(Bytes, received.ToArray());
            Assert.Equal("copy.bin", Assert.Single(form.Files.GetFiles("copies")).FileName);
            http.Response.StatusCode = 201;
            await JsonAsync(http, ArtifactJson);
        });
        using var client = new Client(new ClientOptions
        {
            BaseUrl = Address(server),
            Credentials = [new("X-Api-Key", "header-secret"), new("api_key", "query /+&", ApiKeyLocation.Query)],
            DefaultHeaders = new Dictionary<string, string> { ["idempotency-key"] = "default" },
        });
        using var stream = new MemoryStream(Bytes);
        var request = new ArtifactsFilesUploadRequest
        {
            IdempotencyKey = "request",
            Body = new ArtifactsFilesUploadRequestBody
            {
                File = new FileUpload(stream, "photo.png"),
                Copies = [new FileUpload(Bytes, "copy.bin")],
                Label = "plain text",
            },
        };
        var artifact = await client.Artifacts.Files.UploadAsync(request);
        Assert.Equal("a1", artifact.Id);
        Assert.True(stream.CanRead);
        Assert.Throws<ArgumentException>(() => new FileUpload(Bytes, "file\r\nX-Injected: value"));
        Assert.Throws<ArgumentException>(() => new FileUpload(Bytes, "file", "application/pdf\nX-Injected: value"));
        await Assert.ThrowsAsync<ArgumentException>(() => client.Artifacts.Files.UploadAsync(
            new ArtifactsFilesUploadRequest { Body = request.Body, IdempotencyKey = "x\r\nX-Injected: value" }));
    }

    [Theory]
    [InlineData("image/svg+xml")]
    [InlineData("application/pdf")]
    [InlineData("application/postscript")]
    [InlineData("image/vnd.dxf")]
    [InlineData("application/octet-stream")]
    public async Task DownloadsPreserveBytesAndHeaders(string contentType)
    {
        await using var server = await StartAsync(async http =>
        {
            Assert.Equal("/v1/downloads/file", http.Request.Path);
            Assert.Contains(contentType, http.Request.Headers.Accept.ToString(), StringComparison.Ordinal);
            http.Response.ContentType = contentType;
            http.Response.Headers["X-Checksum"] = "checksum";
            await http.Response.Body.WriteAsync(Bytes);
        });
        using var client = CreateClient(server);
        var binary = await client.Artifacts.Files.DownloadAsync(new ArtifactsFilesDownloadRequest { Name = "file" });
        Assert.Equal(Bytes, binary.Data);
        Assert.Equal(200, binary.StatusCode);
        Assert.Equal(contentType, binary.ContentType);
        Assert.Equal("checksum", Assert.Single(binary.Headers["x-checksum"]));
    }

    [Fact]
    public async Task ErrorsRetainStatusBytesHeadersAndTypedDetails()
    {
        await using var server = await StartAsync(async http =>
        {
            http.Response.StatusCode = http.Request.Path.Value!.Split('/').Last() switch
            {
                "rate" or "broken" => 429,
                "missing" => 404,
                _ => 500,
            };
            http.Response.Headers.RetryAfter = "7";
            if (http.Request.Path.Value.EndsWith("/broken", StringComparison.Ordinal))
                await http.Response.Body.WriteAsync(Bytes);
            else
                await JsonAsync(http, """{"code":"private-details"}""");
        });
        using var client = CreateClient(server);
        var rate = await Assert.ThrowsAsync<RateLimitException<Problem>>(() => GetAsync(client, "rate"));
        Assert.Equal(429, rate.StatusCode);
        Assert.Equal("7", Assert.Single(rate.Headers["retry-after"]));
        Assert.Equal("private-details", rate.Details.Value.Code);
        Assert.Equal(Encoding.UTF8.GetBytes("""{"code":"private-details"}"""), rate.Body);
        Assert.DoesNotContain("private-details", rate.Message, StringComparison.Ordinal);

        var malformed = await Assert.ThrowsAsync<RateLimitException<Problem>>(() => GetAsync(client, "broken"));
        Assert.False(malformed.Details.HasValue);
        Assert.Equal(Bytes, malformed.Body);
        var missing = await Assert.ThrowsAsync<ApiException<Problem>>(() => GetAsync(client, "missing"));
        Assert.Equal(404, missing.StatusCode);
        var serverError = await Assert.ThrowsAsync<ApiException>(() => GetAsync(client, "other"));
        Assert.Equal(500, serverError.StatusCode);
    }

    [Fact]
    public async Task RedirectsAreOptInAndNeverFollowAnotherOrigin()
    {
        var requests = 0;
        var externalRequests = 0;
        await using var other = await StartAsync(http =>
        {
            Interlocked.Increment(ref externalRequests);
            http.Response.StatusCode = 204;
            return Task.CompletedTask;
        });
        await using var server = await StartAsync(http =>
        {
            Interlocked.Increment(ref requests);
            Assert.Equal("Bearer example-token", http.Request.Headers.Authorization);
            if (http.Request.Path == "/v1/health")
                http.Response.Redirect("/v1/redirected");
            else if (http.Request.Path == "/v1/redirected")
                http.Response.StatusCode = 204;
            else
                http.Response.Redirect(Address(other) + "/redirected");
            return Task.CompletedTask;
        });
        using var client = CreateClient(server);
        var redirect = await Assert.ThrowsAsync<ApiException>(() => client.HealthAsync());
        Assert.Equal(302, redirect.StatusCode);
        Assert.Equal(1, requests);

        using var redirects = CreateClient(server, allowRedirects: true);
        await redirects.HealthAsync();
        Assert.Equal(3, requests);
        var external = await Assert.ThrowsAsync<ApiException>(() => GetAsync(redirects, "external"));
        Assert.Equal(302, external.StatusCode);
        Assert.Equal(0, externalRequests);
    }

    [Fact]
    public async Task MultipleRequestAndResponseMediaTypesStayTyped()
    {
        await using var server = await StartAsync(async http =>
        {
            if (http.Request.ContentType == "text/plain")
            {
                using var reader = new StreamReader(http.Request.Body);
                Assert.Equal("original text", await reader.ReadToEndAsync());
                http.Response.ContentType = "application/octet-stream";
                await http.Response.Body.WriteAsync(Bytes);
            }
            else
            {
                Assert.Equal("application/json", http.Request.ContentType);
                using var json = await JsonDocument.ParseAsync(http.Request.Body);
                Assert.Equal("a1", json.RootElement.GetProperty("id").GetString());
                await JsonAsync(http, ArtifactJson);
            }
        });
        using var client = CreateClient(server);
        var artifact = JsonSerializer.Deserialize<Artifact>(ArtifactJson)!;
        await Assert.ThrowsAsync<ArgumentException>(() => client.RepresentationsAsync(new RepresentationsRequest()));
        await Assert.ThrowsAsync<ArgumentException>(() => client.RepresentationsAsync(
            new RepresentationsRequest { TextPlainBody = "duplicate", ApplicationJsonBody = artifact }));

        var binary = await client.RepresentationsAsync(new RepresentationsRequest { TextPlainBody = "original text" });
        Assert.Equal(Bytes, Assert.IsType<RepresentationsResponse.Status200Binary>(binary).Value.Data);
        var json = await client.RepresentationsAsync(new RepresentationsRequest { ApplicationJsonBody = artifact });
        Assert.Equal("a1", Assert.IsType<RepresentationsResponse.Status200Json>(json).Value.Id);
    }

    [Fact]
    public async Task ClientsCanShareACallerOwnedHttpClient()
    {
        await using var server = await StartAsync(http =>
        {
            http.Response.StatusCode = 204;
            return Task.CompletedTask;
        });
        using var http = new HttpClient(new HttpClientHandler { AllowAutoRedirect = false });
        var options = new ClientOptions { BaseUrl = Address(server), HttpClient = http };
        using (var first = new Client(options))
        {
            await first.HealthAsync();
        }
        using var second = new Client(options);
        await second.HealthAsync();
    }

    [Fact]
    public async Task DotSegmentsAndCancellationAreHandledBeforeSending()
    {
        var requests = 0;
        await using var server = await StartAsync(http =>
        {
            Interlocked.Increment(ref requests);
            http.Response.StatusCode = 204;
            return Task.CompletedTask;
        });
        using var client = CreateClient(server);
        await Assert.ThrowsAsync<ArgumentException>(() => GetAsync(client, "."));
        await Assert.ThrowsAsync<ArgumentException>(() => GetAsync(client, ".."));
        using var cancellation = new CancellationTokenSource();
        cancellation.Cancel();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => client.HealthAsync(cancellationToken: cancellation.Token));
        Assert.Equal(0, requests);
    }

    [Fact]
    public async Task TimeoutIncludesReadingResponseContent()
    {
        await using var server = await StartAsync(async http =>
        {
            http.Response.ContentType = "application/json";
            await http.Response.StartAsync();
            await Task.Delay(TimeSpan.FromSeconds(10), http.RequestAborted);
        });
        using var client = new Client(new ClientOptions
        {
            BaseUrl = Address(server),
            Timeout = TimeSpan.FromMilliseconds(200),
        });
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => GetAsync(client, "slow"));
    }

    [Fact]
    public async Task MultipleSuccessStatusesAndDiscriminatedUnionsStayTyped()
    {
        var calls = 0;
        await using var server = await StartAsync(async http =>
        {
            if (Interlocked.Increment(ref calls) == 1)
            {
                await JsonAsync(http, """[{"kind":"deleted","id":"a1"},{"kind":"future","secret":false}]""");
            }
            else
            {
                http.Response.StatusCode = (int)HttpStatusCode.NoContent;
            }
        });
        using var client = CreateClient(server);
        var changes = Assert.IsType<ChangesResponse.Status200>(await client.ChangesAsync()).Value;
        Assert.Equal("a1", Assert.IsType<Change.AsDeleted>(changes[0]).Value.Id);
        Assert.False(Assert.IsType<Change.Unknown>(changes[1]).Value.GetProperty("secret").GetBoolean());
        Assert.IsType<ChangesResponse.Status204>(await client.ChangesAsync());
    }

    private static Task<Artifact> GetAsync(Client client, string id) =>
        client.Artifacts.GetAsync(new ArtifactsGetRequest { ArtifactId = id });

    private static Client CreateClient(WebApplication server, bool allowRedirects = false) => new(new ClientOptions
    {
        BaseUrl = Address(server),
        BearerToken = "example-token",
        DefaultHeaders = new Dictionary<string, string> { ["X-Default"] = "client" },
        AllowAutoRedirect = allowRedirects,
    });

    private static string Address(WebApplication server) => server.Urls.Single() + "/v1";

    private static async Task<WebApplication> StartAsync(RequestDelegate handler)
    {
        var builder = WebApplication.CreateSlimBuilder();
        builder.Logging.ClearProviders();
        builder.WebHost.UseUrls("http://127.0.0.1:0");
        var app = builder.Build();
        app.Run(handler);
        await app.StartAsync();
        return app;
    }

    private static Task JsonAsync(HttpContext http, string text)
    {
        http.Response.ContentType = "application/json";
        return http.Response.WriteAsync(text);
    }
}
