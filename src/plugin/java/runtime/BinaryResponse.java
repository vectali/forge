package __PACKAGE__;

import java.net.http.HttpResponse;
import java.util.List;
import java.util.Map;

/** An HTTP response with its unmodified body bytes. */
public final class BinaryResponse {
    private final int statusCode;
    private final byte[] body;
    private final Map<String, List<String>> headers;
    private final String contentType;

    BinaryResponse(HttpResponse<byte[]> response) {
        this.statusCode = response.statusCode();
        this.body = response.body().clone();
        this.headers = response.headers().map();
        this.contentType = response.headers().firstValue("Content-Type").orElse(null);
    }

    public byte[] body() {
        return body.clone();
    }

    public int statusCode() {
        return statusCode;
    }

    /** Returns the Content-Type header, or null if absent. */
    public String contentType() {
        return contentType;
    }

    public Map<String, List<String>> headers() {
        return headers;
    }
}
