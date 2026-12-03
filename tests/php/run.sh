#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/../.."
work=$(mktemp -d)
server_pid=
cleanup() {
    if [[ -n "$server_pid" ]]; then
        kill "$server_pid" 2>/dev/null || true
        wait "$server_pid" 2>/dev/null || true
    fi
    rm -rf "$work"
}
trap cleanup EXIT

cargo run --locked --bin forge -- generate --input tests/php/openapi.json --target php \
    --php-package example/pets --out "$work/sdk"
find "$work/sdk/src" -name '*.php' -print0 | xargs -0 -n 1 php -l
composer --working-dir="$work/sdk" validate
composer --working-dir="$work/sdk" dump-autoload --strict-psr --optimize

port=$(php -r '$socket = stream_socket_server("tcp://127.0.0.1:0"); echo explode(":", stream_socket_get_name($socket, false))[1];')
php -S "127.0.0.1:$port" tests/php/router.php >"$work/server.log" 2>&1 &
server_pid=$!
for ((attempt = 0; attempt < 50; attempt++)); do
    if php -r 'exit(@fsockopen("127.0.0.1", (int) $argv[1], timeout: 0.1) ? 0 : 1);' "$port"; then
        break
    fi
    sleep 0.1
done
if ! php tests/php/client.php "$work/sdk" "http://127.0.0.1:$port"; then
    cat "$work/server.log" >&2
    exit 1
fi
