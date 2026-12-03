"""Generate the test SDK with Forge and exercise it over localhost HTTP."""

import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from dataclasses import FrozenInstanceError, is_dataclass
from email import policy
from email.parser import BytesParser
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread
from typing import get_type_hints
from urllib.parse import parse_qs, urlsplit

HERE = Path(__file__).resolve().parent
BINARY = b"\x00\xff\xfe\r\n<svg>\x00"
PET = {"id": 9007199254740993, "name": None, "status": "adopted"}


class Handler(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass

    def send(self, status, data=b"", content_type=None, **headers):
        self.send_response(status)
        if content_type:
            self.send_header("Content-Type", content_type)
        for key, value in headers.items():
            self.send_header(key.replace("_", "-"), value)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def json(self, status, value, **headers):
        self.send(status, json.dumps(value).encode(), "application/json", **headers)

    def dispatch(self):
        target = urlsplit(self.path)
        path = target.path.removeprefix("/v1")
        data = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        self.server.requests.append((self.command, target, self.headers, data))
        if path == "/health":
            self.send(204)
        elif path == "/admin":
            self.json(202, "allowed")
        elif path == "/patch" or path == "/raw":
            self.send(204)
        elif path == "/fail":
            if self.headers.get("X-Test") == "invalid-json":
                self.send(200, b"broken", "application/json", X_Request_Id="bad")
            elif self.headers.get("X-Test") == "wrong-schema":
                self.json(200, {"unexpected": True})
            else:
                self.json(
                    429, {"message": "slow down"}, Retry_After="3", X_Request_Id="r1"
                )
        elif path == "/redirect":
            self.send(307, b"redirect", Location="/v1/health")
        elif path == "/pets":
            if self.headers.get("X-Test") == "partial":
                self.json(206, {"dog": PET})
            else:
                self.json(200, [PET])
        elif path.endswith("/attachments"):
            if self.command == "POST":
                self.json(201, {"id": 42, "kind": "stored", "futureField": 1})
            else:
                format = parse_qs(target.query)["format"][0]
                content_types = {
                    "svg": "image/svg+xml",
                    "pdf": "application/pdf",
                    "raw": "application/octet-stream",
                }
                if format == "json":
                    self.json(200, {"url": "https://example.test/a", "kind": "remote", "id": 42})
                else:
                    self.send(
                        200, BINARY, content_types[format], X_Request_Id="download"
                    )
        else:
            self.json(200, {
                **PET,
                "extra-wire-property": True,
                "tag-code": 123,
                "parent": {**PET, "name": "Parent", "futureField": 1},
                "litterMates": [{**PET, "name": "Sibling", "futureField": 2}],
            })

    do_GET = dispatch
    do_POST = dispatch
    do_PATCH = dispatch


class SDKTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        output = Path(temp.name)
        forge = os.environ.get("FORGE_BIN", str(HERE.parents[3] / "target/debug/forge"))
        subprocess.run(
            [
                forge,
                "generate",
                "--input",
                HERE / "pet-store.json",
                "--target",
                "python",
                "--out",
                output,
            ],
            check=True,
        )
        sys.path.insert(0, str(output / "src"))
        cls.addClassCleanup(sys.path.pop, 0)
        import pet_store

        cls.sdk = pet_store
        server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        server.requests = []
        server_thread = Thread(target=server.serve_forever, daemon=True)
        server_thread.start()
        cls.addClassCleanup(server_thread.join)
        cls.addClassCleanup(server.server_close)
        cls.addClassCleanup(server.shutdown)
        cls.server = server
        cls.base_url = f"http://127.0.0.1:{server.server_port}/v1/"
        cls.client = pet_store.Client(base_url=cls.base_url, token="example", timeout=3)

    def setUp(self):
        self.server.requests.clear()

    def test_json_path_query_and_headers(self):
        models = self.sdk.models
        result = self.client.pets.update(
            pet_id="dog/a b?",
            body=models.PetInput(
                name=None, status="available", display_name="Fluffy", code_note=None,
                class_="mammal", from_="shelter", from_dict_2="original value",
                parent=models.PetInput(name="Parent", status="pending"),
                litter_mates=[models.PetInput(name="Sibling", status="available")],
            ),
            is_active=False,
            filter=["a,b", "c&d"],
            limit=[1, 2],
            idempotency_key="key-1",
            headers={"X-Test": "extra"},
        )
        self.assertIsInstance(result, models.Pet)
        self.assertEqual(result.id, PET["id"])
        self.assertIsNone(result.name)
        self.assertIsNone(result.display_name)
        self.assertEqual(result.status, "adopted")
        self.assertEqual(result.tag_code, 123)
        self.assertEqual(result.parent.name, "Parent")
        self.assertEqual(result.litter_mates[0].name, "Sibling")
        wire = result.to_dict()
        self.assertNotIn("extra-wire-property", wire)
        self.assertNotIn("futureField", wire["parent"])
        self.assertNotIn("futureField", wire["litterMates"][0])
        verb, target, headers, body = self.server.requests[0]
        self.assertEqual(verb, "PATCH")
        self.assertEqual(target.path, "/v1/pets/dog%2Fa%20b%3F")
        self.assertEqual(
            parse_qs(target.query),
            {"is active": ["false"], "filter": ["a,b", "c&d"], "limit": ["1,2"]},
        )
        self.assertEqual(headers["Authorization"], "Bearer example")
        self.assertEqual(headers["Idempotency-Key"], "key-1")
        self.assertEqual(headers["X-Test"], "extra")
        self.assertEqual(headers["Content-Type"], "application/json")
        self.assertEqual(
            json.loads(body),
            {
                "name": None, "status": "available", "display-name": "Fluffy", "codeNote": None,
                "class": "mammal", "from": "shelter", "fromDict": "original value",
                "parent": {"name": "Parent", "status": "pending"},
                "litterMates": [{"name": "Sibling", "status": "available"}],
            },
        )

    def test_collection_responses_by_status(self):
        pets = self.client.pets.list()
        self.assertEqual(pets[0].id, PET["id"])
        pets_by_name = self.client.pets.list(headers={"X-Test": "partial"})
        self.assertEqual(pets_by_name["dog"].status, "adopted")

    def test_dot_segment_path(self):
        for value, escaped in [(".", "%2E"), ("..", "%2E%2E")]:
            self.client.pets.attachments.download(pet_id=value, format="svg")
            self.assertEqual(
                self.server.requests[-1][1].path, f"/v1/pets/{escaped}/attachments"
            )

    def test_multipart(self):
        models = self.sdk.models
        stream = io.BytesIO(b"skip" + BINARY)
        stream.seek(4)
        result = self.client.pets.attachments.upload(
            pet_id="pet",
            body=models.PetsAttachmentsUploadBody(
                file=self.sdk.Upload(stream, 'file"1.svg', "image/svg+xml"),
                files=[
                    self.sdk.Upload(b"first", "a.txt", "text/plain"),
                    self.sdk.Upload(b"second", "b.txt"),
                ],
                metadata=models.MetadataInput(
                    title="demo", score=2.5, additional_properties={"favorite": True}
                ),
                display_caption="café",
            ),
        )
        self.assertEqual(result.id, 42)
        self.assertEqual(result.to_dict(), {"id": 42, "kind": "stored"})
        _, _, headers, data = self.server.requests[0]
        self.assertEqual(headers["Authorization"], "Bearer example")
        message = BytesParser(policy=policy.default).parsebytes(
            b"Content-Type: " + headers["Content-Type"].encode() + b"\r\n\r\n" + data
        )
        parts = list(message.iter_parts())
        self.assertEqual(
            [part.get_param("name", header="Content-Disposition") for part in parts],
            ["displayCaption", "file", "files", "files", "metadata"],
        )
        self.assertEqual(parts[0].get_payload(decode=True).decode(), "café")
        self.assertEqual(parts[1].get_filename(), 'file"1.svg')
        self.assertEqual(parts[1].get_content_type(), "image/svg+xml")
        self.assertEqual(parts[1].get_payload(decode=True), BINARY)
        self.assertEqual(parts[2].get_payload(decode=True), b"first")
        self.assertEqual(parts[3].get_payload(decode=True), b"second")
        self.assertEqual(parts[4].get_content_type(), "application/json")
        self.assertEqual(
            json.loads(parts[4].get_payload(decode=True)),
            {"title": "demo", "score": 2.5, "favorite": True},
        )
        self.assertFalse(stream.closed)

    def test_multipart_header_injection(self):
        with self.assertRaises(ValueError):
            self.client.pets.attachments.upload(
                pet_id="pet",
                body=self.sdk.models.PetsAttachmentsUploadBody(
                    file=self.sdk.Upload(b"x", "bad\r\nHeader: value"),
                    files=[],
                    metadata=self.sdk.models.MetadataInput(title="demo"),
                ),
            )
        self.assertEqual(self.server.requests, [])

    def test_negotiated_download(self):
        for format, media in [
            ("svg", "image/svg+xml"),
            ("pdf", "application/pdf"),
            ("raw", "application/octet-stream"),
        ]:
            with self.subTest(format=format):
                result = self.client.pets.attachments.download(
                    pet_id="pet", format=format
                )
                self.assertIsInstance(result, self.sdk.BinaryResponse)
                self.assertEqual(result.data, BINARY)
                self.assertEqual(result.content_type, media)
                self.assertEqual(result.status_code, 200)
                self.assertEqual(result.headers["x-request-id"], "download")
        result = self.client.pets.attachments.download(pet_id="pet", format="json")
        self.assertIsInstance(result, self.sdk.models.AttachmentVariant2)
        self.assertEqual(result.url, "https://example.test/a")
        self.assertNotIn("id", result.to_dict())
        self.assertIn("image/svg+xml", self.server.requests[0][2]["Accept"])

    def test_security_overrides_and_alternatives(self):
        self.assertIsNone(self.client.health())
        self.assertNotIn("Authorization", self.server.requests[-1][2])
        client = self.sdk.Client(
            base_url=self.base_url,
            api_keys={"key-header": "h", "key-query": "p+%"},
            headers={"X-Common": "value"},
        )
        self.assertEqual(client.admin.get(), "allowed")
        _, target, headers, _ = self.server.requests[-1]
        self.assertEqual(headers["X-API-Key"], "h")
        self.assertEqual(headers["X-Common"], "value")
        self.assertEqual(parse_qs(target.query), {"access key": ["p+%"]})
        self.assertEqual(self.client.admin.get(), "allowed")
        self.assertEqual(self.server.requests[-1][2]["Authorization"], "Bearer example")
        self.assertNotIn("X-API-Key", self.server.requests[-1][2])
        incomplete = self.sdk.Client(
            base_url=self.base_url, api_keys={"key-header": "h"}
        )
        with self.assertRaises(self.sdk.MissingCredentialsError):
            incomplete.admin.get()
        self.assertEqual(len(self.server.requests), 3)
        self.assertIsNone(incomplete.patch())
        self.assertNotIn("Authorization", self.server.requests[-1][2])
        self.assertEqual(self.server.requests[-1][3], b"")

    def test_explicit_null_and_raw_request(self):
        self.assertIsNone(self.client.patch(body=None))
        _, _, headers, data = self.server.requests[-1]
        self.assertEqual(headers["Content-Type"], "application/merge-patch+json")
        self.assertEqual(data, b"null")
        self.assertIsNone(
            self.client.raw(body=BINARY, content_type="application/octet-stream")
        )
        self.assertEqual(self.server.requests[-1][3], BINARY)
        self.assertIsNone(self.client.raw(body=1))
        self.assertEqual(self.server.requests[-1][3], b"1")

    def test_api_errors_and_redirects(self):
        with self.assertRaises(self.sdk.RateLimitError) as error:
            self.client.fail()
        response = error.exception
        self.assertIsInstance(response, self.sdk.APIError)
        self.assertEqual(response.status_code, 429)
        self.assertEqual(response.headers["retry-after"], "3")
        self.assertEqual(response.headers["x-request-id"], "r1")
        self.assertEqual(response.json(), {"message": "slow down"})
        with self.assertRaises(self.sdk.RedirectError) as redirect:
            self.client.redirect()
        self.assertEqual(redirect.exception.status_code, 307)
        self.assertEqual(redirect.exception.headers["Location"], "/v1/health")
        self.assertEqual(redirect.exception.body, b"redirect")
        self.assertEqual(len(self.server.requests), 2)
        with self.assertRaises(self.sdk.UnexpectedResponseError) as invalid:
            self.client.fail(headers={"x-test": "invalid-json"})
        self.assertEqual(invalid.exception.status_code, 200)
        self.assertEqual(invalid.exception.body, b"broken")
        with self.assertRaises(self.sdk.UnexpectedResponseError) as malformed:
            self.client.fail(headers={"x-test": "wrong-schema"})
        self.assertEqual(malformed.exception.json(), {"unexpected": True})

    def test_runtime_types(self):
        models = self.sdk.models
        pet = models.Pet.from_dict(PET)
        self.assertTrue(is_dataclass(pet))
        with self.assertRaises(FrozenInstanceError):
            pet.name = "Changed"
        request = models.PetInput.from_dict({"name": None, "status": "available"})
        self.assertIs(request.display_name, self.sdk.UNSET)
        self.assertEqual(
            request.to_dict(), {"name": None, "status": "available"}
        )
        metadata = models.Metadata.from_dict({"title": "demo", "favorite": True, "unknown": []})
        self.assertEqual(metadata.additional_properties, {"favorite": True})
        self.assertEqual(
            get_type_hints(models.Pet, include_extras=True)["name"],
            str | None,
        )
        self.assertEqual(
            get_type_hints(self.client.pets.update)["body"], models.PetInput
        )
        get_type_hints(self.client.pets.attachments.download)
        self.assertIn("id", get_type_hints(models.Pet))
        self.assertTrue(Path(self.sdk.__file__).with_name("py.typed").exists())
