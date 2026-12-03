<?php

declare(strict_types=1);

$path = parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH);
$headers = array_change_key_case(getallheaders());
$bytes = "\x00\xff\r\nforge\x00";
$input = file_get_contents('php://input');
$fail = static function (string $message): never {
    http_response_code(500);
    echo $message;
    exit;
};
$check = static function (bool $ok, string $message) use ($fail): void {
    if (!$ok) {
        $fail($message);
    }
};
$json = static function (mixed $value, string $type = 'application/json'): void {
    header('Content-Type: ' . $type);
    echo json_encode($value, JSON_THROW_ON_ERROR);
};

if ($path === '/v1/health') {
    $check(!isset($headers['authorization']), 'unexpected bearer token on anonymous operation');
    http_response_code(204);
    return;
}

if ($path === '/v1/alternate') {
    if (($headers['authorization'] ?? '') === 'Basic ' . base64_encode('user:secret')) {
        http_response_code(201);
        $json(42);
    } elseif (isset($headers['x-key'])) {
        $check($headers['x-key'] === 'header secret', 'wrong header credential');
        $check(($_GET['api_key'] ?? '') === 'query&secret', 'wrong query credential');
        $check(($_COOKIE['cookie-key'] ?? '') === 'cookie;secret', 'wrong cookie credential');
        header('Content-Type: application/octet-stream');
        http_response_code(202);
        echo $bytes;
    } else {
        $json('anonymous', 'application/problem+json; charset=UTF-8');
    }
    return;
}

$check(($headers['authorization'] ?? '') === 'Bearer secret', 'wrong bearer token');
$check(($headers['x-client'] ?? '') === 'php-loopback', 'missing default header');

if ($path === '/v1/upload') {
    $type = $headers['content-type'] ?? '';
    if ($type === 'application/json') {
        $check($input === 'null', 'wrong explicit null body');
    } elseif ($type === 'application/octet-stream') {
        $check($input === $bytes, 'altered raw request body bytes');
    } elseif ($type === 'application/x-www-form-urlencoded') {
        $check(($_POST['sku'] ?? '') === 'A&B', 'wrong form value');
    } else {
        $check($type === '' && $input === '', 'optional body sent unexpectedly');
    }
    http_response_code(204);
    return;
}

if ($path === '/v1/pets/token/photo') {
    if ($_SERVER['REQUEST_METHOD'] === 'POST') {
        $check(($headers['idempotency-key'] ?? '') === 'key-1234', 'wrong idempotency key');
        $check(str_starts_with($headers['content-type'] ?? '', 'multipart/form-data; boundary='), 'missing boundary');
        $check(($_POST['caption'] ?? '') === 'a caption', 'wrong caption');
        $check(($_FILES['file']['name'] ?? '') === 'photo.png', 'wrong upload filename');
        $check($_FILES['file']['type'] === 'image/png', 'wrong upload media type');
        $check(file_get_contents($_FILES['file']['tmp_name']) === $bytes, 'altered upload bytes');
    }
    header('Content-Type: image/svg+xml');
    header('X-Value: one', false);
    header('X-Value: two', false);
    echo $bytes;
    return;
}

if ($path === '/v1/pets/redirect/photo') {
    http_response_code(307);
    header('Location: /v1/redirect-target');
    return;
}

if ($path === '/v1/redirect-target') {
    $fail('redirect was followed');
}

if ($path === '/v1/pets/error') {
    http_response_code(429);
    header('Retry-After: 15');
    $json(['error' => 'private-body-text']);
    return;
}

if ($path === '/v1/pets/bad-json') {
    header('Content-Type: application/json');
    echo '{invalid';
    return;
}

if ($path === '/v1/pets/wrong-media') {
    header('Content-Type: text/html');
    echo '<html>private body</html>';
    return;
}

$pet = [
    'id' => 42,
    'pet_name' => 'Mittens',
    'format' => 'future-format',
    'status' => 867,
    'selection' => 3,
    'aliases' => ['pdf', 'another-format'],
    'metadata' => (object) [],
    'variant' => ['kind' => 'cat', 'meows' => true],
    'future_data' => ['anything' => true],
];

if ($path === '/v1/pets' && $_SERVER['REQUEST_METHOD'] === 'POST') {
    $request = json_decode($input, false, 512, JSON_THROW_ON_ERROR);
    $check(!property_exists($request, 'id'), 'read-only property sent');
    $check($request->pet_name === 'Mittens' && $request->format === 'svg' && $request->status === 1, 'wrong body');
    $check(property_exists($request, 'nickname') && $request->nickname === null, 'nullable field was lost');
    $check($request->metadata instanceof stdClass, 'empty map sent as an array');
    $pet['nickname'] = null;
    $json($pet, 'application/json; charset=UTF-8');
    return;
}

if ($path === '/v1/pets/a%2Fb%3F%23%25') {
    $query = parse_url($_SERVER['REQUEST_URI'], PHP_URL_QUERY);
    $check($query === 'filter=color,red%2Cblue&tags=A%20B&tags=%2B', 'wrong query serialization');
    $json($pet);
    return;
}

$fail('unexpected route');
