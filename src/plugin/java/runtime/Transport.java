package __PACKAGE__;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import java.util.StringJoiner;
import java.util.TreeMap;
import java.util.UUID;
import java.util.function.Function;

final class Transport {
    private static final String HEX = "0123456789ABCDEF";
    private static final int MAX_REDIRECTS = 5;

    private final URI baseUrl;
    private final HttpClient httpClient;
    private final ClientOptions options;

    Transport(ClientOptions options, String defaultBaseUrl) {
        this.options = Objects.requireNonNull(options, "options");
        this.baseUrl = options.baseUrl() != null ? options.baseUrl() : defaultUrl(defaultBaseUrl);
        this.httpClient = options.httpClient() != null ? options.httpClient()
                : HttpClient.newBuilder().followRedirects(HttpClient.Redirect.NEVER).build();
    }

    private static URI defaultUrl(String value) {
        if (value.isEmpty() || value.startsWith("/")) {
            throw new IllegalArgumentException("Set baseUrl to an absolute HTTP(S) URL");
        }
        return checkBaseUrl(URI.create(value));
    }

    static URI checkBaseUrl(URI url) {
        if (!httpUrl(Objects.requireNonNull(url, "baseUrl")) || url.getRawQuery() != null || url.getRawFragment() != null) {
            throw new IllegalArgumentException("baseUrl must be an absolute HTTP(S) URL without credentials, query, or fragment");
        }
        checkPath(url.getRawPath());
        return url;
    }

    private static boolean httpUrl(URI url) {
        return url.getHost() != null && url.getRawUserInfo() == null
                && ("https".equalsIgnoreCase(url.getScheme()) || "http".equalsIgnoreCase(url.getScheme()));
    }

    Request request(String method, String path) {
        return new Request(method, path, options.defaultHeaders());
    }

    void authenticate(Request request, Credential[]... alternatives) {
        for (Credential[] alternative : alternatives) {
            List<String> values = new ArrayList<>(alternative.length);
            for (Credential credential : alternative) {
                values.add(credential.bearer ? options.bearerToken() : options.apiKey(credential.scheme));
            }
            if (!values.contains(null)) {
                applyCredentials(request, alternative, values);
                return;
            }
        }
    }

    private static void applyCredentials(Request request, Credential[] credentials, List<String> values) {
        for (int i = 0; i < credentials.length; i++) {
            Credential credential = credentials[i];
            String value = values.get(i);
            switch (credential.location) {
                case "header":
                    request.headerIfAbsent(credential.name, credential.bearer ? "Bearer " + value : value);
                    break;
                case "query":
                    request.query(credential.name, value, false);
                    break;
                case "cookie":
                    request.headers.merge("Cookie", encode(credential.name) + "=" + encode(value), (a, b) -> a + "; " + b);
                    break;
                default:
                    throw new IllegalStateException("Unknown credential location");
            }
        }
    }

    BinaryResponse send(Request request) throws IOException, InterruptedException {
        if (!request.path.startsWith("/") || request.path.indexOf('?') >= 0 || request.path.indexOf('#') >= 0) {
            throw new IllegalArgumentException("Invalid route path");
        }
        checkPath(request.path);
        String base = baseUrl.toASCIIString();
        if (base.endsWith("/")) {
            base = base.substring(0, base.length() - 1);
        }
        URI uri = URI.create(base + request.path + (request.query.length() == 0 ? "" : "?" + request.query));
        byte[] body = request.body;
        String method = request.method;
        Map<String, String> headers = new TreeMap<>(request.headers);
        for (int redirects = 0; ; redirects++) {
            HttpRequest.BodyPublisher publisher = body == null
                    ? HttpRequest.BodyPublishers.noBody() : HttpRequest.BodyPublishers.ofByteArray(body);
            HttpRequest.Builder builder = HttpRequest.newBuilder(uri).timeout(options.timeout()).method(method, publisher);
            headers.forEach(builder::header);
            HttpResponse<byte[]> response = httpClient.send(builder.build(), HttpResponse.BodyHandlers.ofByteArray());
            int status = response.statusCode();
            if (!options.allowRedirects() || redirects == MAX_REDIRECTS || !isRedirect(status)) {
                return new BinaryResponse(response);
            }
            URI location = redirectLocation(uri, response.headers().firstValue("Location").orElse(""));
            if (location == null || !sameOrigin(baseUrl, location)) {
                return new BinaryResponse(response);
            }
            if ((status == 303 && !method.equals("HEAD")) || ((status == 301 || status == 302) && method.equals("POST"))) {
                method = "GET";
                body = null;
                headers.remove("Content-Type");
            }
            uri = location;
        }
    }

    private static URI redirectLocation(URI uri, String location) {
        if (location.isEmpty()) {
            return null;
        }
        try {
            URI target = uri.resolve(location);
            if (!httpUrl(target)) {
                return null;
            }
            checkPath(target.getRawPath());
            return target;
        } catch (IllegalArgumentException e) {
            return null;
        }
    }

    private static boolean sameOrigin(URI a, URI b) {
        return a.getScheme().equalsIgnoreCase(b.getScheme())
                && a.getHost().equalsIgnoreCase(b.getHost())
                && effectivePort(a) == effectivePort(b);
    }

