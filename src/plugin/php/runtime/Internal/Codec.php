use __NAMESPACE__\BinaryResponse;
use __NAMESPACE__\UnexpectedResponseException;
use __NAMESPACE__\Upload;

/** @internal */
final class Codec
{
    /** @param string|array $type A generated wire type. */
    public static function decode(mixed $value, string|array $type): mixed
    {
        if (is_array($type)) {
            return match ($type[0]) {
                'list' => self::decodeList($value, $type[1]),
                'map' => self::decodeMap($value, $type[1]),
                'union' => self::decodeUnion($value, $type[1]),
                'tagged' => self::decodeTagged($value, $type),
                default => throw new \LogicException('Unknown generated type.'),
            };
        }

        return match ($type) {
            'mixed' => $value,
            'null' => $value === null ? null : throw self::mismatch(),
            'string' => is_string($value) ? $value : throw self::mismatch(),
            'int' => is_int($value) ? $value : throw self::mismatch(),
            'float' => is_float($value) || is_int($value) ? (float) $value : throw self::mismatch(),
            'bool' => is_bool($value) ? $value : throw self::mismatch(),
            Upload::class => $value instanceof Upload ? $value : throw self::mismatch(),
            default => self::decodeClass($value, $type),
        };
    }

    private static function mismatch(): \UnexpectedValueException
    {
        return new \UnexpectedValueException('The value does not match the SDK type.');
    }

    private static function decodeClass(mixed $value, string $type): object
    {
        if ($value instanceof $type) {
            return $value;
        }
        if (method_exists($type, 'fromArray')) {
            return $type::fromArray(self::object($value));
        }

        return $type::from($value);
    }

    private static function object(mixed $value): array
    {
        if ($value instanceof \stdClass || (is_array($value) && ($value === [] || !array_is_list($value)))) {
            return (array) $value;
        }

        throw self::mismatch();
    }

    private static function decodeList(mixed $value, string|array $element): array
    {
        if (!is_array($value) || !array_is_list($value)) {
            throw self::mismatch();
        }

        return array_map(static fn (mixed $item): mixed => self::decode($item, $element), $value);
    }

    private static function decodeMap(mixed $value, string|array $element): array
    {
        return array_map(static fn (mixed $item): mixed => self::decode($item, $element), self::object($value));
    }

    private static function decodeUnion(mixed $value, array $members): mixed
    {
        foreach ($members as $member) {
            try {
                return self::decode($value, $member);
            } catch (\UnexpectedValueException | \TypeError) {
                continue;
            }
        }

        throw self::mismatch();
    }

    private static function decodeTagged(mixed $value, array $type): mixed
    {
        [, $key, $cases, $fallback] = $type;
        $tag = self::object($value)[$key] ?? null;
        $member = (is_string($tag) || is_int($tag)) ? ($cases[$tag] ?? $fallback) : $fallback;

        return $member === null ? throw self::mismatch() : self::decode($value, $member);
    }

    public static function required(array $data, string $key): mixed
    {
        if (!array_key_exists($key, $data)) {
            throw new \UnexpectedValueException("Missing required field \"{$key}\".");
        }

        return $data[$key];
    }

    /**
     * Encodes nested model values and keeps maps and lists distinct in JSON.
     * @param string|array $type A generated wire type.
     */
    public static function encode(mixed $value, string|array $type, bool $forRequest = true): mixed
    {
        if ($value instanceof Upload || $value === null) {
            return $value;
        }
        if (is_object($value) && method_exists($value, 'toArray')) {
            return (object) $value->toArray($forRequest);
        }
        if ($value instanceof \JsonSerializable) {
            return $value->jsonSerialize();
        }
        if (!is_array($type)) {
            return $value;
        }

        return match ($type[0]) {
            'list' => array_map(static fn (mixed $item): mixed => self::encode($item, $type[1], $forRequest), $value),
            'map' => (object) array_map(
                static fn (mixed $item): mixed => self::encode($item, $type[1], $forRequest),
                (array) $value,
            ),
            'union' => self::encodeUnion($value, $type[1], $forRequest),
            default => $value,
        };
    }

    private static function encodeUnion(mixed $value, array $members, bool $forRequest): mixed
    {
        foreach ($members as $member) {
            try {
                self::decode($value, $member);
                return self::encode($value, $member, $forRequest);
            } catch (\UnexpectedValueException | \TypeError) {
                continue;
            }
        }

        return $value;
    }

    /** @return array{string, string} The content type and body. */
    public static function requestBody(mixed $value, string|array $type, string $media, string $format): array
    {
        $value = self::encode(self::decode($value, $type), $type);

        return match ($format) {
            'json' => [$media, self::json($value)],
            'multipart' => Multipart::encode($value),
            'form' => [$media, self::form($value)],
            'raw' => [$media, $value],
        };
    }

    private static function form(mixed $value): string
    {
        $query = [];
        foreach (self::object($value) as $name => $item) {
            array_push($query, ...Transport::query((string) $name, $item, true));
        }

        return Transport::queryString($query);
    }

    public static function text(mixed $value): string
    {
        return match (true) {
            $value === null => '',
            is_bool($value) => $value ? 'true' : 'false',
            is_int($value), is_float($value), is_string($value) => (string) $value,
            default => throw new \InvalidArgumentException('Expected a scalar HTTP parameter.'),
        };
    }

    public static function json(mixed $value): string
    {
        return json_encode($value, JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES | JSON_PRESERVE_ZERO_FRACTION);
    }

    public static function mediaType(string $value): string
    {
        return strtolower(trim(explode(';', $value, 2)[0]));
    }

    /**
     * @param array<string, string|array|null> $contents A null codec returns raw bytes.
     */
    public static function response(BinaryResponse $response, array $contents): mixed
    {
        if ($contents === []) {
            return null;
        }
        $media = self::mediaType($response->contentType ?? '');
        if (array_key_exists($media, $contents)) {
            $codec = $contents[$media];
        } elseif ($media !== '' && array_key_exists(strtok($media, '/') . '/*', $contents)) {
            $codec = $contents[strtok($media, '/') . '/*'];
        } elseif (array_key_exists('*/*', $contents)) {
            $codec = $contents['*/*'];
        } elseif ($media === '' && count($contents) === 1) {
            $codec = reset($contents);
        } elseif (count(array_filter($contents, static fn (mixed $codec): bool => $codec !== null)) === 0) {
            return $response;
        } else {
            throw new UnexpectedResponseException($response);
        }

        if ($codec === null) {
            return $response;
        }

        try {
            return self::decode(json_decode($response->body, false, 512, JSON_THROW_ON_ERROR), $codec);
        } catch (\JsonException | \UnexpectedValueException | \TypeError) {
            throw new UnexpectedResponseException($response);
        }
    }
}
