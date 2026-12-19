#!/usr/bin/env python3
"""Static integrity checks for the Mayday iOS project (runs on Linux CI & macOS).

Verifies:
  1. XML plists and entitlements parse cleanly (`Info.plist`, `Mayday.entitlements`).
  2. String catalogs (`Localizable.xcstrings`, `InfoPlist.xcstrings`) are valid JSON
     and every entry in `Localizable.xcstrings` has both `ru` and `en` translations.
  3. Every `.swift` file under `Mayday/` and `MaydayLiveActivity/` is present in
     `Mayday.xcodeproj/project.pbxproj`, and every `.swift` `PBXFileReference`
     exists on disk.
  4. No Apple `.p8` private keys are tracked by git.
"""

from __future__ import annotations

import json
import plistlib
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def fail(msg: str) -> None:
    print(f"ERROR: {msg}", file=sys.stderr)
    sys.exit(1)


def check_plists() -> None:
    plists = [
        ROOT / "Mayday" / "Info.plist",
        ROOT / "Mayday" / "Mayday.entitlements",
        ROOT / "MaydayLiveActivity" / "Info.plist",
    ]
    for path in plists:
        if not path.is_file():
            fail(f"missing plist: {path.relative_to(ROOT)}")
        try:
            with path.open("rb") as f:
                data = plistlib.load(f)
        except Exception as exc:
            fail(f"malformed plist {path.relative_to(ROOT)}: {exc}")
        if not isinstance(data, dict):
            fail(f"plist root must be dict: {path.relative_to(ROOT)}")


def check_xcstrings() -> None:
    catalogs = [
        (ROOT / "Mayday" / "Localizable.xcstrings", True),
        (ROOT / "Mayday" / "InfoPlist.xcstrings", False),
    ]
    for path, require_both_langs in catalogs:
        if not path.is_file():
            fail(f"missing string catalog: {path.relative_to(ROOT)}")
        try:
            doc = json.loads(path.read_text(encoding="utf-8"))
        except Exception as exc:
            fail(f"invalid JSON in {path.relative_to(ROOT)}: {exc}")

        strings = doc.get("strings")
        if not isinstance(strings, dict):
            fail(f"missing 'strings' object in {path.relative_to(ROOT)}")

        if require_both_langs:
            for key, entry in strings.items():
                locs = entry.get("localizations", {})
                for lang in ("ru", "en"):
                    val = (
                        locs.get(lang, {})
                        .get("stringUnit", {})
                        .get("value", "")
                    )
                    if not isinstance(val, str) or not val.strip():
                        fail(
                            f"Localizable.xcstrings key {key!r} is missing '{lang}' translation"
                        )


def check_pbxproj() -> None:
    pbxproj = ROOT / "Mayday.xcodeproj" / "project.pbxproj"
    if not pbxproj.is_file():
        fail("missing Mayday.xcodeproj/project.pbxproj")
    text = pbxproj.read_text(encoding="utf-8")

    ref_names = set(
        re.findall(
            r"isa = PBXFileReference;[^\}]*?path = ([A-Za-z0-9_+]+\.swift);",
            text,
        )
    )
    build_names = set(
        re.findall(
            r"/\* ([A-Za-z0-9_+]+\.swift) in Sources \*/ = \{isa = PBXBuildFile;",
            text,
        )
    )

    disk_files: dict[str, Path] = {}
    for folder in ("Mayday", "MaydayLiveActivity"):
        for swift_file in (ROOT / folder).rglob("*.swift"):
            if swift_file.name in disk_files:
                fail(f"duplicate Swift filename {swift_file.name}")
            disk_files[swift_file.name] = swift_file

    missing_in_proj = sorted(set(disk_files) - ref_names)
    if missing_in_proj:
        fail(f"Swift files on disk missing from project.pbxproj: {missing_in_proj}")

    missing_in_sources = sorted(set(disk_files) - build_names)
    if missing_in_sources:
        fail(f"Swift files not added to Sources build phase: {missing_in_sources}")

    dangling_refs = sorted(ref_names - set(disk_files))
    if dangling_refs:
        fail(f"dangling PBXFileReference entries not found on disk: {dangling_refs}")


def check_no_tracked_secrets() -> None:
    if not (ROOT / ".git").exists():
        return
    res = subprocess.run(
        ["git", "-C", str(ROOT), "ls-files", "*.p8"],
        capture_output=True,
        text=True,
        check=True,
    )
    tracked = [line.strip() for line in res.stdout.splitlines() if line.strip()]
    if tracked:
        fail(f"APNs private key (.p8) must never be tracked in git: {tracked}")


def main() -> None:
    check_plists()
    check_xcstrings()
    check_pbxproj()
    check_no_tracked_secrets()
    print("✓ iOS project integrity checks passed")


if __name__ == "__main__":
    main()
