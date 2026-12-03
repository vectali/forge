package __PACKAGE__;

import java.io.IOException;
import java.io.InputStream;
import java.util.Objects;
import java.util.function.Supplier;

/** A multipart file part, backed by bytes or a supplier of fresh streams. */
public final class FileUpload {
    private final byte[] bytes;
    private final Supplier<? extends InputStream> source;
    private final String filename;
    private final String contentType;

    private FileUpload(byte[] bytes, Supplier<? extends InputStream> source, String filename, String contentType) {
        this.bytes = bytes;
        this.source = source;
        this.filename = Transport.multipartName(filename);
        this.contentType = Transport.headerValue(contentType);
    }

    public static FileUpload ofBytes(byte[] bytes, String filename, String contentType) {
        return new FileUpload(bytes.clone(), null, filename, contentType);
    }

    /** The client reads and closes a fresh stream on each call. */
    public static FileUpload ofInputStream(Supplier<? extends InputStream> source, String filename, String contentType) {
        return new FileUpload(null, Objects.requireNonNull(source, "source"), filename, contentType);
    }

    byte[] bytes() throws IOException {
        if (source == null) {
            return bytes;
        }
        try (InputStream stream = Objects.requireNonNull(source.get(), "stream")) {
            return stream.readAllBytes();
        }
    }

    String filename() {
        return filename;
    }

    String contentType() {
        return contentType;
    }
}
