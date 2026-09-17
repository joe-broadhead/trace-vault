#!/usr/bin/env python3
"""Minimal SPDX-lite SBOM from `cargo metadata` (no network)."""
import json, subprocess, sys, datetime

def cargo_metadata(locked: bool = True) -> dict:
    cmd = ["cargo", "metadata", "--format-version", "1"]
    if locked:
        cmd.append("--locked")
    return json.loads(subprocess.check_output(cmd, text=True))


try:
    meta = cargo_metadata(locked=True)
except subprocess.CalledProcessError:
    meta = cargo_metadata(locked=False)

packages = []
for p in meta.get("packages", []):
    packages.append(
        {
            "SPDXID": f"SPDXRef-Package-{p['name']}-{p['version']}".replace(".", "-"),
            "name": p["name"],
            "versionInfo": p["version"],
            "downloadLocation": p.get("source") or "NOASSERTION",
            "licenseConcluded": p.get("license") or "NOASSERTION",
            "externalRefs": [
                {
                    "referenceCategory": "PACKAGE-MANAGER",
                    "referenceType": "purl",
                    "referenceLocator": f"pkg:cargo/{p['name']}@{p['version']}",
                }
            ],
        }
    )

now = datetime.datetime.now(datetime.timezone.utc)
doc = {
    "spdxVersion": "SPDX-2.3",
    "dataLicense": "CC0-1.0",
    "SPDXID": "SPDXRef-DOCUMENT",
    "name": "trace-vault",
    "documentNamespace": f"https://github.com/joe-broadhead/trace-vault/sbom/{now.isoformat()}",
    "creationInfo": {
        "created": now.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "creators": ["Tool: scripts/generate-sbom.py"],
    },
    "packages": packages,
    "relationships": [
        {
            "spdxElementId": "SPDXRef-DOCUMENT",
            "relationshipType": "DESCRIBES",
            "relatedSpdxElement": "SPDXRef-Package-tv-cli-"
            + next(p["version"] for p in meta["packages"] if p["name"] == "tv-cli").replace(
                ".", "-"
            ),
        }
    ],
}
json.dump(doc, sys.stdout, indent=2)
print()
