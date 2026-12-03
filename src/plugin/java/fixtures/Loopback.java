package example.sdk;

import com.sun.net.httpserver.HttpExchange;
import com.sun.net.httpserver.HttpServer;
import example.sdk.models.Document;
import example.sdk.models.DocumentRevision;
import example.sdk.models.DocumentState;
import example.sdk.models.Problem;
import example.sdk.requests.DocumentsCreateRequest;
import example.sdk.requests.DocumentsGetRequest;
import example.sdk.requests.DocumentsUploadRequest;
import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.net.InetSocketAddress;
import java.net.http.HttpClient;
import java.nio.charset.StandardCharsets;
import java.time.OffsetDateTime;
import java.util.Arrays;
import java.util.List;
import java.util.Map;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;

public final class Loopback {
    private static final byte[] BYTES = {0, 10, 13, 45, 45, (byte) 0xff};
    private static final String DOCUMENT = "{\"name\":\"report\",\"state\":\"future\",\"newField\":42,"
            + "\"size\":9007199254740993,\"source\":{\"kind\":\"remote\",\"url\":\"https://example.com\"},"
            + "\"revision\":3,\"related\":[{\"name\":\"child\"}],\"attributes\":{\"team\":\"ops\"}}";

    private Loopback() {}

    public static void main(String[] args) throws Exception {
        json();
        AtomicInteger leaks = new AtomicInteger();
        AtomicInteger hits = new AtomicInteger();
        AtomicReference<Throwable> serverFailure = new AtomicReference<>();
        HttpServer sink = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
        HttpServer api = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
        sink.createContext("/", exchange -> {
            leaks.incrementAndGet();
            reply(exchange, 500, "text/plain", BYTES);
        });
        String crossOrigin = "http://127.0.0.1:" + sink.getAddress().getPort() + "/";
        api.createContext("/v1/", exchange -> {
            hits.incrementAndGet();
            try {
                respond(exchange, crossOrigin);
            } catch (AssertionError | RuntimeException e) {
                serverFailure.compareAndSet(null, e);
                reply(exchange, 500, "text/plain", new byte[0]);
            }
        });
        sink.start();
        api.start();
        try {
            String base = "http://127.0.0.1:" + api.getAddress().getPort() + "/v1/";
            Client client = client(base, false);
            check(client.health().ok(), "typed health");
            Document document = client.documents().create(create("ok"));
            check(document.name().equals("report"), "typed document");
            check(document.state().equals(DocumentState.of("future")), "future enum");
            check(document.size() == 9007199254740993L, "64-bit integer");
            check(document.source().asRemoteSource().orElseThrow().url().equals("https://example.com"), "discriminator");
            check(document.revision().asLong().orElseThrow() == 3L, "union");
            check(document.related().get(0).name().equals("child"), "recursive DTO");
            check(document.attributes().get("team").equals("ops"), "typed map");
            check(!document.toJson().containsKey("newField"), "unknown property");
            check(!document.hasNote() && document.note() == null, "absent optional value");
            Document withNote = Document.builder().name("report").note(null).build();
            check(withNote.hasNote() && withNote.note() == null && withNote.toJson().containsKey("note"), "explicit null");
            check(withNote.equals(Document.fromJson(Json.parse(Json.stringify(withNote)))), "DTO equality");
            check(withNote.hashCode() == Document.fromJson(withNote.toJson()).hashCode(), "DTO hash");
            expectUnsupported(() -> document.related().add(withNote));
            check(document.toString().contains("report"), "DTO string");
            check(document.revision().equals(DocumentRevision.ofLong(3L)), "union equality");

            AtomicBoolean closed = new AtomicBoolean();
            FileUpload file = FileUpload.ofInputStream(() -> new ByteArrayInputStream(BYTES) {
                @Override
                public void close() {
                    closed.set(true);
                }
            }, "report\".dat", "application/octet-stream");
            BinaryResponse upload = client.documents().upload(DocumentsUploadRequest.builder()
                    .id("a+b/c").file(file).label("draft").build());
            check(closed.get(), "stream closed");
            check(Arrays.equals(upload.body(), BYTES) && upload.statusCode() == 200, "binary body");
            check("text/plain".equals(upload.contentType()) && upload.headers().containsKey("Content-Type"), "binary headers");
            upload.body()[0] = 7;
            check(upload.body()[0] == 0, "defensive binary copy");

            check(client.documents().get(get("json")).asDocument().orElseThrow().name().equals("report"), "JSON variant");
            check(Arrays.equals(client.documents().get(get("binary")).asBinaryResponse().orElseThrow().body(), BYTES),
                    "binary variant");
            check(client.documents().get(get("empty")) == null, "empty success");
            error(client, "conflict", 409, "conflict");
            error(client, "limited", 429, "limited");
            error(client, "failure", 500, "failure");
            error(client, "malformed", 500, null);

            int before = hits.get();
            for (String id : List.of("..", "%2e%2e", "%252e%252e%252fescape", "ok%255c..", "..;x")) {
                illegal(() -> client.documents().get(get(id)));
            }
            illegal(() -> FileUpload.ofBytes(BYTES, "bad\r\nfile", "application/octet-stream"));
            illegal(() -> FileUpload.ofBytes(BYTES, "file", "type/\0bad"));
            illegal(() -> ClientOptions.builder().httpClient(
                    HttpClient.newBuilder().followRedirects(HttpClient.Redirect.ALWAYS).build()));
            check(hits.get() == before, "invalid requests stayed local");

            redirect(client, "same");
            redirect(client, "cross");
            Client redirects = client(base, true);
            check(redirects.documents().get(get("same")).asDocument().isPresent(), "same-origin redirect");
            redirect(redirects, "cross");
            check(leaks.get() == 0, "cross-origin host was not contacted");
            if (serverFailure.get() != null) {
                throw new AssertionError(serverFailure.get());
            }
        } finally {
            api.stop(0);
            sink.stop(0);
        }
    }

