package __PACKAGE__;

import java.net.URI;
import java.net.http.HttpClient;
import java.time.Duration;
import java.util.Collections;
import java.util.Map;
import java.util.Objects;
import java.util.TreeMap;

/** Configuration for the generated client. */
public final class ClientOptions {
    private final URI baseUrl;
    private final Duration timeout;
    private final HttpClient httpClient;
    private final String bearerToken;
    private final String apiKey;
    private final Map<String, String> apiKeys;
    private final Map<String, String> defaultHeaders;
    private final boolean allowRedirects;

    private ClientOptions(Builder builder) {
        this.baseUrl = builder.baseUrl;
        this.timeout = builder.timeout;
        this.httpClient = builder.httpClient;
        this.bearerToken = builder.bearerToken;
        this.apiKey = builder.apiKey;
        this.apiKeys = Map.copyOf(builder.apiKeys);
        this.defaultHeaders = Collections.unmodifiableMap(new TreeMap<>(builder.defaultHeaders));
        this.allowRedirects = builder.allowRedirects;
    }

    public static Builder builder() {
        return new Builder();
    }

    URI baseUrl() {
        return baseUrl;
    }

    Duration timeout() {
        return timeout;
    }

    HttpClient httpClient() {
        return httpClient;
    }

    String bearerToken() {
        return bearerToken;
    }

    String apiKey(String scheme) {
        return apiKeys.getOrDefault(scheme, apiKey);
    }

    Map<String, String> defaultHeaders() {
        return defaultHeaders;
    }

    boolean allowRedirects() {
        return allowRedirects;
    }

    public static final class Builder {
        private URI baseUrl;
        private Duration timeout = Duration.ofSeconds(30);
        private HttpClient httpClient;
        private String bearerToken;
        private String apiKey;
        private final Map<String, String> apiKeys = new TreeMap<>();
        private final TreeMap<String, String> defaultHeaders = new TreeMap<>(String.CASE_INSENSITIVE_ORDER);
        private boolean allowRedirects;

        private Builder() {}

        public Builder baseUrl(String value) {
            return baseUrl(URI.create(value));
        }

        public Builder baseUrl(URI value) {
            this.baseUrl = Transport.checkBaseUrl(value);
            return this;
        }

        public Builder timeout(Duration value) {
            Objects.requireNonNull(value, "timeout");
            if (value.isZero() || value.isNegative()) {
                throw new IllegalArgumentException("timeout must be positive");
            }
            this.timeout = value;
            return this;
        }

        /** Sets a client with redirect policy NEVER. */
        public Builder httpClient(HttpClient value) {
            Objects.requireNonNull(value, "httpClient");
            if (value.followRedirects() != HttpClient.Redirect.NEVER) {
                throw new IllegalArgumentException("httpClient must use Redirect.NEVER");
            }
            this.httpClient = value;
            return this;
        }

        public Builder bearerToken(String value) {
            this.bearerToken = Transport.headerValue(value);
            return this;
        }

        /** Sets the fallback key for API key schemes. */
        public Builder apiKey(String value) {
            this.apiKey = Transport.headerValue(value);
            return this;
        }

        /** Sets the key for an OpenAPI security scheme by name. */
        public Builder apiKey(String scheme, String value) {
            this.apiKeys.put(Objects.requireNonNull(scheme, "scheme"), Transport.headerValue(value));
            return this;
        }

        public Builder defaultHeaders(Map<String, String> headers) {
            headers.forEach((name, value) -> defaultHeaders.put(Transport.headerName(name), Transport.headerValue(value)));
            return this;
        }

        /** Allows up to five redirects within the original origin. */
        public Builder allowRedirects(boolean value) {
            this.allowRedirects = value;
            return this;
        }

        public ClientOptions build() {
            return new ClientOptions(this);
        }
    }
}
