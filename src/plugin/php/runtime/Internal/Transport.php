use __NAMESPACE__\ApiException;
use __NAMESPACE__\BasicAuth;
use __NAMESPACE__\BinaryResponse;
use __NAMESPACE__\ClientException;
use __NAMESPACE__\ClientOptions;
use __NAMESPACE__\RateLimitException;
use __NAMESPACE__\ServerException;
use __NAMESPACE__\TransportException;

/** @internal */
final readonly class Transport
{
    private string $baseUrl;
    private int $timeoutMs;

    public function __construct(private ClientOptions $options)
    {
        $url = parse_url($options->baseUrl);
        if (!isset($url['host'], $url['scheme']) || !in_array(strtolower($url['scheme']), ['http', 'https'], true)
            || isset($url['user']) || isset($url['pass']) || isset($url['query']) || isset($url['fragment'])
            || preg_match('/[\x00-\x20\x7f\\\\]/', $options->baseUrl)
        ) {
            throw new \InvalidArgumentException('The base URL must be an absolute HTTP or HTTPS URL.');
        }
        if (!is_finite($options->timeout) || $options->timeout <= 0 || $options->timeout > 2147483) {
            throw new \InvalidArgumentException('The HTTP timeout must be a positive number of seconds.');
        }
        $this->baseUrl = rtrim($options->baseUrl, '/');
        $this->timeoutMs = (int) ceil($options->timeout * 1000);
    }

    public static function path(string $template, array $parameters): string
    {
        $encoded = [];
        foreach ($parameters as $name => $value) {
            $part = self::simple($value, rawurlencode(...));
            if ($part === '' || $part === '.' || $part === '..') {
                throw new \InvalidArgumentException('An empty or dot path segment cannot be sent.');
            }
            $encoded['{' . $name . '}'] = $part;
        }

        return strtr($template, $encoded);
    }

    public static function header(mixed $value): string
    {
        return self::simple($value, static fn (string $part): string => $part);
    }

    private static function simple(mixed $value, callable $escape): string
    {
        if (!is_array($value) && !$value instanceof \stdClass) {
            return $escape(Codec::text($value));
        }
        $parts = [];
        $list = is_array($value) && array_is_list($value);
        foreach ($value as $key => $item) {
            if (!$list) {
                $parts[] = $escape((string) $key);
            }
            $parts[] = $escape(Codec::text($item));
        }

        return implode(',', $parts);
    }

    /** @return list<array{string, string}> URL-encoded name and value pairs. */
    public static function query(string $name, mixed $value, bool $explode): array
    {
        $name = rawurlencode($name);
        if (!$explode || (!is_array($value) && !$value instanceof \stdClass)) {
            return [[$name, self::simple($value, rawurlencode(...))]];
        }
        $parts = [];
        $list = is_array($value) && array_is_list($value);
        foreach ($value as $key => $item) {
            $parts[] = [$list ? $name : rawurlencode((string) $key), rawurlencode(Codec::text($item))];
        }

        return $parts;
    }

    /** @param list<array{string, string}> $query */
    public static function queryString(array $query): string
    {
        $pairs = [];
        foreach ($query as [$name, $value]) {
            $pairs[] = $name . '=' . $value;
        }

        return implode('&', $pairs);
    }

    /**
     * @param list<array{string, string}> $query
     * @param array<string, string> $headers
     * @param ?array{string, string} $body The content type and body.
     * @param list<array<string, array{string, string}>> $security
     */
    public function send(
        string $method,
        string $path,
        array $query,
        array $headers,
        ?array $body,
        array $security,
        string $accept = '',
    ): BinaryResponse {
        $headers = array_replace(array_change_key_case($this->options->defaultHeaders), $headers);
        if ($accept !== '') {
            $headers['accept'] ??= $accept;
        }
        if ($body !== null) {
            $headers['content-type'] = $body[0];
        }
        [$headers, $query] = $this->authenticate($headers, $query, $security);

        $lines = [];
        foreach ($headers as $name => $value) {
            if (!preg_match("/^[!#$%&'*+.^_`|~0-9a-z-]+$/iD", $name) || !is_string($value)
                || preg_match('/[\x00-\x1f\x7f]/', $value)
            ) {
                throw new \InvalidArgumentException('Invalid HTTP header.');
            }
            $lines[] = $value === '' ? "{$name};" : "{$name}: {$value}";
        }

        $url = $this->baseUrl . $path;
        if ($query !== []) {
            $url .= '?' . self::queryString($query);
        }
        $responseHeaders = [];
        $curl = curl_init($url);
        if ($curl === false) {
            throw new TransportException('Could not initialize the HTTP transport.');
        }
        $protocols = defined('CURLOPT_PROTOCOLS_STR')
            ? [CURLOPT_PROTOCOLS_STR => 'http,https']
            : [CURLOPT_PROTOCOLS => CURLPROTO_HTTP | CURLPROTO_HTTPS];
        $configured = curl_setopt_array($curl, $protocols + [
            CURLOPT_CUSTOMREQUEST => $method,
            CURLOPT_HTTPHEADER => $lines,
            CURLOPT_NOBODY => $method === 'HEAD',
            CURLOPT_PATH_AS_IS => true,
            CURLOPT_FOLLOWLOCATION => false,
            CURLOPT_TIMEOUT_MS => $this->timeoutMs,
            CURLOPT_RETURNTRANSFER => true,
            CURLOPT_HEADERFUNCTION => static function (\CurlHandle $handle, string $line) use (&$responseHeaders): int {
                if (str_starts_with($line, 'HTTP/')) {
                    $responseHeaders = [];
                } elseif (($colon = strpos($line, ':')) !== false) {
                    $name = strtolower(substr($line, 0, $colon));
                    $responseHeaders[$name][] = trim(substr($line, $colon + 1));
                }

                return strlen($line);
            },
        ]);
        if (!$configured || ($body !== null && !curl_setopt($curl, CURLOPT_POSTFIELDS, $body[1]))) {
            throw new TransportException('Could not configure the HTTP transport.');
        }
        $bytes = curl_exec($curl);
        if ($bytes === false) {
            throw new TransportException('HTTP transport failed.', curl_errno($curl));
        }
        $status = curl_getinfo($curl, CURLINFO_RESPONSE_CODE);
        $response = new BinaryResponse($bytes, $status, $responseHeaders['content-type'][0] ?? null, $responseHeaders);

        if ($status < 200 || $status >= 300) {
            throw match (true) {
                $status === 429 => new RateLimitException($response),
                $status >= 400 && $status < 500 => new ClientException($response),
                $status >= 500 && $status < 600 => new ServerException($response),
                default => new ApiException($response),
            };
        }

        return $response;
    }

    private function authenticate(array $headers, array $query, array $security): array
    {
        if ($security === []) {
            return [$headers, $query];
        }

        foreach ($security as $alternative) {
            $authHeaders = $headers;
            $authQuery = $query;
            $cookies = [];
            foreach ($alternative as $scheme => [$type, $name]) {
                $credential = $this->options->credentials[$scheme] ?? null;
                if ($type === 'basic' && $credential instanceof BasicAuth) {
                    $authHeaders['authorization'] = 'Basic ' . base64_encode($credential->username . ':' . $credential->password);
                    continue;
                }
                if (!is_string($credential) || $credential === '') {
                    continue 2;
                }
                switch ($type) {
                    case 'bearer':
                        $authHeaders['authorization'] = 'Bearer ' . $credential;
                        break;
                    case 'header':
                        $authHeaders[strtolower($name)] = $credential;
                        break;
                    case 'query':
                        $encodedName = rawurlencode($name);
                        $authQuery = array_values(array_filter($authQuery, static fn (array $pair): bool => $pair[0] !== $encodedName));
                        $authQuery[] = [$encodedName, rawurlencode($credential)];
                        break;
                    case 'cookie':
                        $cookies[] = rawurlencode($name) . '=' . rawurlencode($credential);
                        break;
                    default:
                        continue 3;
                }
            }
            if ($cookies !== []) {
                $authHeaders['cookie'] = implode('; ', $cookies)
                    . (isset($authHeaders['cookie']) ? '; ' . $authHeaders['cookie'] : '');
            }

            return [$authHeaders, $authQuery];
        }

        throw new \InvalidArgumentException('No supported credentials match this operation.');
    }
}
