final readonly class ClientOptions
{
    /**
     * @param array<string, string> $defaultHeaders
     * @param array<string, string|BasicAuth> $credentials Credentials by OpenAPI security scheme name.
     */
    public function __construct(
        public string $baseUrl = __BASE_URL__,
        public float $timeout = 30.0,
        public array $defaultHeaders = [],
        #[\SensitiveParameter] public array $credentials = [],
    ) {
    }
}
