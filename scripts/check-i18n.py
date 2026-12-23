#!/usr/bin/env python3
"""Verify that locales/en.yml and locales/zh-CN.yml have identical translation keys."""
import re
import sys
from pathlib import Path

def extract_keys(path: Path) -> set[str]:
    keys = set()
    for line in path.read_text(encoding="utf-8").splitlines():
        m = re.match(r'^([a-zA-Z0-9_.-]+):', line)
        if m and m.group(1) != "_version":
            keys.add(m.group(1))
    return keys

en = extract_keys(Path("locales/en.yml"))
zh = extract_keys(Path("locales/zh-CN.yml"))
if en != zh:
    print("Missing in zh-CN.yml:", sorted(en - zh))
    print("Missing in en.yml:", sorted(zh - en))
    sys.exit(1)
print(f"OK: {len(en)} i18n keys matched across en.yml and zh-CN.yml")
