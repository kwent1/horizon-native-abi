"""Stage only the pinned official inputs for a private ABI game run on a Mac, on Windows or on Linux.

Developer CI helper, not a player's download path. The caller needs permission
to use Minecraft; no login, credentials, prepared resources or archive uploads.
Requires a fresh, private scratch directory outside the checkout. Do not cache
it. In particular no indexed sound or music objects are downloaded.
"""

import argparse
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import tempfile
import urllib.parse
import urllib.request

import lab

HOSTS = frozenset({
    "piston-meta.mojang.com", "piston-data.mojang.com", "launcher.mojang.com",
    "launchermeta.mojang.com", "libraries.minecraft.net", "resources.download.minecraft.net",
})
SHA1 = re.compile(r"[0-9a-f]{40}")
MAX_FILE = 512 << 20
MAX_TOTAL = 2 << 30
MAX_MANIFEST = 2 << 20
MAX_INDEX = 20 << 20
WORKERS = 6


@dataclass(frozen=True)
class Input:
    url: str
    path: str
    sha1: str
    size: int | None
    limit: int = MAX_FILE

    def __post_init__(self):
        official_url(self.url)
        safe_path(self.path)
        if not isinstance(self.sha1, str) or not SHA1.fullmatch(self.sha1):
            raise ValueError("invalid input SHA-1")
        if self.size is not None and (type(self.size) is not int or not 0 < self.size <= self.limit):
            raise ValueError("invalid input size")


def official_url(url):
    parsed = urllib.parse.urlsplit(url)
    if (parsed.scheme != "https" or parsed.hostname not in HOSTS or parsed.username is not None
            or parsed.password is not None or parsed.port not in (None, 443) or parsed.fragment):
        raise ValueError("expected an official HTTPS input URL")


def safe_path(path):
    # Maven and object paths are relative, slash-separated, and must stay in the private scratch.
    if (not isinstance(path, str) or "\\" in path or ":" in path
            or any(part in ("", ".", "..") for part in path.split("/"))):
        raise ValueError("unsafe input path")
    return path


class OfficialRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        official_url(newurl)
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def open_official(url):
    official_url(url)
    # No proxy credentials or account session. Only official public HTTPS endpoints.
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), OfficialRedirect())
    return opener.open(url, timeout=60)


def download(item, root):
    """Stream to private scratch and publish the file only after its pins match."""
    destination = root / item.path
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=destination.parent, delete=False) as stream:
        temporary = Path(stream.name)
    try:
        for attempt in range(3):
            try:
                size = 0
                digest = hashlib.sha1()
                with open_official(item.url) as response, temporary.open("wb") as stream:
                    while chunk := response.read(1 << 20):
                        size += len(chunk)
                        if size > (item.size if item.size is not None else item.limit):
                            raise ValueError(f"input exceeds pinned size: {item.path}")
                        digest.update(chunk)
                        stream.write(chunk)
                break
            except OSError:
                if attempt == 2:
                    raise
        if (item.size is not None and size != item.size) or digest.hexdigest() != item.sha1:
            raise ValueError(f"input did not match pinned size/SHA-1: {item.path}")
        os.replace(temporary, destination)
        return size
    finally:
        temporary.unlink(missing_ok=True)


def library_allowed(library, arch, release):
    """Mirror horizon-prepare's OS rules (last matching rule wins) on a native Mac."""
    aliases = ("arm64", "aarch64") if arch == "arm64" else ("x86_64", "amd64", "x64")
    rules = library.get("rules", [])
    allowed = not rules
    for rule in rules:
        host = rule.get("os", {})
        name = host.get("name", "osx")
        if name != "osx" and not (name == "osx-arm64" and arch == "arm64"):
            continue
        if "arch" in host and not any(re.fullmatch(host["arch"], alias) for alias in aliases):
            continue
        if "version" in host and re.search(host["version"], release) is None:
            continue
        if rule.get("features"):
            continue
        allowed = rule.get("action") == "allow"
    return allowed


def native_library_matches(name, names, arch):
    """Some official native classifiers have OS-only rules; choose their machine variant."""
    parts = name.split(":")
    if len(parts) == 3 and "-natives-" in parts[1]:
        classifier = parts[1]
        variant = lambda suffix: f"{parts[0]}:{parts[1]}-{suffix}:{parts[2]}"
    elif len(parts) >= 4:
        classifier = parts[3]
        variant = lambda suffix: f"{name}-{suffix}"
    else:
        return True

    def ends_with(values):
        return any(classifier == value or classifier.endswith("-" + value) for value in values)

    if ends_with(("arm64", "aarch64", "aarch_64")):
        return arch == "arm64"
    if ends_with(("x86_64", "x64")):
        return arch == "x86_64"
    if arch == "arm64" and "natives-" in classifier:
        return not any(variant(suffix) in names for suffix in ("arm64", "aarch64"))
    return True


