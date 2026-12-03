"""Static checks for clients generated from pet-store.json."""

from typing import Literal

from pet_store import BinaryResponse, Client, Unset, Upload, models
from typing_extensions import assert_type


def check(client: Client) -> None:
    body = models.PetInput(
        name=None, status="available", display_name="Fluffy", from_="shelter"
    )
    assert_type(body.code_note, str | None | Unset)
    assert_type(body.to_dict(), dict[str, object])
    updated = client.pets.update(
        pet_id="dog",
        idempotency_key="key",
        body=body,
    )
    assert_type(updated, models.Pet)
    assert_type(updated.id, int)
    assert_type(updated.name, str | None)
    assert_type(updated.status, models.Status)
    assert_type(updated.parent, models.Pet | None)
    assert_type(updated.litter_mates, list[models.Pet] | None)

    decoded = models.Pet.from_dict(
        {"id": 1, "name": None, "status": "adopted", "futureProperty": True}
    )
    assert_type(decoded, models.Pet)
    assert_type(decoded.tag_code, Literal[1, 2] | int | None)

    attachment = client.pets.attachments.upload(
        pet_id="dog",
        body=models.PetsAttachmentsUploadBody(
            file=Upload(b"image", "portrait.png", "image/png"),
            files=[],
            metadata=models.MetadataInput(title="Portrait"),
        ),
    )
    assert_type(attachment, models.Attachment)
    if isinstance(attachment, models.AttachmentVariant1):
        assert_type(attachment.id, int)

    pets = client.pets.list()
    if isinstance(pets, dict):
        assert_type(pets["dog"].id, int)
    else:
        assert_type(pets[0].id, int)

    downloaded = client.pets.attachments.download(pet_id="dog", format="svg")
    assert_type(downloaded, models.Attachment | BinaryResponse)
    if isinstance(downloaded, BinaryResponse):
        assert_type(downloaded.data, bytes)
        assert_type(downloaded.content_type, str | None)
