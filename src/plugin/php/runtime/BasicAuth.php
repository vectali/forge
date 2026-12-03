final readonly class BasicAuth
{
    public function __construct(
        #[\SensitiveParameter] public string $username,
        #[\SensitiveParameter] public string $password,
    ) {
        if (str_contains($username, ':') || preg_match('/[\x00-\x1f\x7f]/', $username . $password)) {
            throw new \InvalidArgumentException('Invalid HTTP Basic credentials.');
        }
    }
}