def selected_index_asset(name):
    # Optional title/font/English metadata only. All sound/music objects and
    # all optional built-in resource packs are deliberately excluded.
    return (name == "pack.mcmeta" or name == "minecraft/lang/en_us.json"
            or (name.startswith("minecraft/font/")
                and Path(name).suffix in (".json", ".png", ".zip", ".hex", ".ttf", ".otf"))
            or (name.startswith("minecraft/textures/gui/title/background/panorama")
                and Path(name).suffix == ".png"))


def descriptor(data, path, limit=MAX_FILE):
    return Input(data["url"], path, data["sha1"], data["size"], limit)


def unique_inputs(items):
    paths = {}
    for item in items:
        if item.path in paths and paths[item.path] != item:
            raise ValueError("conflicting pinned input destinations")
        paths[item.path] = item
    if sum(item.size or item.limit for item in paths.values()) > MAX_TOTAL:
        raise ValueError("too many official input bytes")
    return list(paths.values())


def prepare(lock_path, root, arch, release, fetch=download, system="osx"):
    """Create an isolated launcher-shaped input directory. No real account files are read."""
    if (system, arch) not in (("osx", "arm64"), ("osx", "x86_64"), ("windows", "x86_64"),
                              ("linux", "x86_64")):
        raise ValueError("expected native macOS ARM64 or Intel, or Windows or Linux x64")
    root = root.resolve()
    if root.is_relative_to(Path(__file__).resolve().parents[1]):
        raise ValueError("official inputs require private scratch outside the checkout")
    lock = json.loads(lock_path.read_text(encoding="utf-8"))["minecraft"]
    version = safe_path(lock["version"])
    if not re.fullmatch(r"[0-9]+(?:\.[0-9]+)+", version):
        raise ValueError("expected a pinned release version")
    root.mkdir(mode=0o700)
    manifest_hash = lock["manifest_sha1"]
    manifest = Input(
        f"https://piston-meta.mojang.com/v1/packages/{manifest_hash}/{version}.json",
        f"versions/{version}/{version}.json", manifest_hash, None, MAX_MANIFEST)
    total = fetch(manifest, root)
    metadata = json.loads((root / manifest.path).read_text(encoding="utf-8"))
    if (metadata["id"] != version or metadata["javaVersion"]["majorVersion"] != lock["java_major"]
            or "client_mappings" in metadata["downloads"]):
        raise ValueError("version metadata disagrees with research lock")
    items = []
    for side, path in (("client", f"versions/{version}/{version}.jar"), ("server", "server.jar")):
        data = metadata["downloads"][side]
        if data["sha1"] != lock[f"{side}_sha1"]:
            raise ValueError(f"{side} SHA-1 disagrees with research lock")
        items.append(descriptor(data, path))
    libraries = metadata["libraries"]
    names = {library["name"] for library in libraries}
    for library in libraries:
        artifact = library.get("downloads", {}).get("artifact")
        if system == "osx":
            wanted = (library_allowed(library, arch, release)
                      and native_library_matches(library["name"], names, arch))
        else:
            wanted = (lab.library_allowed(library, system, arch)
                      and lab.native_library_matches(library, arch, names))
        if artifact and wanted:
            items.append(descriptor(artifact, "libraries/" + safe_path(artifact["path"])))
    index_data = metadata["assetIndex"]
    index_id = safe_path(index_data["id"])
    if "/" in index_id:
        raise ValueError("unsafe asset-index ID")
    index = descriptor(index_data, f"assets/indexes/{index_id}.json", MAX_INDEX)
    total += fetch(index, root)
    objects = json.loads((root / index.path).read_text(encoding="utf-8"))["objects"]
    for name, info in objects.items():
        if selected_index_asset(name):
            digest = info["hash"]
            if not isinstance(digest, str) or not SHA1.fullmatch(digest):
                raise ValueError("invalid asset object SHA-1")
            # Object paths are content-addressed, never constructed from an asset's logical name.
            path = f"{digest[:2]}/{digest}"
            items.append(Input(f"https://resources.download.minecraft.net/{path}",
                               "assets/objects/" + path, digest, info["size"]))
    files = unique_inputs(items)
    with ThreadPoolExecutor(WORKERS) as workers:
        total += sum(workers.map(lambda item: fetch(item, root), files))
    return version, len(files) + 2, total


def prepare_here(lock_path, root):
    """`prepare` for the computer this runs on."""
    system = {"Darwin": "osx", "Windows": "windows", "Linux": "linux"}[platform.system()]
    arch = "x86_64" if platform.machine() == "AMD64" else platform.machine()
    return prepare(lock_path, root, arch, platform.release(), system=system)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new private scratch directory; never cache or upload")
    parser.add_argument("--lock", type=Path,
                        default=Path(__file__).resolve().parents[1] / "research-lock.json")
    args = parser.parse_args()
    version, count, size = prepare_here(args.lock, args.output)
    print(f"Verified {count} pinned {version} inputs ({size} bytes; no indexed sound or music objects).")


if __name__ == "__main__":
    main()
