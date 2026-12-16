#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Sign a distribution's stable feed from the local packages used for a published GitHub release. Only --publish updates GitHub."""

import argparse
import base64
import configparser
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[2]
SIGNER = ROOT / "target" / "release" / ("nectarlink-feed-signature.exe" if os.name == "nt" else "nectarlink-feed-signature")


def distribution(text):
    config = configparser.ConfigParser()
    config.read_string("[distribution]\n" + text)
    repository = config["distribution"]["repository"]
    if not re.fullmatch(r"[\w.-]+/[\w.-]+", repository, re.ASCII) or ".." in repository:
        raise SystemExit("Expected owner/repository in distribution.properties")
    return repository, config["distribution"].getint("build")


def package_kind(name, version):
    base = re.escape(version.partition("+")[0])
    match = re.fullmatch(
        rf"Nectarlink-{base}-((?:x64|arm64)-setup\.exe|android\.apk|(?:x86_64|aarch64)\.AppImage|linux-(?:x86_64|aarch64)\.tar\.gz)"
        rf"|nectarlink_{base}_((?:amd64|arm64)\.deb)|nectarlink-{base}-1\.((?:x86_64|aarch64)\.rpm)",
        name,
    )
    if not match or (name.endswith(".apk") and "+build." not in version):
        raise SystemExit(f"Unexpected package for {version}: {name}")
    return match[match.lastindex]


def merge_release(repository, release, version, packages, previous):
    tag = release["tag_name"]
    root = f"https://github.com/{repository}/releases"
    notes = f"{root}/tag/{tag}"
    if release["draft"] or release["prerelease"] or release["html_url"] != notes:
        raise SystemExit(f"{tag} must be a published full release of {repository}")

    files = {}
    if previous is not None:
        if previous["schema"] != 1 or previous["channel"] != "stable" or not previous["notes"].startswith(f"{root}/tag/"):
            raise SystemExit("Wrong distribution or channel in previous feed")
        old = previous["version"]
        base, _, build = version.partition("+build.")
        old_base, _, old_build = old.partition("+build.")
        if old == version:
            if previous["notes"] != notes:
                raise SystemExit("A different release already uses this build number")
        elif (tuple(map(int, base.split("."))) < tuple(map(int, old_base.split(".")))
              or int(build) <= int(old_build or 0) or previous["notes"] == notes):
            raise SystemExit(f"Increase the build number and use a new tag after {old}")
        for entry in previous["files"]:
            kind = package_kind(entry["name"], entry["version"])
            if kind in files or not entry["url"].startswith(f"{root}/download/") or not entry["notes"].startswith(f"{root}/tag/"):
                raise SystemExit(f"Unexpected package in previous feed: {entry['name']}")
            files[kind] = entry

    assets = {asset["name"]: asset for asset in release["assets"]}
    for path in packages:
        kind = package_kind(path.name, version)
        asset = assets.get(path.name)
        url = f"{root}/download/{tag}/{path.name}"
        if not asset or asset["browser_download_url"] != url:
            raise SystemExit(f"{path.name} is missing from {tag}")
        with path.open("rb") as package:
            digest = hashlib.file_digest(package, "sha256").hexdigest()
        if not asset["size"] or asset["size"] != path.stat().st_size or asset.get("digest") != f"sha256:{digest}":
            raise SystemExit(f"{path} does not match the published package")
        entry = dict(name=path.name, url=url, size=asset["size"], sha256=digest, version=version, notes=notes)
        current = files.get(kind)
        if current and current != entry:
            if current["version"] == version:
                raise SystemExit(f"{path.name} changed without a new build number")
            if current["sha256"] == digest:
                raise SystemExit(f"{path.name} is still the previous build")
        files[kind] = entry

    now = int(time.time())
    return {
        "schema": 1,
        "channel": "stable",
        "version": version,
        "notes": notes,
        "published": release["published_at"],
        "files": sorted(files.values(), key=lambda entry: entry["name"]),
        "seq": max(now, previous["seq"] + 1) if previous is not None else now,
        "signed_at": now,
    }


