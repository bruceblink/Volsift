#!/usr/bin/env python3
"""Validate the candidate entitlement templates, not a signed application."""
import pathlib
import plistlib

root = pathlib.Path(__file__).resolve().parent / "entitlements"
expected = {
    "com.apple.security.app-sandbox": True,
    "com.apple.security.files.user-selected.read-only": True,
    "com.apple.security.files.bookmarks.app-scope": True,
}
with (root / "mas.plist").open("rb") as stream:
    actual = plistlib.load(stream)
if actual != expected or any(type(v) is not bool for v in actual.values()):
    raise SystemExit("Unexpected Mac App Store entitlement template")
with (root / "developer-id.plist").open("rb") as stream:
    if plistlib.load(stream) != {}:
        raise SystemExit("Unexpected Developer ID entitlement template")
print("Entitlement templates match the proposed minimum policy")
