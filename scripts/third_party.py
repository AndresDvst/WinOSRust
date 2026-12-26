#!/usr/bin/env python3
import hashlib
import html
import json
import os
import re
import subprocess
import sys
import textwrap
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DATA = ROOT / "scripts" / "notices"
TARGET = "x86_64-pc-windows-msvc"
OUT = ROOT / "installer" / "app" / "assets" / "THIRD-PARTY.txt"
NOTICES = ROOT / "NOTICES"
LICENCE_FILE = re.compile(r"(?i)^(licen[cs]e|copying|copyright|notice|unlicense)")
STANDARD = ["MIT", "Apache-2.0", "ISC", "MPL-2.0", "BSL-1.0", "GPL-3.0", "AGPL-3.0", "GPL-2.0", "EUPL-1.2"]
SLINT = "GPL-3.0-only"
REPO = "https://github.com/AndresDvst/WinOSRust"
EXE = [
    "The WinOSRust source code is MIT (LICENSE). The compiled winosrust.exe includes",
    "GPL-3.0, AGPL-3.0, GPL-2.0-or-later and EUPL-1.2 artwork and is distributed",
    f"under GPL-3.0; source: {REPO}.",
    "Each artwork keeps its own licence; no trademark rights are granted.",
    "The GPL-3.0 text is in section 2 of installer/app/assets/THIRD-PARTY.txt.",
]
WIDTH = 80
HEADERS = {"color_quant": "src/lib.rs"}
CHROMIUM = "The Chromium Authors"


def cargo(*args):
    done = subprocess.run(
        ["cargo", *args, "--offline", "--locked"],
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
    )
    return done.stdout


def read(path):
    return path.read_bytes().decode("utf-8", "replace").replace("\r\n", "\n").strip("\n")


def linked():
    tree = cargo(
        "tree", "-p", "winosrust-app", "--target", TARGET,
        "-e", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}",
    )
    found = set()
    for line in tree.splitlines():
        parts = line.split()
        if len(parts) >= 2 and parts[1].startswith("v"):
            found.add((parts[0], parts[1][1:]))
    return found


def inside(path, folder):
    return path.resolve().is_relative_to(folder.resolve())


def licence_files(package):
    folder = Path(package["manifest_path"]).parent
    paths = set()
    for entry in folder.iterdir():
        if not LICENCE_FILE.match(entry.name) or entry.is_symlink() and not inside(entry, folder):
            continue
        if entry.is_dir():
            for top, dirs, files in os.walk(entry, followlinks=False):
                paths.update(Path(top) / f for f in files)
        else:
            paths.add(entry)
    if package.get("license_file"):
        paths.add(folder / package["license_file"])
    paths = {p for p in paths if p.is_file() and inside(p, folder)}
    if is_slint(package):
        paths = {p for p in paths if p.name == f"{SLINT}.txt"}
    return sorted(paths, key=lambda p: str(p.relative_to(folder)).lower()), folder


def is_slint(package):
    return "LicenseRef-Slint" in (package.get("license") or "")


def header(package, name):
    source = read(Path(package["manifest_path"]).parent / name)
    found = re.match(r"\s*/\*(.*?)\*/", source, re.S)
    if not found:
        sys.exit(f"{package['name']}: no notice comment at the top of {name}")
    return found.group(1).strip("\n")


def has_chromium(package):
    folder = Path(package["manifest_path"]).parent / "src"
    for top, dirs, files in os.walk(folder, followlinks=False):
        for name in files:
            if name.endswith(".rs") and CHROMIUM in read(Path(top) / name):
                return True
    return False


class Texts:
    def __init__(self):
        self.seen = {}

    def block(self, label, text):
        key = hashlib.sha256(re.sub(r"\s+", " ", text).strip().encode()).hexdigest()
        if key in self.seen:
            return [f"Same text as {self.seen[key]}."]
        self.seen[key] = label
        return text.split("\n")


def fold(lines):
    out = []
    for line in lines:
        if len(line) <= WIDTH:
            out.append(line)
            continue
        indent = line[: len(line) - len(line.lstrip())]
        out += textwrap.wrap(
            line, WIDTH, initial_indent="", subsequent_indent=indent,
            break_long_words=False, break_on_hyphens=False,
        ) or [line]
    return out


def rule(title):
    return ["", "=" * 60, title, "=" * 60, ""]


def icons():
    rows = read(DATA / "icons.tsv").split("\n")
    head = rows[0].split("\t")
    return [dict(zip(head, row.split("\t"))) for row in rows[1:]]