    private static int effectivePort(URI uri) {
        return uri.getPort() != -1 ? uri.getPort() : "https".equalsIgnoreCase(uri.getScheme()) ? 443 : 80;
    }

    private static boolean isRedirect(int status) {
        return status == 301 || status == 302 || status == 303 || status == 307 || status == 308;
    }

    static boolean mediaMatches(BinaryResponse response, String declared) {
        String actual = mediaType(response.contentType());
        String type = mediaType(declared);
        if (actual.equals(type) || type.equals("*/*")) {
            return true;
        }
        int slash = actual.indexOf('/');
        return slash >= 0 && type.equals(actual.substring(0, slash) + "/*");
    }

    private static String mediaType(String value) {
        if (value == null) {
            return "";
        }
        int semicolon = value.indexOf(';');
        return (semicolon < 0 ? value : value.substring(0, semicolon)).trim().toLowerCase(Locale.ROOT);
    }

    static <T> T json(BinaryResponse response, Function<Object, T> decode) throws IOException {
        try {
            return decode.apply(Json.parse(response.body()));
        } catch (IllegalArgumentException e) {
            throw new IOException("Invalid JSON response for HTTP " + response.statusCode(), e);
        }
    }

    static ApiException error(BinaryResponse response, Function<BinaryResponse, Object> decode) {
        Object details = null;
        if (decode != null) {
            try {
                details = decode.apply(response);
            } catch (IllegalArgumentException ignored) {
                // The raw response is available even when the error payload cannot be decoded.
            }
        }
        return response.statusCode() == 429
                ? new RateLimitException(response, details) : new ApiException(response, details);
    }

    static String headerName(String value) {
        Objects.requireNonNull(value, "header name");
        if (value.isEmpty() || !value.chars().allMatch(c -> c >= 'A' && c <= 'Z' || c >= 'a' && c <= 'z'
                || c >= '0' && c <= '9' || "!#$%&'*+-.^_".indexOf(c) >= 0 || c == 96 || c == '|' || c == '~')) {
            throw new IllegalArgumentException("Invalid header name");
        }
        return value;
    }

    static String headerValue(String value) {
        Objects.requireNonNull(value, "header value");
        if (value.chars().anyMatch(c -> c < 32 && c != '\t' || c == 127)) {
            throw new IllegalArgumentException("Invalid header value");
        }
        return value;
    }

    static String multipartName(String value) {
        Objects.requireNonNull(value, "part name");
        if (value.chars().anyMatch(c -> c < 32 || c == 127)) {
            throw new IllegalArgumentException("Invalid multipart name or filename");
        }
        return value.replace("\\", "\\\\").replace("\"", "\\\"");
    }

    static String pathParameter(Object value) {
        return fields(Json.request(Objects.requireNonNull(value, "path parameter")), Transport::encode);
    }

    // Some intermediaries decode escaped paths more than once. Reject dot segments
    // and backslashes before sending, including ones produced by nested escapes.
    private static void checkPath(String path) {
        for (int layer = 0; layer < 32; layer++) {
            if (path.indexOf('\\') >= 0 || path.chars().anyMatch(c -> c < 32 || c == 127)) {
                throw new IllegalArgumentException("Unsafe URL path");
            }
            for (String segment : path.split("/", -1)) {
                int end = 0;
                while (end < segment.length() && ";?#".indexOf(segment.charAt(end)) < 0) {
                    end++;
                }
                String name = segment.substring(0, end);
                if (name.equals(".") || name.equals("..")) {
                    throw new IllegalArgumentException("Unsafe URL path");
                }
            }
            String decoded = decodePath(path);
            if (path.equals(decoded)) {
                return;
            }
            path = decoded;
        }
        throw new IllegalArgumentException("Too many URL encoding layers");
    }

    private static String decodePath(String path) {
        StringBuilder decoded = new StringBuilder(path.length());
        for (int i = 0; i < path.length(); i++) {
            char c = path.charAt(i);
            if (c == '%' && i + 2 < path.length()) {
                int high = HEX.indexOf(Character.toUpperCase(path.charAt(i + 1)));
                int low = HEX.indexOf(Character.toUpperCase(path.charAt(i + 2)));
                if (high >= 0 && low >= 0) {
                    decoded.append((char) (high * 16 + low));
                    i += 2;
                    continue;
                }
            }
            decoded.append(c);
        }
        return decoded.toString();
    }

    private static String encode(String value) {
        StringBuilder out = new StringBuilder();
        for (byte b : value.getBytes(StandardCharsets.UTF_8)) {
            int c = b & 255;
            if (c >= 'A' && c <= 'Z' || c >= 'a' && c <= 'z' || c >= '0' && c <= '9'
                    || c == '-' || c == '_' || c == '.' || c == '~') {
                out.append((char) c);
            } else {
                out.append('%').append(HEX.charAt(c >> 4)).append(HEX.charAt(c & 15));
            }
        }
        return out.toString();
    }

