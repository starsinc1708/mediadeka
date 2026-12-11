import hashlib
import hmac
import unittest
from dataclasses import dataclass, replace


@dataclass(frozen=True)
class Descriptor:
    model: str
    version: str
    size: int
    sha256: str
    provenance: str


@dataclass(frozen=True)
class Approval:
    descriptor: Descriptor
    generation: int


class LocalFixtureSlot:
    def __init__(self):
        self.active = None
        self.generation = 0

    def select(self, descriptor):
        self.generation += 1
        return Approval(descriptor, self.generation)

    def activate(self, descriptor, data, pin, approval, *, cancelled=False, committed=True):
        if approval is None or approval.generation != self.generation:
            return False
        self.generation += 1
        if cancelled or descriptor != pin or approval.descriptor != pin:
            return False
        if len(data) != pin.size or not hmac.compare_digest(
            hashlib.sha256(data).hexdigest(), pin.sha256
        ):
            return False
        if not committed:
            return False
        self.active = descriptor
        return True

    def remove(self):
        self.generation += 1
        self.active = None

    def may_show_acoustic_result(self, from_model):
        return self.active is not None and from_model == self.active


class ConfirmedLocalModelPackage(unittest.TestCase):
    def test_only_exact_explicitly_selected_bytes_replace_the_active_model(self):
        slot = LocalFixtureSlot()
        original = Descriptor(
            "fixture", "1", 3,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            "fixture-origin/1",
        )
        update = Descriptor(
            "fixture", "2", 5,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
            "fixture-origin/2",
        )
        self.assertFalse(slot.may_show_acoustic_result(original))
        self.assertFalse(slot.activate(original, b"abc", original, None))
        self.assertTrue(slot.activate(original, b"abc", original, slot.select(original)))
        self.assertTrue(slot.may_show_acoustic_result(original))

        wrong_version = replace(update, version="3")
        wrong_origin = replace(update, provenance="unapproved-origin")
        for name, candidate, data, approved, flags in (
            ("wrong selection", update, b"hello", original, {}),
            ("unapproved version", wrong_version, b"hello", wrong_version, {}),
            ("unapproved origin", wrong_origin, b"hello", wrong_origin, {}),
            ("wrong size", update, b"hell", update, {}),
            ("wrong bytes", update, b"jello", update, {}),
            ("cancelled", update, b"hello", update, {"cancelled": True}),
            ("publish failed", update, b"hello", update, {"committed": False}),
        ):
            with self.subTest(name=name):
                approval = slot.select(approved)
                self.assertFalse(slot.activate(candidate, data, update, approval, **flags))
                self.assertFalse(slot.activate(update, b"hello", update, approval))
                self.assertTrue(slot.may_show_acoustic_result(original))
                self.assertFalse(slot.may_show_acoustic_result(update))

        self.assertTrue(slot.activate(update, b"hello", update, slot.select(update)))
        self.assertFalse(slot.may_show_acoustic_result(original))
        self.assertTrue(slot.may_show_acoustic_result(update))
        pending = slot.select(update)
        slot.remove()
        self.assertFalse(slot.activate(update, b"hello", update, pending))
        self.assertFalse(slot.may_show_acoustic_result(update))


if __name__ == "__main__":
    unittest.main()
