use __NAMESPACE__\Upload;

/** @internal */
final class Multipart
{
    /** @return array{string, string} The content type and body. */
    public static function encode(array|\stdClass $body): array
    {
        $parts = [];
        foreach ((array) $body as $name => $value) {
            $name = self::quote((string) $name);
            $values = is_array($value) && array_is_list($value) ? $value : [$value];
            foreach ($values as $item) {
                $part = "Content-Disposition: form-data; name=\"{$name}\"";
                if ($item instanceof Upload) {
                    $filename = self::quote($item->filename);
                    $part .= "; filename=\"{$filename}\"\r\nContent-Type: {$item->contentType}\r\n\r\n{$item->bytes}";
                } elseif (is_scalar($item)) {
                    $part .= "\r\n\r\n" . Codec::text($item);
                } else {
                    $part .= "\r\nContent-Type: application/json\r\n\r\n" . Codec::json($item);
                }
                $parts[] = $part;
            }
        }

        do {
            $boundary = 'forge-' . bin2hex(random_bytes(24));
        } while (self::containsBoundary($parts, $boundary));

        $encoded = '';
        foreach ($parts as $part) {
            $encoded .= "--{$boundary}\r\n{$part}\r\n";
        }

        return ["multipart/form-data; boundary={$boundary}", $encoded . "--{$boundary}--\r\n"];
    }

    private static function quote(string $value): string
    {
        if (preg_match('/[\x00-\x1f\x7f]/', $value)) {
            throw new \InvalidArgumentException('Invalid multipart part name.');
        }

        return addcslashes($value, "\\\"");
    }

    private static function containsBoundary(array $parts, string $boundary): bool
    {
        foreach ($parts as $part) {
            if (str_contains($part, $boundary)) {
                return true;
            }
        }

        return false;
    }
}
