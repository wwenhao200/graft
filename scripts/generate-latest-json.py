#!/usr/bin/env python3
# Copyright 2026 Graft Contributors
# SPDX-License-Identifier: Apache-2.0
"""Generate static latest.json release manifest with SHA256 hashes for Windows & macOS."""

import argparse
import hashlib
import json
from datetime import datetime, timezone
from pathlib import Path


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--version", required=True)
    parser.add_argument("--base-url", required=True)
    parser.add_argument("--output", required=True)
    parser.add_argument(
        "--asset",
        action="append",
        default=[],
        help="Mapping in the form platform=path (e.g. windows-x86_64=dist/Graft-setup.exe)",
    )
    args = parser.parse_args()

    platforms = {}
    for item in args.asset:
        platform, file_path = item.split("=", 1)
        p = Path(file_path)
        platforms[platform] = {
            "url": f"{args.base_url.rstrip('/')}/{p.name}",
            "sha256": sha256_file(p),
        }

    manifest = {
        "version": args.version.lstrip("v"),
        "pub_date": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "notes_en": f"Graft {args.version}",
        "notes_zh": f"Graft {args.version}",
        "platforms": platforms,
    }
    Path(args.output).write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
