"""Build the unpackable Chrome/Brave package with Python's standard library."""

import argparse
from pathlib import Path
from zipfile import ZipFile, ZipInfo

SOURCE = Path(__file__).resolve().parent
FILES = ("manifest.json", "background.js", "tabs.mjs", "display.mjs")


def package(output: Path) -> None:
    output.parent.mkdir(parents=True, exist_ok=True)
    with ZipFile(output, "w") as archive:
        for name in FILES:
            # Fixed epoch, permissions, member order, line endings and no zlib dependency.
            member = ZipInfo(name, (1980, 1, 1, 0, 0, 0))
            member.create_system = 3
            member.external_attr = 0o100644 << 16
            archive.writestr(member, (SOURCE / name).read_text(encoding="utf-8"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", nargs="?", type=Path, default=SOURCE.parent / "target" / "haste-tabs.zip")
    args = parser.parse_args()
    if args.output.suffix.lower() != ".zip":
        parser.error("output must be a .zip file")
    package(args.output)
    print(args.output)
