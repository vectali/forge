final readonly class BinaryResponse
{
    /** @param array<string, list<string>> $headers Lowercase response header names. */
    public function __construct(
        public string $body,
        public int $statusCode,
        public ?string $contentType,
        public array $headers,
    ) {
    }
}
