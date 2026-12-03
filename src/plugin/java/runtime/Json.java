package __PACKAGE__;

import java.math.BigDecimal;
import java.math.BigInteger;
import java.nio.ByteBuffer;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.StandardCharsets;
import java.time.LocalDate;
import java.time.OffsetDateTime;
import java.util.ArrayList;
import java.util.Base64;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.UUID;
import java.util.function.Function;

/** Reads and writes UTF-8 JSON. */
public final class Json {
    private static final int MAX_DEPTH = 256;

    private Json() {}

    /** A generated value with a JSON representation. */
    public interface Value {
        Object toJson();

        default Object toRequestJson() {
            return toJson();
        }
    }

    public static Object parse(byte[] bytes) {
        try {
            return parse(StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(bytes)).toString());
        } catch (CharacterCodingException e) {
            throw new IllegalArgumentException("Invalid UTF-8 JSON", e);
        }
    }

    public static Object parse(String text) {
        Parser parser = new Parser(text);
        Object value = parser.value(0);
        parser.whitespace();
        if (parser.position != text.length()) {
            throw parser.invalid();
        }
        return value;
    }

    public static String stringify(Object value) {
        StringBuilder text = new StringBuilder();
        write(text, tree(value, false, 0), 0);
        return text.toString();
    }

    public static byte[] encode(Object value) {
        return stringify(value).getBytes(StandardCharsets.UTF_8);
    }

    static byte[] encodeRequest(Object value) {
        return encode(request(value));
    }

    public static Object request(Object value) {
        return tree(value, true, 0);
    }

    public static Object any(Object value) {
        return tree(value, false, 0);
    }

    private static Object tree(Object value, boolean request, int depth) {
        checkDepth(depth);
        if (value == null || value instanceof String || value instanceof Boolean || value instanceof RawNumber) {
            return value;
        }
        if (value instanceof Value) {
            Value model = (Value) value;
            return tree(request ? model.toRequestJson() : model.toJson(), request, depth + 1);
        }
        if (value instanceof Number) {
            if ((value instanceof Double && !Double.isFinite(((Number) value).doubleValue()))
                    || (value instanceof Float && !Float.isFinite(((Number) value).floatValue()))) {
                throw new IllegalArgumentException("Non-finite JSON number");
            }
            if (value instanceof BigDecimal || value instanceof BigInteger || value instanceof Byte
                    || value instanceof Short || value instanceof Integer || value instanceof Long
                    || value instanceof Float || value instanceof Double) {
                return value;
            }
        }
        if (value instanceof UUID || value instanceof LocalDate || value instanceof OffsetDateTime) {
            return value.toString();
        }
        if (value instanceof byte[]) {
            return Base64.getEncoder().encodeToString((byte[]) value);
        }
        if (value instanceof List<?>) {
            List<Object> result = new ArrayList<>();
            for (Object element : (List<?>) value) {
                result.add(tree(element, request, depth + 1));
            }
            return Collections.unmodifiableList(result);
        }
        if (value instanceof Map<?, ?>) {
            Map<String, Object> result = new LinkedHashMap<>();
            ((Map<?, ?>) value).forEach((key, element) ->
                    result.put(string(key), tree(element, request, depth + 1)));
            return Collections.unmodifiableMap(result);
        }
        throw new IllegalArgumentException("Unsupported JSON value type");
    }

    private static void write(StringBuilder text, Object value, int depth) {
        checkDepth(depth);
        if (value == null || value instanceof Boolean || value instanceof Number || value instanceof RawNumber) {
            text.append(value);
        } else if (value instanceof String) {
            quote(text, (String) value);
        } else if (value instanceof List<?>) {
            text.append('[');
            String separator = "";
            for (Object element : (List<?>) value) {
                text.append(separator);
                write(text, element, depth + 1);
                separator = ",";
            }
            text.append(']');
        } else {
            text.append('{');
            String separator = "";
            for (Map.Entry<?, ?> entry : ((Map<?, ?>) value).entrySet()) {
                text.append(separator);
                quote(text, (String) entry.getKey());
                text.append(':');
                write(text, entry.getValue(), depth + 1);
                separator = ",";
            }
            text.append('}');
        }
    }

    private static void quote(StringBuilder text, String value) {
        text.append('"');
        for (int i = 0; i < value.length(); i++) {
            char c = value.charAt(i);
            switch (c) {
                case '"': text.append("\\\""); break;
                case '\\': text.append("\\\\"); break;
                case '\b': text.append("\\b"); break;
                case '\f': text.append("\\f"); break;
                case '\n': text.append("\\n"); break;
                case '\r': text.append("\\r"); break;
                case '\t': text.append("\\t"); break;
                default:
                    if (c < ' ' || Character.isSurrogate(c)) {
                        text.append("\\u");
                        text.append(Character.forDigit(c >> 12, 16));
                        text.append(Character.forDigit((c >> 8) & 15, 16));
                        text.append(Character.forDigit((c >> 4) & 15, 16));
                        text.append(Character.forDigit(c & 15, 16));
                    } else {
                        text.append(c);
                    }
            }
        }
        text.append('"');
    }

    public static String string(Object value) {
        if (value instanceof String) {
            return (String) value;
        }
        throw new IllegalArgumentException("Expected a JSON string");
    }

    public static Boolean bool(Object value) {
        if (value instanceof Boolean) {
            return (Boolean) value;
        }
        throw new IllegalArgumentException("Expected a JSON boolean");
    }

    public static BigDecimal decimal(Object value) {
        if (value instanceof Number || value instanceof RawNumber) {
            return new BigDecimal(value.toString());
        }
        throw new IllegalArgumentException("Expected a JSON number");
    }

    public static Long int64(Object value) {
        try {
            return decimal(value).longValueExact();
        } catch (ArithmeticException e) {
            throw new IllegalArgumentException("Expected a 64-bit integer", e);
        }
    }

    public static Integer int32(Object value) {
        try {
            return decimal(value).intValueExact();
        } catch (ArithmeticException e) {
            throw new IllegalArgumentException("Expected a 32-bit integer", e);
        }
    }

    public static BigInteger integer(Object value) {
        try {
            return decimal(value).toBigIntegerExact();
        } catch (ArithmeticException e) {
            throw new IllegalArgumentException("Expected an integer", e);
        }
    }

    public static Float float32(Object value) {
        float result = decimal(value).floatValue();
        if (!Float.isFinite(result)) {
            throw new IllegalArgumentException("Number exceeds the float range");
        }
        return result;
    }

    public static Double float64(Object value) {
        double result = decimal(value).doubleValue();
        if (!Double.isFinite(result)) {
            throw new IllegalArgumentException("Number exceeds the double range");
        }
        return result;
    }

    public static Void nil(Object value) {
        if (value != null) {
            throw new IllegalArgumentException("Expected JSON null");
        }
        return null;
    }

    public static UUID uuid(Object value) {
        return UUID.fromString(string(value));
    }

    public static LocalDate date(Object value) {
        try {
            return LocalDate.parse(string(value));
        } catch (java.time.DateTimeException e) {
            throw new IllegalArgumentException("Invalid date", e);
        }
    }

    public static OffsetDateTime dateTime(Object value) {
        try {
            return OffsetDateTime.parse(string(value));
        } catch (java.time.DateTimeException e) {
            throw new IllegalArgumentException("Invalid date-time", e);
        }
    }

    public static byte[] bytes(Object value) {
        return Base64.getDecoder().decode(string(value));
    }

    public static <T> T decode(Object value, Function<Object, T> decode) {
        return decode.apply(value);
    }

    public static <T> T nullable(Object value, Function<Object, T> decode) {
        return value == null ? null : decode.apply(value);
    }

    public static Map<String, Object> object(Object value) {
        return map(value, Function.identity());
    }

    public static <T> Map<String, T> map(Object value, Function<Object, T> decode) {
        if (!(value instanceof Map<?, ?>)) {
            throw new IllegalArgumentException("Expected a JSON object");
        }
        Map<String, T> result = new LinkedHashMap<>();
        ((Map<?, ?>) value).forEach((key, element) -> result.put(string(key), decode.apply(element)));
        return Collections.unmodifiableMap(result);
    }

    public static <T> List<T> list(Object value, Function<Object, T> decode) {
        if (!(value instanceof List<?>)) {
            throw new IllegalArgumentException("Expected a JSON array");
        }
        List<T> result = new ArrayList<>();
        for (Object item : (List<?>) value) {
            result.add(decode.apply(item));
        }
        return Collections.unmodifiableList(result);
    }

    public static <T> Map<String, T> copyMap(Map<String, T> value, Function<T, T> copy) {
        if (value == null) {
            return null;
        }
        Map<String, T> result = new LinkedHashMap<>();
        value.forEach((key, item) -> result.put(Objects.requireNonNull(key, "key"), copy.apply(item)));
        return Collections.unmodifiableMap(result);
    }

    public static <T> List<T> copyList(List<T> value, Function<T, T> copy) {
        if (value == null) {
            return null;
        }
        List<T> result = new ArrayList<>(value.size());
        for (T item : value) {
            result.add(copy.apply(item));
        }
        return Collections.unmodifiableList(result);
    }

    public static byte[] copyBytes(byte[] value) {
        return value == null ? null : value.clone();
    }

    private static void checkDepth(int depth) {
        if (depth > MAX_DEPTH) {
            throw new IllegalArgumentException("JSON nesting exceeds " + MAX_DEPTH);
        }
    }

    private static final class RawNumber {
        private final String text;

        RawNumber(String text) {
            this.text = text;
        }

        @Override
        public String toString() {
            return text;
        }

        @Override
        public boolean equals(Object other) {
            return other instanceof RawNumber && text.equals(((RawNumber) other).text);
        }

        @Override
        public int hashCode() {
            return text.hashCode();
        }
    }

    private static final class Parser {
        private final String text;
        private int position;

        Parser(String text) {
            this.text = Objects.requireNonNull(text, "text");
        }

        Object value(int depth) {
            checkDepth(depth);
            whitespace();
            if (position == text.length()) {
                throw invalid();
            }
            switch (text.charAt(position)) {
                case '{': return object(depth);
                case '[': return array(depth);
                case '"': return string();
                case 't': return literal("true", Boolean.TRUE);
                case 'f': return literal("false", Boolean.FALSE);
                case 'n': return literal("null", null);
                default: return number();
            }
        }

        private Map<String, Object> object(int depth) {
            position++;
            Map<String, Object> result = new LinkedHashMap<>();
            whitespace();
            if (!take('}')) {
                do {
                    whitespace();
                    require('"');
                    position--;
                    String key = string();
                    whitespace();
                    require(':');
                    result.put(key, value(depth + 1));
                    whitespace();
                } while (take(','));
                require('}');
            }
            return Collections.unmodifiableMap(result);
        }

        private List<Object> array(int depth) {
            position++;
            List<Object> result = new ArrayList<>();
            whitespace();
            if (!take(']')) {
                do {
                    result.add(value(depth + 1));
                    whitespace();
                } while (take(','));
                require(']');
            }
            return Collections.unmodifiableList(result);
        }

        private String string() {
            require('"');
            StringBuilder result = new StringBuilder();
            while (position < text.length()) {
                char c = text.charAt(position++);
                if (c == '"') {
                    return result.toString();
                }
                if (c < ' ') {
                    throw invalid();
                }
                result.append(c == '\\' ? escape() : c);
            }
            throw invalid();
        }

        private char escape() {
            if (position == text.length()) {
                throw invalid();
            }
            char c = text.charAt(position++);
            switch (c) {
                case '"': case '\\': case '/': return c;
                case 'b': return '\b';
                case 'f': return '\f';
                case 'n': return '\n';
                case 'r': return '\r';
                case 't': return '\t';
                case 'u':
                    int value = 0;
                    for (int i = 0; i < 4; i++) {
                        if (position == text.length()) {
                            throw invalid();
                        }
                        char digit = text.charAt(position++);
                        int hex = digit < 128 ? Character.digit(digit, 16) : -1;
                        if (hex < 0) {
                            throw invalid();
                        }
                        value = value * 16 + hex;
                    }
                    return (char) value;
                default: throw invalid();
            }
        }

        private Object number() {
            int start = position;
            take('-');
            if (!take('0')) {
                digits();
            }
            if (take('.')) {
                digits();
            }
            if (take('e') || take('E')) {
                if (!take('+')) {
                    take('-');
                }
                digits();
            }
            String number = text.substring(start, position);
            try {
                return new BigDecimal(number);
            } catch (NumberFormatException e) {
                return new RawNumber(number);
            }
        }

        private void digits() {
            int start = position;
            while (position < text.length() && text.charAt(position) >= '0' && text.charAt(position) <= '9') {
                position++;
            }
            if (position == start) {
                throw invalid();
            }
        }

        private Object literal(String literal, Object value) {
            if (!text.startsWith(literal, position)) {
                throw invalid();
            }
            position += literal.length();
            return value;
        }

        void whitespace() {
            while (position < text.length()) {
                char c = text.charAt(position);
                if (c != ' ' && c != '\t' && c != '\n' && c != '\r') {
                    break;
                }
                position++;
            }
        }

        private boolean take(char c) {
            if (position < text.length() && text.charAt(position) == c) {
                position++;
                return true;
            }
            return false;
        }

        private void require(char c) {
            if (!take(c)) {
                throw invalid();
            }
        }

        IllegalArgumentException invalid() {
            return new IllegalArgumentException("Invalid JSON at character " + position);
        }
    }
}