def verify_apk(path, version, certificate, env):
    if not certificate or not re.fullmatch(r"[0-9a-fA-F]{64}", certificate):
        raise SystemExit("Supply the trusted release key's --apk-certificate-sha256")
    base, _, build = version.partition("+build.")
    properties = configparser.ConfigParser()
    properties.read_string("[app]\n" + (ROOT / "android/app/version.properties").read_text(encoding="utf-8"))
    app = properties["app"]
    if not build or app["versionName"] != base:
        raise SystemExit("Expected a numbered APK from the current release")
    code = app.getint("versionCode") + int(build)
    badging = subprocess.check_output(["aapt2", "dump", "badging", path], env=env).decode("utf-8")
    if (not badging.startswith(f"package: name='app.nectarlink' versionCode='{code}' versionName='{version}'")
            or "application-debuggable" in badging):
        raise SystemExit(f"Expected the release APK for {version} ({code})")
    signer = "apksigner.bat" if os.name == "nt" else "apksigner"
    report = subprocess.check_output([signer, "verify", "--print-certs", path.name], cwd=path.parent, env=env).decode("utf-8")
    fingerprints = re.findall(r"certificate sha-256 digest: ([0-9a-f]{64})", report.lower())
    if "android debug" in report.lower() or set(fingerprints) != {certificate.lower()}:
        raise SystemExit("Expected the trusted Android release certificate")
    with zipfile.ZipFile(path) as apk:
        for abi in ("arm64-v8a", "x86_64"):
            if f"lib/{abi}/libnectarlink_ffi.so" not in apk.namelist():
                raise SystemExit(f"Missing {abi} core in the release APK")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    first = parser.add_mutually_exclusive_group()
    first.add_argument("--bootstrap", action="store_true", help="Seed the feed from the last unnumbered release before build 1")
    first.add_argument("--initial", action="store_true", help="Sign a first numbered build when there is no channels branch")
    parser.add_argument("--apk-certificate-sha256", help="Expected release certificate digest for Android packages")
    parser.add_argument("--signer", type=Path, default=SIGNER)
    parser.add_argument("--out", type=Path, default=ROOT / "target" / "stable.sig.json")
    parser.add_argument("--publish", action="store_true", help="Replace the verified stable.sig.json on the channels branch")
    parser.add_argument("--refresh", action="store_true", help="Sign an unchanged package list again before the feed expires")
    parser.add_argument("tag")
    parser.add_argument("packages", type=Path, nargs="*", help="Trusted local packages already uploaded to this release")
    args = parser.parse_args()
    if (args.initial or args.bootstrap) and (args.publish or args.refresh):
        parser.error("--publish and --refresh require an existing signed feed")

    repository, build = distribution((ROOT / "distribution.properties").read_text(encoding="utf-8"))
    base = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]
    if build < 1 or (args.bootstrap and build != 1):
        parser.error("Set a positive distribution build number. Only build 1 can bootstrap an unnumbered release.")
    if not args.packages:
        parser.error("Specify the local packages to sign")
    if not re.fullmatch(r"\d+\.\d+\.\d+", base) or not re.fullmatch(rf"v{re.escape(base)}(-canary\.[0-9a-f]{{8}})?", args.tag):
        parser.error(f"Expected v{base} or v{base}-canary.<8 hex digits>")
    version = base if args.bootstrap else f"{base}+build.{build}"
    api = f"repos/{repository}"
    env = {key: value for key, value in os.environ.items() if key != "FEED_SIGNING_KEY"}
    release = json.loads(subprocess.check_output(["gh", "api", f"{api}/releases/tags/{args.tag}"], env=env))
    if release["tag_name"] != args.tag:
        raise SystemExit(f"GitHub returned a different tag than {args.tag}")
    if not args.bootstrap and not args.refresh:
        source = json.loads(subprocess.check_output(["gh", "api", f"{api}/contents/distribution.properties?ref={args.tag}"], env=env))
        if distribution(base64.b64decode(source["content"]).decode()) != (repository, build):
            raise SystemExit("Use the distribution settings from the tagged build")

    with tempfile.TemporaryDirectory() as tmp:
        previous = None
        if args.initial or args.bootstrap:
            refs = json.loads(subprocess.check_output(["gh", "api", f"{api}/git/matching-refs/heads/channels"], env=env))
            if any(ref["ref"] == "refs/heads/channels" for ref in refs):
                raise SystemExit("A channels branch already exists. Update its signed feed instead.")
        else:
            blob = json.loads(subprocess.check_output(["gh", "api", f"{api}/contents/stable.sig.json?ref=channels"], env=env))
            envelope = Path(tmp) / "previous.sig.json"
            envelope.write_bytes(base64.b64decode(blob["content"]))
            previous = json.loads(subprocess.check_output([args.signer, "open", envelope], env=env))
            if not isinstance(previous, dict):
                raise SystemExit("Invalid signed feed on channels")
            if args.refresh:
                version = previous["version"]
            print(f"Previous stable.sig.json blob: {blob['sha']}")
        feed = merge_release(repository, release, version, args.packages, previous)
        if previous is not None:
            if previous["files"] == feed["files"] and not args.refresh:
                args.out.write_bytes(envelope.read_bytes())
                print("These packages are already published. Use --refresh to renew the signature.")
                return
            if previous["files"] != feed["files"] and args.refresh:
                raise SystemExit("A refresh cannot change the signed package list")
        for package in args.packages:
            if package.suffix == ".apk":
                verify_apk(package, version, args.apk_certificate_sha256, env)
        path = Path(tmp) / "stable.json"
        path.write_text(json.dumps(feed, indent=2) + "\n", encoding="utf-8")
        signed = Path(tmp) / "stable.sig.json"
        subprocess.run([args.signer, "seal", path, signed], check=True)
        content = signed.read_bytes()
        args.out.write_bytes(content)
        print(f"Wrote {args.out}")
        if args.publish:
            update = {
                "message": f"update the stable feed for {version}",
                "branch": "channels",
                "sha": blob["sha"],
                "content": base64.b64encode(content).decode("ascii"),
            }
            subprocess.run(
                ["gh", "api", "--method", "PUT", f"{api}/contents/stable.sig.json", "--input", "-", "--silent"],
                input=json.dumps(update).encode(), env=env, check=True,
            )
            print(f"Published {version} on {repository}'s channels branch")


if __name__ == "__main__":
    main()