def icon_head(icon):
    lines = [
        icon["name"],
        f"  File:      installer/app/assets/icons/{icon['name']}.png",
        f"  Source:    {icon['source']}",
        *[f"  Original:  {o.relative_to(ROOT)}" for o in sorted((DATA / "sources").glob(f"{icon['name']}.*"))],
        f"  Licence:   {icon['licence']}",
        f"  Copyright: {icon['copyright']}",
    ]
    lines.append(f"  Changes:   {icon.get('changes') or 'converted to a PNG and scaled to fit 64 x 64 px.'}")
    if icon.get("notice"):
        lines.append(f"  Notice:    {icon['notice']}")
    if icon["licence"].startswith("CC-BY-4.0"):
        lines.append("  Link:      https://creativecommons.org/licenses/by/4.0/")
    return lines


def crate_head(package):
    lines = [f"{package['name']} {package['version']}"]
    lines.append(f"  Licence:    {package.get('license') or 'see the files below'}")
    if package.get("repository"):
        lines.append(f"  Repository: {package['repository']}")
    if package.get("authors"):
        lines.append(f"  Authors:    {', '.join(package['authors'])}")
    return lines


def standard_for(package):
    expression = package.get("license") or ""
    ids = [i for i in re.split(r"[\s()/]+", expression) if i and i not in ("OR", "AND", "WITH")]
    where = f"{package['name']} {package['version']}: no licence file"
    if ids == ["MIT"]:
        sys.exit(f"{where}; MIT needs the copyright line, add scripts/notices/crates/{package['name']}.txt")
    if " AND " in expression or not ids:
        sys.exit(f"{where} for {expression!r}")
    if "Apache-2.0" in ids:
        return "Apache-2.0"
    if len(ids) == 1 and ids[0] in STANDARD:
        return ids[0]
    sys.exit(f"{where} and no standard text for {expression!r}")


def std_notices(texts):
    version = subprocess.run(["rustc", "-V"], capture_output=True, text=True, check=True).stdout.strip()
    sysroot = subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True, check=True).stdout.strip()
    lines = [
        f"Toolchain: {version}",
        "Licence:   MIT OR Apache-2.0, The Rust Project contributors (https://thanks.rust-lang.org).",
        "Standard texts in section 2.",
    ]
    page_path = Path(sysroot) / "share" / "doc" / "rust" / "COPYRIGHT-library.html"
    if not page_path.exists():
        return lines + ["The toolchain has no COPYRIGHT-library.html; see https://github.com/rust-lang/rust/blob/master/COPYRIGHT."]
    page = read(page_path)
    tag = lambda text: html.unescape(re.sub(r"<[^>]+>", "", text)).strip()
    lines += ["Source:    share/doc/rust/COPYRIGHT-library.html of the toolchain.", "", "In-tree files:"]
    in_tree, _, deps = page.partition('id="out-of-tree-dependencies"')
    for block in in_tree.split("<b>File/Directory:</b>")[1:]:
        where = tag(block.split("</p>", 1)[0])
        licence = re.search(r"<b>License:</b>(.*?)</p>", block, re.S)
        owners = [tag(c) for c in re.findall(r"<b>Copyright:</b>(.*?)</p>", block, re.S)]
        lines.append(f"  {where}: {tag(licence.group(1)) if licence else '?'}; " + "; ".join(owners))
    lines += ["", "Out-of-tree crates used to build the standard library:"]
    for block in deps.split("<h3>📦 ")[1:]:
        title = tag(block.split("</h3>", 1)[0])
        name, version = re.match(r"^(.+?)-(\d+\..*)$", title).groups()
        lines += ["", f"  {name} {version} (standard library)"]
        for field in ("Authors", "License"):
            value = re.search(rf"<b>{field}:</b>(.*?)</p>", block, re.S)
            if value:
                lines.append(f"    {field}: {tag(value.group(1))}")
        for file, text in re.findall(r"<summary><code>(.*?)</code></summary>\s*<pre>(.*?)</pre>", block, re.S):
            label = f"{name} {version} in the standard library ({tag(file)})"
            lines += ["", f"    --- {tag(file)} ---"] + texts.block(label, html.unescape(text).strip("\n"))
    return lines


