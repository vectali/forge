<?php

declare(strict_types=1);

require $argv[1] . '/vendor/autoload.php';

use Example\Pets\ApiException;
use Example\Pets\BasicAuth;
use Example\Pets\BinaryResponse;
use Example\Pets\Client;
use Example\Pets\ClientOptions;
use Example\Pets\Models\Cat;
use Example\Pets\Models\Format;
use Example\Pets\Models\Pet;
use Example\Pets\Models\PetInput;
use Example\Pets\Models\PetsPhotosUploadBody;
use Example\Pets\Models\Status;
use Example\Pets\Omitted;
use Example\Pets\RateLimitException;
use Example\Pets\Requests\PetsCreateRequest;
use Example\Pets\Requests\PetsGetRequest;
use Example\Pets\Requests\PetsPhotosDownloadRequest;
use Example\Pets\Requests\PetsPhotosUploadRequest;
use Example\Pets\Requests\SubmitRequest;
use Example\Pets\UnexpectedResponseException;
use Example\Pets\Upload;

function check(bool $ok, string $message): void
{
    if (!$ok) {
        throw new RuntimeException($message);
    }
}

$base = $argv[2] . '/v1';
$client = new Client(new ClientOptions(
    baseUrl: $base,
    defaultHeaders: ['X-Client' => 'php-loopback'],
    credentials: ['token' => 'secret', 'basic' => new BasicAuth('user', 'secret')],
));
$client->health();
$pet = $client->pets->create(new PetsCreateRequest(body: new PetInput(
    petName: 'Mittens',
    format: Format::from(Format::SVG),
    status: Status::from(Status::VALUE_1),
    variant: new Cat(kind: 'cat', meows: true),
    selection: 4,
    metadata: [],
    nickname: null,
)));

check($pet instanceof Pet, 'Expected a Pet DTO');
check($pet->id === 42 && $pet->petName === 'Mittens', 'Wrong response fields');
check($pet->format->value() === 'future-format' && $pet->status->value() === 867, 'Unknown enum value was lost');
check($pet->aliases[1]->value() === 'another-format', 'Enum list was not hydrated');
check($pet->variant instanceof Cat && $pet->variant->meows, 'Discriminator was not decoded');
check($pet->selection === 3 && $pet->nickname === null && $pet->parent === null, 'Wrong union or optional field');
check(!array_key_exists('future_data', $pet->toArray()), 'Unknown field was not ignored');
$again = Pet::fromArray($pet->toArray() + ['future_data' => true]);
check($again->format->value() === $pet->format->value(), 'Model failed to round-trip');

$pet = $client->pets->get(new PetsGetRequest(petId: 'a/b?#%', tags: ['A B', '+'], filter: ['color' => 'red,blue']));
check($pet->nickname === Omitted::Value, 'Absent nullable field was not distinguished from null');

$bytes = "\x00\xff\r\nforge\x00";
$stream = fopen('php://memory', 'w+');
fwrite($stream, $bytes);
rewind($stream);
$upload = Upload::fromStream($stream, 'photo.png', 'image/png');
fclose($stream);

$binary = $client->pets->photos->upload(new PetsPhotosUploadRequest(
    petId: 'token',
    body: new PetsPhotosUploadBody(file: $upload, caption: 'a caption'),
    idempotencyKey: 'key-1234',
));
check($binary->body === $bytes && $binary->statusCode === 200, 'Binary upload response was altered');
check($binary->contentType === 'image/svg+xml' && $binary->headers['x-value'] === ['one', 'two'], 'Wrong binary headers');
check($client->pets->photos->download(new PetsPhotosDownloadRequest(petId: 'token'))->body === $bytes, 'Download failed');

$client->submit();
$client->submit(new SubmitRequest(body: null));
$client->submit(new SubmitRequest(body: $bytes, contentType: 'application/octet-stream'));
$client->submit(new SubmitRequest(body: ['sku' => 'A&B'], contentType: 'application/x-www-form-urlencoded'));

check($client->alternate() === 42, 'HTTP Basic failed');
$keyClient = new Client(new ClientOptions(baseUrl: $base, credentials: [
    'headerRef' => 'header secret',
    'query' => 'query&secret',
    'cookie' => 'cookie;secret',
]));
$keyResponse = $keyClient->alternate();
check($keyResponse instanceof BinaryResponse && $keyResponse->body === $bytes, 'API keys or wildcard response failed');
check((new Client(new ClientOptions(baseUrl: $base)))->alternate() === 'anonymous', 'Anonymous alternative failed');

try {
    $client->pets->get(new PetsGetRequest(petId: 'error'));
    throw new RuntimeException('Expected rate limit exception');
} catch (RateLimitException $error) {
    check($error->statusCode === 429 && $error->headers['retry-after'] === ['15'], 'Error headers or status were lost');
    check($error->body === '{"error":"private-body-text"}', 'Raw error body was lost');
    check(!str_contains($error->getMessage(), 'private-body-text'), 'Error body leaked to message');
}

try {
    $client->pets->photos->download(new PetsPhotosDownloadRequest(petId: 'redirect'));
    throw new RuntimeException('Expected redirect to be blocked');
} catch (ApiException $error) {
    check($error->statusCode === 307 && $error->headers['location'] === ['/v1/redirect-target'], 'Redirect was followed');
}

foreach (['bad-json', 'wrong-media'] as $problem) {
    try {
        $client->pets->get(new PetsGetRequest(petId: $problem));
        throw new RuntimeException('Expected a response decoding exception');
    } catch (UnexpectedResponseException $error) {
        check($error->statusCode === 200 && $error->body !== '', 'Decoding error lost its raw response');
    }
}

foreach ([
    static fn () => $client->pets->get(new PetsGetRequest(petId: '..')),
    static fn () => new Upload('x', "bad\r\nname"),
    static fn () => new Upload('x', 'safe', "bad\x00type"),
    static fn () => $client->pets->photos->upload(new PetsPhotosUploadRequest(
        petId: 'token',
        body: new PetsPhotosUploadBody(file: $upload),
        idempotencyKey: "bad\r\nheader",
    )),
] as $invalid) {
    try {
        $invalid();
        throw new RuntimeException('Expected invalid request to be rejected');
    } catch (InvalidArgumentException) {
        continue;
    }
}

echo "PHP SDK loopback passed\n";
