//! Runs the `forge` command.

use std::io::Write;
use std::process::{Command, Output, Stdio};

/// A document with one method, `a.get`.
const SPEC: &str = r#"{
  "openapi": "3.0.3",
  "info": {"title": "t", "version": "1"},
  "paths": {
    "/a": {
      "get": {
        "x-forge-group-name": ["a"],
        "x-forge-method-name": "get",
        "responses": {"200": {"description": "ok"}}
      }
    }
  }
}"#;

/// Runs `forge generate` with `args`, writing `stdin` to it.
fn generate(args: &[&str], stdin: &str) -> Output {
    forge("generate", args, stdin)
}

/// Runs `forge inspect` with `args`, writing `stdin` to it.
fn inspect(args: &[&str], stdin: &str) -> Output {
    forge("inspect", args, stdin)
}

/// Runs the `forge` subcommand `command` with `args`, writing `stdin` to it.
fn forge(command: &str, args: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_forge"))
        .arg(command)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

/// Returns the standard error of `out`, and panics if `forge` succeeded.
#[track_caller]
fn failure(out: Output) -> String {
    assert!(!out.status.success(), "forge succeeded");
    String::from_utf8(out.stderr).unwrap()
}

#[test]
fn flags_are_required() {
    let err = failure(generate(&["--input", "-"], SPEC));
    assert!(err.contains("--target <TARGET>"), "{err}");
    assert!(err.contains("--out <OUT>"), "{err}");
}

#[test]
fn unknown_target() {
    let err = failure(generate(&["--input", "-", "--target", "unknown", "--out", "sdk"], SPEC));
    assert!(err.contains("invalid value 'unknown'"), "{err}");
    assert!(err.contains("possible values: ts, go, capnweb"), "{err}");
}

#[test]
fn missing_spec() {
    let err = failure(generate(
        &["--input", "missing.json", "--target", "ts", "--out", "sdk"],
        "",
    ));
    assert!(err.starts_with("forge: missing.json: "), "{err}");
}

#[test]
fn invalid_spec() {
    let err = failure(generate(&["--input", "-", "--target", "ts", "--out", "sdk"], "{"));
    assert!(err.starts_with("forge: -: "), "{err}");
}

#[test]
fn ts() {
    let out = std::env::temp_dir().join(format!("forge-cli-ts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let result = generate(
        &["--input", "-", "--target", "ts", "--out", out.to_str().unwrap()],
        SPEC,
    );
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    for name in [
        "index.ts",
        "client.ts",
        "a/index.ts",
        "a/client.ts",
        "_/index.ts",
        "_/hooks/envelope.ts",
    ] {
        assert!(out.join(name).is_file(), "{name} is missing");
    }
    let client = std::fs::read_to_string(out.join("a/client.ts")).unwrap();
    assert!(
        client.contains("get(request?: GetRequest, options?: RequestOptions): Promise<GetResponse>;"),
        "{client}"
    );
    std::fs::remove_dir_all(&out).unwrap();
}

#[test]
fn go() {
    let out = std::env::temp_dir().join(format!("forge-cli-go-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let result = generate(
        &[
            "--input",
            "-",
            "--target",
            "go",
            "--go-module",
            "example.com/pets",
            "--go-package",
            "pets",
            "--out",
            out.to_str().unwrap(),
        ],
        SPEC,
    );
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert_eq!(
        std::fs::read_to_string(out.join("go.mod")).unwrap(),
        "module example.com/pets\n\ngo 1.23.0\n"
    );
    let service = std::fs::read_to_string(out.join("resource_a_service.go")).unwrap();
    assert!(service.contains("package pets\n"), "{service}");
    assert!(
        service.contains("func (c *AService) Get(ctx context.Context) error"),
        "{service}"
    );
    std::fs::remove_dir_all(&out).unwrap();
}

#[test]
fn python() {
    let out = std::env::temp_dir().join(format!("forge-cli-python-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let result = generate(
        &["--input", "-", "--target", "python", "--out", out.to_str().unwrap()],
        SPEC,
    );
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    for name in [
        "pyproject.toml",
        "src/t/__init__.py",
        "src/t/_client.py",
        "src/t/models.py",
        "src/t/py.typed",
    ] {
        assert!(out.join(name).is_file(), "{name} is missing");
    }
    let client = std::fs::read_to_string(out.join("src/t/_client.py")).unwrap();
    assert!(client.contains("self.a = A(self._transport)"), "{client}");
    assert!(client.contains("def get("), "{client}");
    std::fs::remove_dir_all(&out).unwrap();
}

#[test]
fn capnweb() {
    let out = std::env::temp_dir().join(format!("forge-cli-capnweb-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let result = generate(
        &["--input", "-", "--target", "capnweb", "--out", out.to_str().unwrap()],
        SPEC,
    );
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    for name in ["index.ts", "options.ts", "server.ts", "a/index.ts", "a/server.ts"] {
        assert!(out.join(name).is_file(), "{name} is missing");
    }
    let server = std::fs::read_to_string(out.join("a/server.ts")).unwrap();
    assert!(
        server.contains("get(request?: GetRequest, options?: Options): Promise<GetResponse> {"),
        "{server}"
    );
    std::fs::remove_dir_all(&out).unwrap();
}

/// The short form `-i` is an alias for `--input`.
#[test]
fn short_input_flag() {
    let out = std::env::temp_dir().join(format!("forge-cli-i-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let result = generate(&["-i", "-", "--target", "ts", "--out", out.to_str().unwrap()], SPEC);
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(out.join("index.ts").is_file());
    std::fs::remove_dir_all(&out).unwrap();
}

/// The positional spec still works, with a deprecation warning on stderr.
#[test]
fn positional_spec_is_deprecated_but_still_works() {
    let out = std::env::temp_dir().join(format!("forge-cli-positional-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let result = generate(&["-", "--target", "ts", "--out", out.to_str().unwrap()], SPEC);
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert!(
        stderr.contains("positional") && stderr.contains("deprecated") && stderr.contains("--input"),
        "{stderr}"
    );
    assert!(out.join("index.ts").is_file());
    std::fs::remove_dir_all(&out).unwrap();
}

/// Passing both `--input` and the positional spec is an error.
#[test]
fn input_and_positional_conflict() {
    let err = failure(generate(
        &["other.json", "--input", "-", "--target", "ts", "--out", "sdk"],
        SPEC,
    ));
    assert!(err.contains("cannot be used"), "{err}");
}

/// `forge` with no arguments prints the top-level help on stdout and exits
/// successfully, so it reads cleanly in a pager or pipeline. Every other
/// invalid invocation keeps the usual stderr-and-exit-2 shape.
#[test]
fn no_arguments_print_help_on_stdout_with_exit_zero() {
    let out = Command::new(env!("CARGO_BIN_EXE_forge")).output().unwrap();

    assert!(out.status.success(), "status: {:?}", out.status);
    assert_eq!(out.status.code(), Some(0));
    assert!(
        out.stderr.is_empty(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("Usage: forge [OPTIONS] <COMMAND>"), "{stdout}");
    assert!(stdout.contains("generate"), "{stdout}");
    assert!(stdout.contains("normalize"), "{stdout}");
    assert!(stdout.contains("inspect"), "{stdout}");
}

/// An unknown subcommand still errors on stderr with status 2, so scripts
/// that watch exit codes keep catching bad invocations.
#[test]
fn an_unknown_subcommand_errors_on_stderr_with_exit_two() {
    let out = Command::new(env!("CARGO_BIN_EXE_forge"))
        .arg("not-a-command")
        .output()
        .unwrap();

    assert_eq!(
        out.status.code(),
        Some(2),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.stdout.is_empty(),
        "stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("unrecognized subcommand 'not-a-command'"), "{stderr}");
}

#[test]
fn inspect_methods() {
    let spec = r#"{
      "openapi": "3.0.3",
      "info": {"title": "t", "version": "1"},
      "paths": {
        "/zones/{zone_id}/dns_records": {
          "get": {
            "x-forge-group-name": "dns.records",
            "x-forge-method-name": "listRecords",
            "x-forge-availability": "beta",
            "responses": {"200": {"description": "ok"}}
          },
          "post": {
            "operationId": "dns.records.create",
            "x-forge-hidden": true,
            "deprecated": true,
            "responses": {"200": {"description": "ok"}}
          },
          "put": {
            "operationId": "dns.records.skipped",
            "x-forge-skip": true,
            "responses": {"200": {"description": "ok"}}
          }
        },
        "/user": {
          "get": {
            "operationId": "getUser",
            "responses": {"200": {"description": "ok"}}
          }
        }
      }
    }"#;
    let out = inspect(&["methods", "-"], spec);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let methods: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        methods,
        serde_json::json!([
            {
                "group": [],
                "name": "get-user",
                "method": "GET",
                "path": "/user",
                "hidden": false,
                "deprecated": false,
                "availability": null
            },
            {
                "group": ["dns", "records"],
                "name": "create",
                "method": "POST",
                "path": "/zones/{zone_id}/dns_records",
                "hidden": true,
                "deprecated": true,
                "availability": null
            },
            {
                "group": ["dns", "records"],
                "name": "list-records",
                "method": "GET",
                "path": "/zones/{zone_id}/dns_records",
                "hidden": false,
                "deprecated": false,
                "availability": "beta"
            }
        ])
    );
}

#[test]
fn inspect_methods_of_an_invalid_document() {
    let spec = r#"{
      "openapi": "3.0.3",
      "info": {"title": "t", "version": "1"},
      "paths": {
        "/a": {
          "get": {
            "operationId": "a.get",
            "responses": {"200": {"description": "ok"}}
          },
          "post": {
            "operationId": "a.get",
            "responses": {"200": {"description": "ok"}}
          }
        }
      }
    }"#;
    let err = failure(inspect(&["methods", "-"], spec));
    assert!(err.contains("in the same group"), "{err}");
}

#[test]
fn csharp() {
    let out = std::env::temp_dir().join(format!("forge-cli-csharp-{}", std::process::id()));
    let result = generate(
        &[
            "--input",
            "-",
            "--target",
            "csharp",
            "--out",
            out.to_str().unwrap(),
            "--csharp-package",
            "Example.Sdk",
            "--csharp-namespace",
            "Example.Api",
        ],
        SPEC,
    );
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(out.join("Example.Sdk.csproj").is_file());
    let source = std::fs::read_to_string(out.join("Resources/AClient.cs")).unwrap();
    assert!(source.contains("namespace Example.Api;"));
    assert!(source.contains("GetAsync(AGetRequest? request = null, CancellationToken cancellationToken = default)"));
    std::fs::remove_dir_all(out).unwrap();

    let err = failure(generate(
        &[
            "--input",
            "-",
            "--target",
            "ts",
            "--out",
            "sdk",
            "--csharp-package",
            "Example.Sdk",
        ],
        SPEC,
    ));
    assert!(err.contains("C# options require --target csharp"), "{err}");
}

#[test]
fn php() {
    let out = std::env::temp_dir().join(format!("forge-cli-php-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let output = out.to_str().unwrap();
    let result = generate(
        &[
            "--input",
            "-",
            "--target",
            "php",
            "--php-package",
            "test/pets",
            "--php-namespace",
            "Example\\Pets",
            "--out",
            output,
        ],
        SPEC,
    );
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let composer = std::fs::read_to_string(out.join("composer.json")).unwrap();
    let composer: serde_json::Value = serde_json::from_str(&composer).unwrap();
    assert_eq!(composer["name"], "test/pets");
    assert_eq!(composer["autoload"]["psr-4"]["Example\\Pets\\"], "src/");
    assert!(out.join("src/Requests/AGetRequest.php").is_file());
    assert!(out.join("src/Resources/AResource.php").is_file());
    std::fs::remove_dir_all(&out).unwrap();

    let err = failure(generate(
        &[
            "--input",
            "-",
            "--target",
            "ts",
            "--php-package",
            "test/pets",
            "--out",
            output,
        ],
        SPEC,
    ));
    assert!(err.contains("require --target php"), "{err}");
    assert!(!out.exists());
}

#[test]
fn ruby() {
    let out = std::env::temp_dir().join(format!("forge-cli-ruby-{}", std::process::id()));
    let result = generate(
        &[
            "--input",
            "-",
            "--target",
            "ruby",
            "--ruby-gem",
            "example-sdk",
            "--ruby-module",
            "ExampleSDK",
            "--out",
            out.to_str().unwrap(),
        ],
        SPEC,
    );
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    for name in [
        "example-sdk.gemspec",
        "lib/example-sdk.rb",
        "lib/example-sdk/client.rb",
        "lib/example-sdk/requests/a_get_request.rb",
    ] {
        assert!(out.join(name).is_file(), "{name} is missing");
    }
    let client = std::fs::read_to_string(out.join("lib/example-sdk/client.rb")).unwrap();
    assert!(client.contains("module ExampleSDK"), "{client}");
    std::fs::remove_dir_all(&out).unwrap();
}

#[test]
fn ruby_options_require_the_ruby_target() {
    let error = failure(generate(
        &[
            "--input",
            "-",
            "--target",
            "ts",
            "--ruby-gem",
            "example",
            "--out",
            "sdk",
        ],
        SPEC,
    ));
    assert!(error.contains("require --target ruby"), "{error}");
}

#[test]
fn java() {
    let out = std::env::temp_dir().join(format!("forge-cli-java-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let common = [
        "--input",
        "-",
        "--out",
        out.to_str().unwrap(),
        "--java-package",
        "test.sdk",
    ];
    let result = generate(
        &[
            common.as_slice(),
            &[
                "--target",
                "java",
                "--java-group",
                "test",
                "--java-artifact",
                "test-sdk",
            ],
        ]
        .concat(),
        SPEC,
    );
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let pom = std::fs::read_to_string(out.join("pom.xml")).unwrap();
    assert!(pom.contains("<artifactId>test-sdk</artifactId>"));
    assert!(out.join("src/main/java/test/sdk/Client.java").is_file());
    assert!(out.join("src/main/java/test/sdk/requests/AGetRequest.java").is_file());
    std::fs::remove_dir_all(&out).unwrap();

    let err = failure(generate(&[common.as_slice(), &["--target", "ts"]].concat(), SPEC));
    assert!(err.contains("Java options require --target java"), "{err}");
    assert!(!out.exists());
}

#[test]
fn ts_multipart_and_binary() {
    let spec = r##"{
      "openapi": "3.0.3",
      "info": {"title": "files", "version": "1"},
      "paths": {
        "/upload/{id}": {
          "post": {
            "operationId": "upload",
            "parameters": [{"name": "id", "in": "path", "required": true, "schema": {"type": "string"}}],
            "requestBody": {
              "required": true,
              "content": {"multipart/form-data": {"schema": {
                "type": "object",
                "required": ["image_file"],
                "properties": {"image_file": {"type": "string", "format": "binary"}}
              }}}
            },
            "responses": {"200": {
              "description": "Uploaded",
              "content": {"application/json": {"schema": {"type": "string"}}}
            }}
          }
        },
        "/download": {
          "get": {
            "operationId": "download",
            "responses": {
              "200": {
                "description": "Bytes",
                "content": {"application/pdf": {"schema": {"$ref": "#/components/schemas/File"}}}
              },
              "202": {"description": "Accepted with no content"},
              "204": {"description": "No content"}
            }
          }
        },
        "/mixed": {
          "get": {
            "operationId": "mixed",
            "responses": {
              "200": {
                "description": "JSON",
                "content": {"application/json": {"schema": {"type": "string"}}}
              },
              "201": {
                "description": "File",
                "content": {"application/pdf": {"schema": {"type": "string", "format": "binary"}}}
              }
            }
          }
        }
      },
      "components": {
        "schemas": {
          "File": {"type": "string", "format": "binary"}
        }
      }
    }"##;
    let out = std::env::temp_dir().join(format!("forge-cli-ts-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let result = generate(
        &["--input", "-", "--target", "ts", "--out", out.to_str().unwrap()],
        spec,
    );
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let client = std::fs::read_to_string(out.join("client.ts")).unwrap();
    assert!(client.contains("body: FormData;"), "{client}");
    assert!(client.contains("id: string;"), "{client}");
    assert!(client.contains("contentType: \"multipart/form-data\""), "{client}");
    assert!(
        client.contains("DownloadResponse = Uint8Array | undefined;"),
        "{client}"
    );
    assert!(client.contains("responseType: \"bytes\""), "{client}");
    assert!(
        client.contains(r#"binaryResponses: { "200": true, "202": false, "204": false }"#),
        "{client}"
    );
    assert!(!client.contains("mixed("), "{client}");
    std::fs::remove_dir_all(out).unwrap();
}
