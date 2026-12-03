# Forge

Forge is a schema-first OpenAPI code generation and surface tooling framework. It provides a plugin-based architecture for resolving OpenAPI 3.x specifications, applying JSONPath-based overlays, and generating typed SDKs, CLI interfaces, runtime helpers, and documentation.

Forge generates SDKs for TypeScript, Go, Python, C#, PHP, Ruby, and Java. It also generates MCP
tools and Cap'n Web servers. See the [target reference](packages/docs/src/content/docs/targets/overview.mdx)
for the available targets and their options.

## Documentation

The guides and reference for Forge, its model and its plugins are in the
[Forge documentation source](https://github.com/cloudflare/forge/tree/main/packages/docs/src/content/docs).
Start with [About Forge](https://github.com/cloudflare/forge/blob/main/packages/docs/src/content/docs/start/about.mdx)
and [Get started](https://github.com/cloudflare/forge/blob/main/packages/docs/src/content/docs/start/get-started.mdx).

## Generate a Go SDK

Generate a Go 1.23 module from a prepared OpenAPI document:

```sh
forge generate --input openapi.json --target go --go-module example.com/sdk --out sdk
```

See the [Go target reference](packages/docs/src/content/docs/targets/go.mdx) for client options, JSON models, multipart uploads, and binary responses.

## Rust library

Forge's Rust package is named `cloudflare-forge`. Registry publishing is currently paused. Depend
on the repository and rename the package to `forge` so Rust code imports its API through `forge::`:

```toml
[dependencies.forge]
package = "cloudflare-forge"
git = "https://github.com/cloudflare/forge"
default-features = false
```

The default `cli` feature also builds the `forge` command. Enable `wasm` to run WebAssembly plugins
from a Rust host. The [Rust API reference](https://github.com/cloudflare/forge/blob/main/packages/docs/src/content/docs/reference/rust-api.mdx)
lists the public model and plugin interfaces.

## License

Apache-2.0 © Cloudflare, Inc.
