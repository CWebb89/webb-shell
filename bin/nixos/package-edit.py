#!/usr/bin/env python3

import argparse
import json
import re
from pathlib import Path

PACKAGE_PATTERN = re.compile(r"[a-zA-Z0-9_-]+(?:\.[a-zA-Z0-9_-]+)*")


def load_packages(path):
    packages = json.loads(path.read_text())

    if not isinstance(packages, list):
        raise ValueError("Expected a JSON array")

    for package in packages:
        if not isinstance(package, str):
            raise ValueError("Expected package strings")

        if not PACKAGE_PATTERN.fullmatch(package):
            raise ValueError(f"Invalid package: {package}")

    return set(packages)


def main():
    parser = argparse.ArgumentParser()

    parser.add_argument("action", choices=["add", "remove"])

    parser.add_argument("package")
    parser.add_argument("file", type=Path)

    args = parser.parse_args()

    if not PACKAGE_PATTERN.fullmatch(args.package):
        parser.error("Invalid package attribute")

    packages = load_packages(args.file)

    if args.action == "add":
        packages.add(args.package)

    elif args.action == "remove":
        packages.discard(args.package)

    print(json.dumps(sorted(packages), indent=2))


if __name__ == "__main__":
    main()
