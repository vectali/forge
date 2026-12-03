final readonly class Upload
{
    public function __construct(
        public string $bytes,
        public string $filename,
        public string $contentType = 'application/octet-stream',
    ) {
        if ($filename === '' || $contentType === '' || preg_match('/[\x00-\x1f\x7f]/', $filename . $contentType)) {
            throw new \InvalidArgumentException('Invalid multipart upload metadata.');
        }
    }

    /** @param resource $stream A readable stream, starting at its current position. */
    public static function fromStream(
        mixed $stream,
        string $filename,
        string $contentType = 'application/octet-stream',
    ): self {
        if (!is_resource($stream) || get_resource_type($stream) !== 'stream') {
            throw new \InvalidArgumentException('Expected an upload stream.');
        }
        $bytes = stream_get_contents($stream);
        if ($bytes === false) {
            throw new \RuntimeException('Could not read the upload stream.');
        }

        return new self($bytes, $filename, $contentType);
    }
}