    private static String fields(Object value, Function<String, String> encode) {
        StringJoiner joined = new StringJoiner(",");
        if (value instanceof List<?>) {
            for (Object item : (List<?>) value) {
                joined.add(encode.apply(Objects.toString(item, "")));
            }
        } else if (value instanceof Map<?, ?>) {
            ((Map<?, ?>) value).forEach((key, item) ->
                    joined.add(encode.apply(key.toString())).add(encode.apply(Objects.toString(item, ""))));
        } else {
            joined.add(encode.apply(Objects.toString(value, "")));
        }
        return joined.toString();
    }

    static final class Credential {
        private final String scheme;
        private final String location;
        private final String name;
        private final boolean bearer;

        Credential(String scheme, String location, String name, boolean bearer) {
            this.scheme = scheme;
            this.location = location;
            this.name = name;
            this.bearer = bearer;
        }
    }

    static final class Request {
        private final String method;
        private final String path;
        private final TreeMap<String, String> headers = new TreeMap<>(String.CASE_INSENSITIVE_ORDER);
        private final StringJoiner query = new StringJoiner("&");
        private byte[] body;

        Request(String method, String path, Map<String, String> headers) {
            this.method = method;
            this.path = path;
            this.headers.putAll(headers);
        }

        void query(String name, Object input, boolean explode) {
            Object value = Json.request(input);
            if (explode && value instanceof List<?>) {
                for (Object item : (List<?>) value) {
                    query.add(encode(name) + "=" + encode(Objects.toString(item, "")));
                }
            } else if (explode && value instanceof Map<?, ?>) {
                ((Map<?, ?>) value).forEach((key, item) ->
                        query.add(encode(key.toString()) + "=" + encode(Objects.toString(item, ""))));
            } else {
                query.add(encode(name) + "=" + fields(value, Transport::encode));
            }
        }

        void header(String name, Object value) {
            headers.put(headerName(name), headerValue(fields(Json.request(value), Function.identity())));
        }

        void headerIfAbsent(String name, String value) {
            headers.putIfAbsent(headerName(name), headerValue(value));
        }

        void json(String mediaType, Object value) {
            body(mediaType, Json.encodeRequest(value));
        }

        void form(String mediaType, Object value) {
            Request form = new Request(method, path, Map.of());
            Json.object(Json.request(value)).forEach((key, item) -> form.query(key, item, true));
            text(mediaType, form.query.toString());
        }

        void text(String mediaType, String value) {
            body(mediaType, value.getBytes(StandardCharsets.UTF_8));
        }

        void body(String mediaType, byte[] value) {
            headerIfAbsent("Content-Type", mediaType);
            body = value;
        }

        void multipart(Map<String, ?> parts) throws IOException {
            Multipart value = new Multipart();
            for (Map.Entry<String, ?> part : parts.entrySet()) {
                value.add(part.getKey(), part.getValue());
            }
            multipart(value);
        }

        void multipart(Multipart value) {
            String boundary = value.boundary();
            headers.put("Content-Type", "multipart/form-data; boundary=" + boundary);
            body = value.encode(boundary);
        }
    }

    static final class Multipart {
        private final List<Part> parts = new ArrayList<>();

        void add(String name, Object value) throws IOException {
            if (value instanceof List<?>) {
                for (Object element : (List<?>) value) {
                    add(name, element);
                }
                return;
            }
            String disposition = "Content-Disposition: form-data; name=\"" + multipartName(name) + "\"";
            if (value instanceof FileUpload) {
                FileUpload file = (FileUpload) value;
                parts.add(new Part(disposition + "; filename=\"" + file.filename() + "\"\r\nContent-Type: "
                        + file.contentType(), file.bytes()));
                return;
            }
            Object json = Json.request(value);
            if (json instanceof Map<?, ?> || json == null) {
                parts.add(new Part(disposition + "\r\nContent-Type: application/json", Json.encode(json)));
            } else {
                parts.add(new Part(disposition, json.toString().getBytes(StandardCharsets.UTF_8)));
            }
        }

        String boundary() {
            while (true) {
                String candidate = "forge-" + UUID.randomUUID();
                byte[] marker = candidate.getBytes(StandardCharsets.US_ASCII);
                if (parts.stream().noneMatch(part -> part.header.contains(candidate) || contains(part.body, marker))) {
                    return candidate;
                }
            }
        }

        byte[] encode(String boundary) {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            for (Part part : parts) {
                out.writeBytes(("--" + boundary + "\r\n" + part.header + "\r\n\r\n").getBytes(StandardCharsets.UTF_8));
                out.writeBytes(part.body);
                out.writeBytes(new byte[] {13, 10});
            }
            out.writeBytes(("--" + boundary + "--\r\n").getBytes(StandardCharsets.US_ASCII));
            return out.toByteArray();
        }

        private static boolean contains(byte[] body, byte[] marker) {
            for (int i = 0; i <= body.length - marker.length; i++) {
                if (java.util.Arrays.equals(body, i, i + marker.length, marker, 0, marker.length)) {
                    return true;
                }
            }
            return false;
        }
    }

    private static final class Part {
        private final String header;
        private final byte[] body;

        Part(String header, byte[] body) {
            this.header = header;
            this.body = body;
        }
    }
}