    private static Client client(String base, boolean redirects) {
        return new Client(ClientOptions.builder().baseUrl(base).bearerToken("test-token")
                .apiKey("key", "header-key").allowRedirects(redirects)
                .defaultHeaders(Map.of("X-Client", "test")).build());
    }

    private static DocumentsCreateRequest create(String key) {
        return DocumentsCreateRequest.builder().body(Document.builder().name("report").note(null)
                .created(OffsetDateTime.parse("2024-03-01T10:00:00Z")).data(new byte[] {1, 2}).build())
                .idempotencyKey(key).tag(List.of("a b", "a+b")).build();
    }

    private static DocumentsGetRequest get(String id) {
        return DocumentsGetRequest.builder().id(id).build();
    }

    private static void respond(HttpExchange exchange, String crossOrigin) throws IOException {
        String path = exchange.getRequestURI().getRawPath();
        String auth = exchange.getRequestHeaders().getFirst("Authorization");
        check("test".equals(exchange.getRequestHeaders().getFirst("X-Client")), "default header");
        if (path.equals("/v1/health")) {
            check(auth == null, "public operation excluded inherited bearer");
            jsonReply(exchange, 200, "application/json", "{\"ok\":true,\"unknown\":0}");
        } else if (path.equals("/v1/documents/a%2Bb%2Fc")) {
            check(auth == null, "API key operation excluded inherited bearer");
            check("header-key".equals(exchange.getRequestHeaders().getFirst("X-Api-Key")), "API key authentication");
            String contentType = exchange.getRequestHeaders().getFirst("Content-Type");
            check(contentType.startsWith("multipart/form-data; boundary="), "multipart content type");
            String boundary = contentType.substring(contentType.indexOf('=') + 1);
            String parts = new String(exchange.getRequestBody().readAllBytes(), StandardCharsets.ISO_8859_1);
            check(parts.contains("--" + boundary + "\r\nContent-Disposition: form-data; name=\"file\"; filename=\"report\\\".dat\""),
                    "multipart filename quoting");
            check(parts.contains("\r\n\r\n" + new String(BYTES, StandardCharsets.ISO_8859_1) + "\r\n--" + boundary),
                    "multipart exact bytes");
            check(parts.contains("name=\"label\"\r\n\r\ndraft\r\n") && parts.endsWith("--" + boundary + "--\r\n"),
                    "multipart fields and closing boundary");
            reply(exchange, 200, "text/plain", BYTES);
        } else {
            check("Bearer test-token".equals(auth), "bearer authentication");
            if (path.equals("/v1/documents")) {
                check("tag%5B%5D=a%20b&tag%5B%5D=a%2Bb".equals(exchange.getRequestURI().getRawQuery()), "query encoding");
                String key = exchange.getRequestHeaders().getFirst("Idempotency-Key");
                check(key != null, "idempotency header");
                String json = new String(exchange.getRequestBody().readAllBytes(), StandardCharsets.UTF_8);
                check(json.equals("{\"data\":\"AQI=\",\"name\":\"report\",\"note\":null}"), "JSON body and read-only omission");
                exchange.getResponseHeaders().set("X-Error", "present");
                switch (key) {
                    case "ok": jsonReply(exchange, 201, "application/json; charset=utf-8", DOCUMENT); break;
                    case "conflict": jsonReply(exchange, 409, "application/problem+json", "{\"code\":\"conflict\"}"); break;
                    case "limited": jsonReply(exchange, 429, "application/json", "{\"code\":\"limited\"}"); break;
                    case "failure": jsonReply(exchange, 500, "application/json", "{\"code\":\"failure\"}"); break;
                    default: jsonReply(exchange, 500, "application/json", "malformed private body"); break;
                }
            } else if (path.endsWith("/same") || path.endsWith("/cross")) {
                exchange.getResponseHeaders().set("Location", path.endsWith("/same") ? "/v1/documents/json" : crossOrigin);
                reply(exchange, 302, "text/plain", new byte[0]);
            } else if (path.endsWith("/json")) {
                jsonReply(exchange, 200, "application/json", DOCUMENT);
            } else if (path.endsWith("/binary")) {
                reply(exchange, 202, "application/octet-stream", BYTES);
            } else {
                check(path.endsWith("/empty"), "unexpected path " + path);
                exchange.sendResponseHeaders(204, -1);
                exchange.close();
            }
        }
    }

