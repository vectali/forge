class ApiException extends \RuntimeException
{
    public readonly int $statusCode;
    public readonly string $body;
    /** @var array<string, list<string>> */
    public readonly array $headers;

    final public function __construct(BinaryResponse $response)
    {
        $this->statusCode = $response->statusCode;
        $this->body = $response->body;
        $this->headers = $response->headers;

        parent::__construct("Unexpected HTTP response ({$this->statusCode}).", $this->statusCode);
    }
}
