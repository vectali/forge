package __PACKAGE__;

/** An HTTP 429 response. */
public final class RateLimitException extends ApiException {
    private static final long serialVersionUID = 1L;

    RateLimitException(BinaryResponse response, Object details) {
        super(response, details);
    }
}
