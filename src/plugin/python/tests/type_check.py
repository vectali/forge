"""Static checks for clients generated from pet-store.json."""

from pet_store import BinaryResponse, Client, Upload, models
from typing_extensions import assert_type


def check(client: Client) -> None:
    updated = client.pets.update(
        pet_id="dog",
        idempotency_key="key",
        body={"name": None, "status": "available", "display-name": "Fluffy"},
    )
    assert_type(updated, models.Pet)
    assert_type(updated["id"], int)
    assert_type(updated["name"], str | None)
    assert_type(updated["status"], models.Status)

    attachment = client.pets.attachments.upload(
        pet_id="dog",
        body={
            "file": Upload(b"image", "portrait.png", "image/png"),
            "files": [],
            "metadata": {"title": "Portrait"},
        },
    )
    assert_type(attachment, models.Attachment)

    downloaded = client.pets.attachments.download(pet_id="dog", format="svg")
    assert_type(downloaded, models.Attachment | BinaryResponse)
    if isinstance(downloaded, BinaryResponse):
        assert_type(downloaded.data, bytes)
        assert_type(downloaded.content_type, str | None)
