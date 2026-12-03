# C# loopback tests

The tests use a generated .NET 8 SDK and a Kestrel server bound to an ephemeral loopback port. Run these commands from the repository root with the .NET 8 SDK installed:

```sh
work=$(mktemp -d)
cargo run --locked --bin forge -- generate --target csharp --input tests/csharp/sdk.json \
  --out "$work/sdk" --csharp-package Example.Sdk --csharp-namespace Example.Api
dotnet build "$work/sdk/Example.Sdk.csproj" -warnaserror
dotnet test tests/csharp/Loopback.csproj --artifacts-path "$work/artifacts" \
  -p:GeneratedSdkPath="$work/sdk/Example.Sdk.csproj"
```

The generated SDK uses the .NET standard library. The test project restores xUnit and the .NET test runner from NuGet.