def main():
    meta = json.loads(cargo("metadata", "--format-version", "1"))
    packages = {(p["name"], p["version"]): p for p in meta["packages"] if p["source"]}
    used = sorted(k for k in linked() if k in packages)
    unused = sorted(k for k in packages if k not in set(used))
    texts = Texts()
    full = ["WinOSRust third-party notices", ""] + EXE + ["", "Generated by scripts/third_party.py from Cargo.lock,", "the crate sources and scripts/notices/."]
    short = list(full[:1]) + [""] + EXE + ["", "Full licence texts: installer/app/assets/THIRD-PARTY.txt (shown in the About dialog)."]

    full += rule("1. WinOSRust") + texts.block("WinOSRust", read(ROOT / "LICENSE"))
    short += rule("1. WinOSRust") + ["MIT License, Copyright (c) 2026 AndresDvst. See LICENSE."]

    full += rule("2. Standard licence texts")
    for name in STANDARD:
        full += ["", f"--- {name} ---", ""] + texts.block(f"the standard {name} text in section 2", read(DATA / "licenses" / f"{name}.txt"))
    short += rule("2. Standard licence texts") + ["In THIRD-PARTY.txt: " + ", ".join(STANDARD) + "."]

    winutil = [
        "WinUtil",
        "  Project: https://github.com/ChrisTitusTech/winutil",
        "  Licence: MIT",
        "  Used:    tweaks and the functions that apply them, unchanged, tag 26.12.13.",
        "",
    ] + texts.block("WinUtil", read(DATA / "winutil.txt"))
    full += rule("3. WinUtil (Chris Titus Tech)") + winutil
    short += rule("3. WinUtil (Chris Titus Tech)") + winutil

    winget = texts.block("winget-cli return codes", read(DATA / "winget.txt"))
    full += rule("4. winget-cli return codes") + winget
    short += rule("4. winget-cli return codes") + winget

    runtime = [
        "",
        "Other logos are not part of winosrust.exe. WinOSRust shows the icon of the",
        "app when it is already installed, or downloads the logo once at run time",
        "from its owner (catalog field icon_download, checked by SHA-256) into",
        "%LOCALAPPDATA%\\WinOSRust\\icons. Without them it shows the initials.",
    ]
    full += rule("5. Icons") + [
        "The names and logos belong to their owners. WinOSRust is not affiliated",
        "with or endorsed by any of them.",
    ] + runtime
    short += rule("5. Icons") + runtime[1:]
    for icon in icons():
        head = icon_head(icon)
        full += [""] + head
        short += [""] + head
        for name in filter(None, icon["files"].split(",")):
            kind = "NOTICE" if "NOTICE" in name else "licence"
            full += ["", f"  --- upstream {kind} ---"] + texts.block(f"the {icon['name']} icon ({kind})", read(DATA / "icons" / name))

    intro = [
        f"Crates compiled into winosrust.exe for {TARGET}.",
        f"Slint is used under {SLINT}, the licence of the compiled winosrust.exe.",
    ]
    full += rule("6. Rust crates") + intro
    short += rule("6. Rust crates") + intro + [""]
    for key in used:
        package = packages[key]
        head = crate_head(package)
        full += [""] + head
        short += [f"{key[0]} {key[1]} - {package.get('license') or 'see THIRD-PARTY.txt'}"]
        files, folder = licence_files(package)
        override = DATA / "crates" / f"{key[0]}.txt"
        if is_slint(package):
            full += [f"  Used under {SLINT}."]
        if not files and override.exists():
            full += ["  No licence file in the crate; upstream LICENSE from its repository:", ""]
            full += texts.block(f"{key[0]} (upstream LICENSE)", read(override))
        elif not files:
            full += [f"  No licence file in the crate. Used under {standard_for(package)}; standard text in section 2."]
        for path in files:
            name = str(path.relative_to(folder))
            label = f"{key[0]} {key[1]} ({name})"
            full += ["", f"  --- {name} ---"] + texts.block(label, read(path))
        if key[0] in HEADERS:
            full += ["", f"  --- notice at the top of {HEADERS[key[0]]} ---"] + texts.block(f"{key[0]} ({HEADERS[key[0]]})", header(package, HEADERS[key[0]]))

    other = rule("7. Other crates in Cargo.lock") + [
        "Not compiled into winosrust.exe: build tools, test tools and other platforms.",
        "",
    ] + [f"{name} {version}" for name, version in unused]
    full += other
    short += other

    rust = std_notices(texts)
    full += rule("8. The Rust Standard Library") + rust
    short += rule("8. The Rust Standard Library") + rust[:3] + ["Full notices in THIRD-PARTY.txt."]

    chromium = [f"{name} {version}" for name, version in used if name.startswith("accesskit") and has_chromium(packages[(name, version)])]
    credit = rule("9. Chromium code in AccessKit") + [
        "These crates contain code adapted from Chromium. The crate packages do not",
        "ship this licence; it is LICENSE.chromium from https://github.com/AccessKit/accesskit",
        "at the matching release tags.",
        "",
    ] + [f"  {c}" for c in chromium]
    full += credit + [""] + texts.block("LICENSE.chromium", read(DATA / "chromium.txt"))
    short += credit

    OUT.write_text("\n".join(fold(full)).rstrip() + "\n", encoding="utf-8")
    NOTICES.write_text("\n".join(fold(short)).rstrip() + "\n", encoding="utf-8")
    print(f"{OUT.relative_to(ROOT)}: {len(used)} crates, {len(unused)} not linked")


if __name__ == "__main__":
    main()
