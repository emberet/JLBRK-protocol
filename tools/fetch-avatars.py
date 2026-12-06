#!/usr/bin/env python3
"""Download the character pool for agent faces.

Reads tools/avatars/pool.json (250 CC0 VRM characters from Polygonal Mind's
100Avatars series, with their Arweave sources), downloads each into
assets/avatars/ (gitignored), checks it, and writes assets/avatars/index.json,
which jlbrk-api serves at /models/pool/index.json. Only files that pass every
check are listed. Re-running skips files already downloaded and checked.

Checks per file: a glTF binary (VRM is glTF), at most 25 MB, a VRM extension
present, and, where the file states a licence in its own metadata, that the
licence is CC0. The files are 3D model data; nothing in them is executed.

Run from the repository root:  python3 -I tools/fetch-avatars.py [--limit N]
"""

import argparse
import concurrent.futures
import hashlib
import json
import os
import struct
import sys
import tempfile
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MANIFEST = os.path.join(ROOT, "tools", "avatars", "pool.json")
OUT = os.path.join(ROOT, "assets", "avatars")
MAX_BYTES = 25 * 1024 * 1024
ALLOWED_HOST = "https://arweave.net/"
USER_AGENT = "jlbrk-fetch-avatars/1"


def gltf_json(data: bytes) -> dict:
    """The JSON chunk of a glTF binary (raises if it is not one)."""
    if len(data) < 20 or data[:4] != b"glTF":
        raise ValueError("not a glTF binary")
    version, length = struct.unpack_from("<II", data, 4)
    if version != 2 or length > len(data):
        raise ValueError(f"unexpected glTF header (version {version}, length {length})")
    chunk_len, chunk_type = struct.unpack_from("<II", data, 12)
    if chunk_type != 0x4E4F534A:  # "JSON"
        raise ValueError("first chunk is not JSON")
    return json.loads(data[20 : 20 + chunk_len].decode("utf-8"))


def license_of(doc: dict) -> str | None:
    """The licence a VRM states about itself, if any (VRM 0.x or 1.0)."""
    ext = doc.get("extensions") or {}
    if "VRM" in ext:
        meta = ext["VRM"].get("meta") or {}
        name = (meta.get("licenseName") or "").strip()
        if name == "Other":
            return (meta.get("otherLicenseUrl") or "Other").strip()
        return name or None
    if "VRMC_vrm" in ext:
        meta = ext["VRMC_vrm"].get("meta") or {}
        return (meta.get("licenseUrl") or "").strip() or None
    return None


def is_cc0(lic: str) -> bool:
    l = lic.lower()
    return l == "cc0" or "publicdomain/zero" in l or "cc0" in l


def check(data: bytes) -> str:
    """Raise if the file is not an acceptable VRM; return the licence it states."""
    if len(data) > MAX_BYTES:
        raise ValueError(f"{len(data)} bytes, over the {MAX_BYTES} limit")
    doc = gltf_json(data)
    ext = doc.get("extensions") or {}
    if "VRM" not in ext and "VRMC_vrm" not in ext:
        raise ValueError("no VRM extension")
    lic = license_of(doc)
    if lic is not None and not is_cc0(lic):
        raise ValueError(f"the file states licence {lic!r}, not CC0")
    return lic or "CC0 (registry; the file states none)"


def download(url: str, tries: int = 6) -> bytes:
    """The whole file. A transfer the host cuts short is resumed from where it
    stopped (an HTTP Range request), up to `tries` times."""
    data = b""
    want = 0
    last = None
    for _ in range(tries):
        headers = {"User-Agent": USER_AGENT}
        if data:
            headers["Range"] = f"bytes={len(data)}-"
        req = urllib.request.Request(url, headers=headers)
        try:
            with urllib.request.urlopen(req, timeout=120) as r:
                if data and r.status != 206:
                    data = b""  # the host ignored the range: start again
                if not want:
                    want = int(r.headers.get("Content-Length") or 0)
                while len(data) <= MAX_BYTES:
                    chunk = r.read(1 << 20)
                    if not chunk:
                        break
                    data += chunk
        except Exception as e:  # noqa: BLE001 - resumed, then reported
            last = e
        if want and len(data) == want:
            return data
        if not want and data and last is None:
            return data
        last = last or ValueError(f"got {len(data)} of {want} bytes")
    raise ValueError(f"download failed: {last}")


def fetch(c: dict) -> dict:
    path = os.path.join(OUT, c["file"])
    if os.path.exists(path):
        with open(path, "rb") as f:
            data = f.read()
    else:
        if not c["source"].startswith(ALLOWED_HOST):
            raise ValueError(f"source is not on {ALLOWED_HOST}")
        data = download(c["source"])
        check(data)
        # Write atomically so an interrupted run never leaves a half file.
        fd, tmp = tempfile.mkstemp(dir=OUT, suffix=".part")
        with os.fdopen(fd, "wb") as f:
            f.write(data)
        os.replace(tmp, path)
    lic = check(data)
    return {
        "id": c["id"],
        "name": c["name"],
        "number": c["number"],
        "file": c["file"],
        "bytes": len(data),
        "sha256": hashlib.sha256(data).hexdigest(),
        "license": lic,
        "source": c["source"],
    }


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--limit", type=int, default=0, help="only the first N characters")
    ap.add_argument("--jobs", type=int, default=6)
    args = ap.parse_args()
    manifest = json.load(open(MANIFEST))
    chars = manifest["characters"][: args.limit or None]
    os.makedirs(OUT, exist_ok=True)
    ok, failed = {}, []
    with concurrent.futures.ThreadPoolExecutor(max_workers=args.jobs) as pool:
        jobs = {pool.submit(fetch, c): c for c in chars}
        for n, fut in enumerate(concurrent.futures.as_completed(jobs), 1):
            c = jobs[fut]
            try:
                ok[c["id"]] = fut.result()
                print(f"[{n}/{len(chars)}] ok   {c['number']} {c['name']} ({ok[c['id']]['bytes'] // 1024} KB)", flush=True)
            except Exception as e:  # noqa: BLE001 - report and carry on
                failed.append((c, str(e)))
                print(f"[{n}/{len(chars)}] FAIL {c['number']} {c['name']}: {e}", flush=True)
    # Keep the manifest's order so every server assigns faces the same way.
    listed = [ok[c["id"]] for c in chars if c["id"] in ok]
    index = {
        "description": "Characters downloaded and checked by tools/fetch-avatars.py. CC0, by Polygonal Mind (100Avatars).",
        "author": manifest["author"],
        "license": manifest["license"],
        "characters": listed,
    }
    with open(os.path.join(OUT, "index.json"), "w") as f:
        json.dump(index, f, indent=1)
    total = sum(c["bytes"] for c in listed)
    print(f"{len(listed)} characters ready ({total / 1e6:.0f} MB) in {OUT}; {len(failed)} failed")
    for c, e in failed:
        print(f"  failed: {c['number']} {c['name']}: {e}")
    return 0 if listed else 1


if __name__ == "__main__":
    sys.exit(main())
