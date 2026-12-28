"""third-party-licenses.py TARGET FOLDER: writes the licenses of what atldc has in it when it is built for TARGET.

Fails if a crate has no license file, as the release would then lack a notice.
"""

import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

target, folder = sys.argv[1], Path(sys.argv[2])


def run(*command):
    return subprocess.run(command, check=True, stdout=subprocess.PIPE, encoding="utf-8").stdout


def is_notice(file):
    """Some crates have the notices of the code that they took over in a folder."""
    name = re.compile(r"\.?(un)?licen[cs]e|copying|copyright|third.party.(notices|licenses)|notice", re.I)
    is_text = file.suffix.lower() not in {".rs", ".c", ".h", ".py", ".js", ".json", ".toml"}
    return is_text and any(name.match(part) for part in [file.name, file.parent.name])


# Unlike `cargo metadata`, this leaves out what only the tests turn on.
tree = run("cargo", "tree", "--locked", "--package", "atldc", "--target", target, "--edges", "normal,no-proc-macro",
           "--prefix", "none", "--format", "{p}")
linked = {tuple(line.split()[:2]) for line in tree.splitlines()}
packages = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))["packages"]
crates = [p for p in packages if p["source"] and (p["name"], "v" + p["version"]) in linked]

users = {}
for crate in crates:
    home = Path(crate["manifest_path"]).parent
    notices = sorted(file for file in home.rglob("*") if file.is_file() and is_notice(file.relative_to(home)))
    if not notices:
        sys.exit(f"{crate['name']} {crate['version']} has no license file")
    for file in notices:
        text = file.read_text(encoding="utf-8", errors="replace").strip()
        users.setdefault(text, []).append(f"{crate['name']} {crate['version']}: {file.relative_to(home)}")

folder.mkdir(parents=True)
with open(folder / "crates.txt", "w", encoding="utf-8") as out:
    print("atldc has these crates in it. The source of each is at https://crates.io/crates/NAME/VERSION.\n", file=out)
    for crate in crates:
        print(f"{crate['name']} {crate['version']}: {crate['license']}", file=out)
    for text, names in users.items():
        print("\n" + "=" * 80, *names, "=" * 80, "", text, sep="\n", file=out)

shutil.copy(Path(run("rustc", "--print", "sysroot").strip(), "share/doc/rust/COPYRIGHT-library.html"),
            folder / "rust-standard-library.html")
if target.endswith("-musl"):
    shutil.copy("/usr/share/doc/musl-dev/copyright", folder / "musl.txt")
