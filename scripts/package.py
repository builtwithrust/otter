"""Makes the files of a release in dist/. The workflow runs it; so can you, after the publish script.

  python scripts/package.py zip <tool>      dist/<tool>.exe -> the zip, version.txt and release.md
  python scripts/package.py latest <tool>   the signed zip   -> latest.json, which installed copies read

The version is the one in Cargo.toml. Its section in CHANGELOG.md becomes the text of the release.
"""
import hashlib
import json
import re
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LARGEST = 100 * 1024 * 1024  # the update code refuses more


def version(cargo_toml: str) -> str:
    found = re.search(r'^\[workspace\.package\][^\[]*?^version\s*=\s*"(\d+\.\d+\.\d+)"', cargo_toml, re.M | re.S)
    if not found:
        raise SystemExit("No version like 1.2.3 under [workspace.package] in Cargo.toml.")
    return found.group(1)


def notes(changelog: str, ver: str) -> str:
    """The section of this version, without its heading."""
    found = re.search(rf"^## \[{re.escape(ver)}\][^\n]*\n(.*?)(?=^## \[|\Z)", changelog, re.M | re.S)
    if not found or not found.group(1).strip():
        raise SystemExit(f"CHANGELOG.md has no section for {ver}: write one, it becomes the text of the release.")
    return found.group(1).strip() + "\n"


def zip_name(tool: str, ver: str) -> str:
    return f"{tool}-{ver}-win-x64.zip"


def manifest(tool: str, ver: str, size: int, signature: str) -> dict:
    """What `update/` expects: it refuses any other address, a larger file and a missing signature."""
    if not signature.strip():
        raise SystemExit("The zip is not signed.")
    if size > LARGEST:
        raise SystemExit("The zip is larger than installed copies accept.")
    url = f"https://github.com/builtwithrust/{tool}/releases/download/v{ver}/{zip_name(tool, ver)}"
    return {"schema": 1, "tools": [{"id": tool, "version": ver, "url": url, "size": size, "signature": signature.strip()}]}


def same_everywhere(ver: str, root: Path) -> None:
    """The window shows the version of tauri.conf.json: it must not differ from the one released."""
    conf = root / "tauri-app" / "src-tauri" / "tauri.conf.json"
    if conf.exists() and json.loads(conf.read_text(encoding="utf-8")).get("version") != ver:
        raise SystemExit(f"tauri.conf.json does not say {ver}.")


def make_zip(tool: str, root: Path = ROOT) -> Path:
    ver = version((root / "Cargo.toml").read_text(encoding="utf-8"))
    same_everywhere(ver, root)
    text = notes((root / "CHANGELOG.md").read_text(encoding="utf-8"), ver)
    dist = root / "dist"
    exe = dist / f"{tool}.exe"
    if not exe.exists() or exe.read_bytes()[:2] != b"MZ":
        raise SystemExit(f"{exe} is missing: run the publish script first.")
    out = dist / zip_name(tool, ver)
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        z.write(exe, f"{tool}.exe")
    (dist / "version.txt").write_text(ver + "\n", encoding="utf-8", newline="\n")
    (dist / "release.md").write_text(text, encoding="utf-8", newline="\n")
    return out


def make_latest(tool: str, root: Path = ROOT) -> Path:
    dist = root / "dist"
    ver = (dist / "version.txt").read_text(encoding="utf-8").strip()
    packed = dist / zip_name(tool, ver)
    signature = Path(str(packed) + ".sig")
    if not signature.exists():
        raise SystemExit(f"{signature.name} is missing: the zip is not signed.")
    out = dist / "latest.json"
    data = manifest(tool, ver, packed.stat().st_size, signature.read_text(encoding="utf-8"))
    out.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8", newline="\n")
    sha = hashlib.sha256(packed.read_bytes()).hexdigest()
    with (dist / "release.md").open("a", encoding="utf-8", newline="\n") as f:
        f.write(f"\nSHA-256 of `{packed.name}`: `{sha}`\n")
    return out


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[1] not in ("zip", "latest"):
        raise SystemExit(__doc__)
    made = make_zip(sys.argv[2]) if sys.argv[1] == "zip" else make_latest(sys.argv[2])
    print(f"made {made.relative_to(ROOT)}")
