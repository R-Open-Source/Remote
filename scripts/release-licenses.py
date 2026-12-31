#!/usr/bin/env python3
"""Assemble the notices next to the preview archives from locked build inputs."""

import argparse
from collections import defaultdict
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]
CACHE = ROOT / "target/release-work/third-party"
# These packages omit the complete license from their published crate or AAR.
EXTRA = {
    "ardaku/wasite/0c72934ad329ab4670eb017581640c2d6eceb289/LICENSE_MIT.txt": "508a77d2e7b51d98adeed32648ad124b7b30241a8e70b2e72c99f92d8e5874d1",
    "JetBrains/kotlin/v2.1.20/license/LICENSE.txt": "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30",
    "JetBrains/kotlin/v2.1.20/license/NOTICE.txt": "0b09a83d3ef7795c7dec65e815866597c066c53898f2852a76599b8f5552941a",
    "java-native-access/jna/5.17.0/LICENSE": "07c938b23950ab7d47a24ef35f9f5da3a05ae164278dc959ad6994135ed59ff1",
    "java-native-access/jna/5.17.0/AL2.0": "0d542e0c8804e39aa7f37eb00da5a762149dc682d7829451287e11b938e94594",
    "java-native-access/jna/5.17.0/native/libffi/LICENSE": "2c9c2acb9743e6b007b91350475308aee44691d96aa20eacef8e199988c8c388",
    "zxing/zxing/zxing-3.5.4/LICENSE": "3f62881f0566227a24b12e5a754cc79f39aaa94883038e95c94812e1f50af42f",
    "zxing/zxing/zxing-3.5.4/NOTICE": "4db4b60aace29ec6c5c4f13ca9cac1930d3c0c54bcc67dceead0c10771120e66",
    "journeyapps/zxing-android-embedded/v4.3.0/COPYING": "c71d239df91726fc519c6eb72d318ec65820627232b2f796219e87dcf35d0ab4",
    "madsmtm/objc2/d7d2fa23ceaa5e6096c923b081040e5d81b3b9df/LICENSE.md": "7f976f7e9cb2d87df7230606feb932c3f21ac0e664045a775b600046ff850c54",
    "OpenByteDev/dlopen2/cc80e4a0a90d499b677fdf7743699b4b3a43a989/LICENSE": "39fa265207450e77c62e90c5594a06c085b655d8374c7ced4bf7894b6bd95dd2",
    "rusticata/asn1-rs/a20e5f7319c896737ad0f2557037817b91ad854f/LICENSE-MIT": "a5c61b93b6ee1d104af9920cf020ff3c7efe818e31fe562c72261847a728f513",
}


def extra(name):
    url = "https://raw.githubusercontent.com/" + name
    path = CACHE / ("gh-" + name.replace("/", "_"))
    data = path.read_bytes() if path.exists() else subprocess.check_output(
        ["curl", "-fsSL", "--proto", "=https", "--max-time", "60", "--retry", "2", url]
    )
    if hashlib.sha256(data).hexdigest() != EXTRA[name]:
        raise ValueError(f"Unexpected notice for {name}")
    if not path.exists():
        path.write_bytes(data)
    return url + "\n\n" + data.decode()


def notices(packages):
    sections = [
        "Remote | Third-party notices",
        "Components vary across targets. The list includes build and test dependencies.\n"
        "Rust package sources: https://crates.io/crates/<name>/<version>\n"
        "The Windows archive contains the .NET and WebView2 notices under licenses/.\n"
        "Android includes Kotlin 2.1.20, JNA 5.17.0 (Apache-2.0) and libffi.\n"
        "QR scanning uses ZXing Core 3.5.4 and JourneyApps ZXing Android Embedded 4.3.0 "
        "(Apache-2.0, ZXing authors and Journey Mobile).",
    ]
    texts = defaultdict(list)
    index = []
    for p in sorted(packages, key=lambda p: (p["name"], p["version"])):
        if not (p.get("source") or "").startswith("registry+"):
            continue
        label = p["name"] + " " + p["version"]
        index.append(f'{label} | {p["license"] or p["license_file"]}')
        root = Path(p["manifest_path"]).parent
        files = [f for f in sorted(root.rglob("*")) if f.is_file()
                 and (re.fullmatch(r"(LICENSE|LICENCE|COPYING|COPYRIGHT|NOTICE)([-._].*)?", f.name, re.I)
                      or (f.parent.name == "LICENSES" and f.suffix == ".txt"))
                 and f.suffix not in {".rs", ".yml", ".toml"}]
        if p["name"] == "r-efi":
            files.append(root / "AUTHORS")
        if not files:
            if p["name"].startswith("winapi-"):
                index[-1] += " (winapi license below)"
            elif not any(p["repository"].removesuffix(".git").endswith("/".join(x.split("/")[:2]))
                         for x in EXTRA):
                raise ValueError(f"Missing notice for {label}")
        for file in files:
            texts[file.read_text(encoding="utf-8").strip()].append(
                f"{label} | {file.relative_to(root).as_posix()}")
    sections.append("\n".join(index))
    sections.extend(extra(name) for name in EXTRA)
    sections.extend("\n".join(owners) + "\n\n" + content for content, owners in texts.items())
    return "\n\n".join(sections) + "\n\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    folder = parser.parse_args().directory
    folder.mkdir(parents=True, exist_ok=True)
    CACHE.mkdir(parents=True, exist_ok=True)
    packages = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1"], cwd=ROOT
    ))["packages"]
    sdk, = (p for p in packages if p["name"] == "route-sdk")
    runtime = Path(sdk["manifest_path"]).parent
    source = f'https://github.com/R-Open-Source/Route-SDK/releases/tag/v{sdk["version"]}'
    if (runtime / "ROUTE-EXCEPTION").read_bytes() != (ROOT / "ROUTE-EXCEPTION").read_bytes():
        raise ValueError("Review Route linking permission before distributing")
    body = notices(packages) + f'Route Runtime {sdk["version"]}\n{source}\n\n'
    for file in (ROOT / "LICENSE", ROOT / "ROUTE-EXCEPTION", runtime / "BINARY-LICENSE"):
        shutil.copyfile(file, folder / (file.name + ".txt"))
    (folder / "THIRD-PARTY-NOTICES.txt").write_bytes(
        body.encode() + (runtime / "THIRD-PARTY-NOTICES").read_bytes())


if __name__ == "__main__":
    main()
