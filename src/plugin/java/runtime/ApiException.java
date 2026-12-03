package __PACKAGE__;

import java.util.Collections;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.TreeMap;

/** An HTTP response the client could not return as a successful result. */
public class ApiException extends RuntimeException {
    private static final long serialVersionUID = 1L;

    private final int statusCode;
    private final byte[] body;
    private final TreeMap<String, List<String>> headers;
    private final transient Object details;

    ApiException(BinaryResponse response, Object details) {
        super("HTTP " + response.statusCode());
        this.statusCode = response.statusCode();
        this.body = response.body();
        this.headers = new TreeMap<>(String.CASE_INSENSITIVE_ORDER);
        this.headers.putAll(response.headers());
        this.details = details;
    }

    public int statusCode() {
        return statusCode;
    }

    public byte[] body() {
        return body.clone();
    }

    public Map<String, List<String>> headers() {
        return Collections.unmodifiableMap(headers);
    }

    public Object details() {
        return details instanceof byte[] ? ((byte[]) details).clone() : details;
    }

    public <T> Optional<T> details(Class<T> type) {
        return type.isInstance(details) ? Optional.of(type.cast(details())) : Optional.empty();
    }
}