    private static void json() {
        String text = "{\"unicode\":\"\\ud83d\\ude42\",\"zero\":-0,\"exponent\":1e2147483648,"
                + "\"escaped\":\"a\\t\\u0000\\\\b\",\"null\":null,\"numbers\":[0,1e1,1e-1]}";
        Object value = Json.parse(text);
        check(Json.parse(Json.encode(value)).equals(value), "JSON round trip");
        check(Json.object(Json.parse("{\"a\":1,\"a\":2}")).get("a").toString().equals("2"), "duplicate JSON key");
        for (String invalid : List.of("01", "1.", "1e+-1", "1e", "NaN", "[0,]", "{\"x\":1,}", "true false",
                "\"\\x00\"", "\"\\u１２３４\"", "\"\0\"", "\u00a0null")) {
            illegal(() -> Json.parse(invalid));
        }
        illegal(() -> Json.parse(new byte[] {(byte) 0xc3, (byte) 0x28}));
        illegal(() -> Json.stringify(Double.NaN));
    }

    private static void error(Client client, String key, int code, String details) throws Exception {
        try {
            client.documents().create(create(key));
            throw new AssertionError("expected HTTP " + code);
        } catch (ApiException e) {
            check(e.statusCode() == code, "error status");
            check((e instanceof RateLimitException) == (code == 429), "rate limit type");
            check(e.headers().get("x-error").equals(List.of("present")), "error headers");
            if (details == null) {
                check(e.details() == null, "malformed details");
                check(Arrays.equals(e.body(), "malformed private body".getBytes(StandardCharsets.UTF_8)), "raw error body");
            } else {
                check(e.details(Problem.class).orElseThrow().code().equals(details), "typed error details");
            }
            check(e.getMessage().equals("HTTP " + code), "safe error message");
        }
    }

    private static void redirect(Client client, String path) throws Exception {
        try {
            client.documents().get(get(path));
            throw new AssertionError("expected redirect to be blocked");
        } catch (ApiException e) {
            check(e.statusCode() == 302, "original redirect response");
        }
    }

    private static void jsonReply(HttpExchange exchange, int status, String media, String body) throws IOException {
        reply(exchange, status, media, body.getBytes(StandardCharsets.UTF_8));
    }

    private static void reply(HttpExchange exchange, int status, String media, byte[] body) throws IOException {
        try {
            exchange.getResponseHeaders().set("Content-Type", media);
            exchange.sendResponseHeaders(status, body.length == 0 ? -1 : body.length);
            exchange.getResponseBody().write(body);
        } finally {
            exchange.close();
        }
    }

    private static void illegal(Checked action) {
        try {
            action.run();
            throw new AssertionError("expected IllegalArgumentException");
        } catch (IllegalArgumentException expected) {
            // Expected.
        } catch (Exception e) {
            throw new AssertionError(e);
        }
    }

    private static void expectUnsupported(Checked action) throws Exception {
        try {
            action.run();
            throw new AssertionError("expected immutable collection");
        } catch (UnsupportedOperationException expected) {
            // Expected.
        }
    }

    private static void check(boolean condition, String reason) {
        if (!condition) {
            throw new AssertionError(reason);
        }
    }

    @FunctionalInterface
    private interface Checked {
        void run() throws Exception;
    }
}
