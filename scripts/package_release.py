#!/usr/bin/env python3
"""Package and smoke-test the two native GitHub Release downloads."""

import argparse
import json
import os
import plistlib
import re
import shutil
import struct
import subprocess
import tempfile
import tomllib
import zipfile
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
TARGETS = {
    "win-x64": "x86_64-pc-windows-msvc",
    "mac-arm64": "aarch64-apple-darwin",
}
LICENSE_NAME = re.compile(
    r"^(licen[cs]e|copying|copyright|notice|ofl|unlicense)(?:[._-]|$)", re.I
)


def run(*args):
    subprocess.run(args, check=True)


def output(*args, **kwargs):
    return subprocess.check_output(args, text=True, encoding="utf-8", **kwargs)


def copy_third_party_notices(package, platform):
    pdfium = ROOT / "vendor/pdfium"
    pdfium_notices = package / "THIRD-PARTY/PDFium"
    shutil.copytree(pdfium / "licenses", pdfium_notices)
    for name in ("LICENSE", "VERSION"):
        shutil.copy2(pdfium / name, pdfium_notices / name)

    pet = ROOT / "crates/yejian-desktop/assets/pet"
    for name in ("LICENSE", "README.md", "TRADEMARKS.md"):
        shutil.copy2(pet / name, package / "THIRD-PARTY" / f"MolAstria-{name}")

    fonts = package / "THIRD-PARTY/Fonts"
    fonts.mkdir()
    source = ROOT / "crates/yejian-desktop/assets/fonts"
    for notice in (source / "README.md", *source.glob("Yejian*.txt")):
        shutil.copy2(notice, fonts)

    metadata = json.loads(output(
        "cargo", "metadata", "--locked", "--format-version", "1",
        "--filter-platform", TARGETS[platform], cwd=ROOT,
    ))
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    remaining = list(metadata["workspace_members"])
    reachable = set()
    while remaining:
        package_id = remaining.pop()
        if package_id in reachable:
            continue
        reachable.add(package_id)
        for dependency in nodes[package_id]["deps"]:
            if any(kind["kind"] is None for kind in dependency["dep_kinds"]):
                remaining.append(dependency["pkg"])

    notices = package / "THIRD-PARTY/Rust"
    notices.mkdir()
    catalog = ["Package\tLicense\tUpstream"]
    for crate in sorted((packages[key] for key in reachable), key=lambda p: (p["name"], p["version"])):
        if crate["source"] is None:
            continue
        name = f'{crate["name"]}-{crate["version"]}'
        origin = Path(crate["manifest_path"]).parent
        destination = notices / name
        catalog.append(f'{name}\t{crate["license"] or ""}\t{crate["repository"] or ""}')
        for license_file in origin.rglob("*"):
            if license_file.is_file() and LICENSE_NAME.match(license_file.name):
                target = destination / license_file.relative_to(origin)
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(license_file, target)
        if crate["license_file"]:
            license_file = origin / crate["license_file"]
            destination.mkdir(exist_ok=True)
            shutil.copy2(license_file, destination / license_file.name)
        if crate["license"] == "MPL-2.0":
            shutil.copytree(
                origin, destination / "source",
                ignore=shutil.ignore_patterns(".cargo-ok", ".cargo_vcs_info.json"),
            )
    (notices / "index.tsv").write_text("\n".join(catalog) + "\n", encoding="utf-8")


def assert_windows_x64(path):
    with path.open("rb") as binary:
        if binary.read(2) != b"MZ":
            raise ValueError(f"Expected a Windows binary: {path.name}")
        binary.seek(0x3C)
        binary.seek(struct.unpack("<I", binary.read(4))[0])
        if binary.read(6) != b"PE\0\0\x64\x86":
            raise ValueError(f"Expected a Windows x64 binary: {path.name}")


def package_windows(build, pdfium, package):
    for source in (build / "yejian-pdf.exe", build / "yejian-pdf-mcp.exe", pdfium / "pdfium.dll"):
        assert_windows_x64(source)
        shutil.copy2(source, package)
    return package / "yejian-pdf.exe", package / "yejian-pdf-mcp.exe"


def write_windows_zip(package, archive_path):
    # Some upstream archives use the Unix epoch for their file timestamps.
    with zipfile.ZipFile(
        archive_path, "w", compression=zipfile.ZIP_DEFLATED, strict_timestamps=False,
    ) as archive:
        for path in sorted(package.rglob("*")):
            if path.is_file():
                archive.write(path, path.relative_to(package.parent).as_posix())


def make_mac_icon(scratch, resources):
    # 1024 px master rendered from assets/icon.svg by scripts/make_icon.py.
    png = ROOT / "crates/yejian-desktop/assets/icon-1024.png"
    icon_set = scratch / "Yejian.iconset"
    icon_set.mkdir()
    for size in (16, 32, 128, 256, 512):
        for scale, suffix in ((1, ""), (2, "@2x")):
            dimension = str(size * scale)
            run("sips", "-z", dimension, dimension, png, "--out", icon_set / f"icon_{size}x{size}{suffix}.png")
    run("iconutil", "-c", "icns", "-o", resources / "Yejian.icns", icon_set)


def package_mac(build, pdfium, package, version):
    app = package / "页间 PDF.app"
    contents = app / "Contents"
    macos = contents / "MacOS"
    frameworks = contents / "Frameworks"
    resources = contents / "Resources"
    mcp_dir = package / "MCP"
    for directory in (macos, frameworks, resources, mcp_dir):
        directory.mkdir(parents=True)
    desktop = macos / "yejian-pdf"
    mcp = mcp_dir / "yejian-pdf-mcp"
    for source, destination in (
        (build / desktop.name, desktop),
        (build / mcp.name, mcp),
        (pdfium / "libpdfium.dylib", frameworks / "libpdfium.dylib"),
        (pdfium / "libpdfium.dylib", mcp_dir / "libpdfium.dylib"),
    ):
        if output("lipo", "-archs", source).strip() != "arm64":
            raise ValueError(f"Expected an Apple Silicon binary: {source.name}")
        shutil.copy2(source, destination)
        run("codesign", "--force", "--sign", "-", destination)
    make_mac_icon(package.parent, resources)
    with (contents / "Info.plist").open("wb") as info:
        plistlib.dump({
            "CFBundleDevelopmentRegion": "zh_CN",
            "CFBundleDisplayName": "页间 PDF",
            # "Alternate" offers the reader under Open With and never takes over a type.
            "CFBundleDocumentTypes": [{
                "CFBundleTypeName": name,
                "CFBundleTypeRole": "Viewer",
                "LSHandlerRank": "Alternate",
                **types,
            } for name, types in (
                ("PDF Document", {"LSItemContentTypes": ["com.adobe.pdf"]}),
                ("Book or Document", {"LSItemContentTypes": [
                    "org.idpf.epub-container",
                    "org.openxmlformats.wordprocessingml.document",
                    "public.html",
                    "public.plain-text",
                    "public.comma-separated-values-text",
                ]}),
                ("Picture", {"LSItemContentTypes": [
                    "public.png", "public.jpeg", "org.webmproject.webp", "com.compuserve.gif",
                    "com.microsoft.bmp", "public.tiff", "public.svg-image",
                ]}),
                # These have no system type.
                ("Markdown, FictionBook or Comic", {
                    "CFBundleTypeExtensions": ["md", "markdown", "fb2", "cbz"],
                }),
            )],
            "CFBundleExecutable": desktop.name,
            "CFBundleIconFile": "Yejian.icns",
            "CFBundleIdentifier": "io.github.felixjiashengfu.yejian-pdf.rust",
            "CFBundleName": "页间 PDF",
            "CFBundlePackageType": "APPL",
            "CFBundleShortVersionString": version,
            "CFBundleVersion": version,
            "LSApplicationCategoryType": "public.app-category.productivity",
            "NSHighResolutionCapable": True,
        }, info)
    run("codesign", "--force", "--sign", "-", app)
    run("codesign", "--verify", "--deep", "--strict", app)
    run("codesign", "--verify", "--strict", mcp)
    return desktop, mcp


def smoke_test(desktop, mcp, version, scratch):
    for program, name in ((desktop, "yejian-pdf"), (mcp, "yejian-pdf-mcp")):
        if output(program, "--version", cwd=scratch, timeout=20).strip() != f"{name} {version}":
            raise ValueError(f"Unexpected version from {program.name}")
    env = {**os.environ, "YEJIAN_DATA_DIR": str(scratch / "state")}
    env.pop("YEJIAN_PDFIUM_LIB_DIR", None)
    env.pop("YEJIAN_PDFIUM_PATH", None)
    report = output(mcp, "doctor", cwd=scratch, env=env, timeout=30)
    print(report)
    loaded = re.search(r"lib=(.+)\)$", report, re.M)
    if report.count("[OK]") != 5 or not loaded or not mcp.parent.samefile(Path(loaded[1]).parent):
        raise ValueError("The packaged MCP process did not load its bundled PDFium")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("platform", choices=TARGETS)
    parser.add_argument("--build-dir", type=Path, default=ROOT / "target/release")
    parser.add_argument("--output-dir", type=Path, default=ROOT / "target/release-packages")
    args = parser.parse_args()
    with (ROOT / "Cargo.toml").open("rb") as manifest:
        version = tomllib.load(manifest)["workspace"]["package"]["version"]
    package_name = f"Yejian-PDF-{version}-{args.platform}"
    destination = args.output_dir.resolve()
    destination.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as folder:
        scratch = Path(folder).resolve()
        package = scratch / package_name
        package.mkdir()
        pdfium = ROOT / "vendor/pdfium"
        build = args.build_dir.resolve()
        if args.platform == "win-x64":
            desktop, mcp = package_windows(build, pdfium, package)
        else:
            desktop, mcp = package_mac(build, pdfium, package, version)
        smoke_test(desktop, mcp, version, scratch)
        copy_third_party_notices(package, args.platform)
        shutil.copy2(ROOT / "LICENSE", package)
        revision = output("git", "rev-parse", "HEAD", cwd=ROOT).strip()
        (package / "BUILD.txt").write_text(f"{package_name}\nGit commit {revision}\n", encoding="utf-8")
        archive = destination / f"{package_name}.zip"
        if args.platform == "win-x64":
            write_windows_zip(package, archive)
        else:
            run("ditto", "-c", "-k", "--norsrc", "--keepParent", package, archive)


if __name__ == "__main__":
    main()
