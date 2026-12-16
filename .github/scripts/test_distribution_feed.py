# SPDX-License-Identifier: GPL-3.0-or-later
import base64
import hashlib
import io
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
import zipfile
from unittest.mock import patch

import distribution_feed as feed


class DistributionTests(unittest.TestCase):
    repository = "owner/nectarlink"
    root = f"https://github.com/{repository}/releases"
    first = "v0.1.7-canary.ffee1122"
    next_tag = "v0.1.7-canary.0033aabb"

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.directory = Path(temp.name)
        self.windows = self.directory / "Nectarlink-0.1.7-x64-setup.exe"
        self.android = self.directory / "Nectarlink-0.1.7-android.apk"
        self.linux = self.directory / "nectarlink_0.1.7_arm64.deb"
        for package in [self.windows, self.android, self.linux]:
            package.write_bytes(package.name.encode())

    def release(self, tag, *packages):
        return {
            "tag_name": tag,
            "html_url": f"{self.root}/tag/{tag}",
            "draft": False,
            "prerelease": False,
            "published_at": "2026-12-16T10:51:05Z",
            "assets": [
                dict(name=p.name, size=p.stat().st_size, digest="sha256:" + hashlib.sha256(p.read_bytes()).hexdigest(),
                     browser_download_url=f"{self.root}/download/{tag}/{p.name}")
                for p in packages
            ],
        }

    def test_new_windows_build_keeps_the_other_offers_and_their_release_links(self):
        packages = [self.android, self.linux, self.windows]
        before = feed.merge_release(self.repository, self.release(self.first, *packages), "0.1.7+build.9", packages, None)
        self.windows.write_bytes(b"new installer")
        after = feed.merge_release(self.repository, self.release(self.next_tag, self.windows), "0.1.7+build.10", [self.windows], before)
        self.assertGreater(after["seq"], before["seq"])
        self.assertEqual(after["version"], "0.1.7+build.10")
        self.assertEqual(len(after["files"]), 3)
        for entry in after["files"]:
            if entry["name"] == self.windows.name:
                self.assertEqual(entry["version"], "0.1.7+build.10")
                self.assertEqual(entry["notes"], f"{self.root}/tag/{self.next_tag}")
                self.assertEqual(entry["sha256"], hashlib.sha256(b"new installer").hexdigest())
            else:
                self.assertIn(entry, before["files"])

    def test_a_release_can_add_an_apk_but_cannot_replace_it(self):
        release = self.release(self.first, self.windows, self.android)
        before = feed.merge_release(self.repository, release, "0.1.7+build.1", [self.windows], None)
        self.assertEqual([f["name"] for f in before["files"]], [self.windows.name])
        after = feed.merge_release(self.repository, release, before["version"], [self.android], before)
        self.assertEqual(len(after["files"]), 2)
        retry = feed.merge_release(self.repository, release, before["version"], [self.android], after)
        self.assertEqual(after["files"], retry["files"])
        self.android.write_bytes(b"different APK")
        with self.assertRaisesRegex(SystemExit, "changed"):
            feed.merge_release(self.repository, self.release(self.first, self.android), before["version"], [self.android], after)

    def test_a_new_tag_needs_a_new_build_and_new_binaries(self):
        before = feed.merge_release(self.repository, self.release(self.first, self.windows), "0.1.7+build.9", [self.windows], None)
        after = self.release(self.next_tag, self.windows)
        for version in ["0.1.7+build.8", "0.1.7+build.9", "0.1.7+build.10"]:
            with self.subTest(version=version), self.assertRaises(SystemExit):
                feed.merge_release(self.repository, after, version, [self.windows], before)
        with self.assertRaisesRegex(SystemExit, "Increase"):
            feed.merge_release(self.repository, self.release("v0.1.6"), "0.1.6+build.10", [self.android], before)

    def test_only_published_packages_matching_a_local_build_are_trusted(self):
        release = self.release(self.first, self.android)
        asset = release["assets"][0]
        for change in [
            {"draft": True}, {"prerelease": True}, {"assets": []},
            {"assets": [asset | {"digest": None}]},
            {"assets": [asset | {"browser_download_url": "https://github.com/another/project/releases/download/v0.1.7/" + self.android.name}]},
        ]:
            with self.subTest(change=change), self.assertRaises(SystemExit):
                feed.merge_release(self.repository, release | change, "0.1.7+build.1", [self.android], None)
        self.android.write_bytes(b"!" * self.android.stat().st_size)
        with self.assertRaisesRegex(SystemExit, "does not match"):
            feed.merge_release(self.repository, release, "0.1.7+build.1", [self.android], None)

    @patch("distribution_feed.subprocess.check_output")
    def test_apk_needs_the_right_build_release_certificate_and_both_cores(self, command):
        (self.directory / "android/app").mkdir(parents=True)
        (self.directory / "android/app/version.properties").write_text("versionName=0.1.7\nversionCode=107999\n")
        version = "0.1.7+build.1"
        certificate = "ab" * 32
        manifest = b"package: name='app.nectarlink' versionCode='108000' versionName='0.1.7+build.1'"
        signer = f"V2 Signer: certificate SHA-256 digest: {certificate}\n".encode()
        with patch.object(feed, "ROOT", self.directory):
            for bad in [manifest.replace(b"108000", b"107999"), manifest.replace(b"build.1", b"build.2"), manifest + b"\napplication-debuggable"]:
                command.side_effect = [bad]
                with self.assertRaisesRegex(SystemExit, "release APK"):
                    feed.verify_apk(self.android, version, certificate, {})
            for bad in [signer + b"CN=Android Debug", signer.replace(b"ab", b"cd")]:
                command.side_effect = [manifest, bad]
                with self.assertRaisesRegex(SystemExit, "certificate"):
                    feed.verify_apk(self.android, version, certificate, {})
            with zipfile.ZipFile(self.android, "w") as apk:
                apk.writestr("lib/arm64-v8a/libnectarlink_ffi.so", b"core")
            command.side_effect = [manifest, signer, manifest, signer]
            with self.assertRaisesRegex(SystemExit, "x86_64"):
                feed.verify_apk(self.android, version, certificate, {})
            with zipfile.ZipFile(self.android, "a") as apk:
                apk.writestr("lib/x86_64/libnectarlink_ffi.so", b"core")
            feed.verify_apk(self.android, version, certificate, {})

    def test_package_types_and_architectures_are_distinct(self):
        packages = [self.windows.name, "Nectarlink-0.1.7-arm64-setup.exe", self.android.name]
        for arch, deb_arch in [("aarch64", "arm64"), ("x86_64", "amd64")]:
            packages.extend([f"nectarlink_0.1.7_{deb_arch}.deb", f"nectarlink-0.1.7-1.{arch}.rpm",
                             f"Nectarlink-0.1.7-{arch}.AppImage", f"Nectarlink-0.1.7-linux-{arch}.tar.gz"])
        self.assertEqual(len({feed.package_kind(p, "0.1.7+build.1") for p in packages}), len(packages))
        for name in ["Nectarlink-0.1.7-android-debug.apk", "Nectarlink-0.1.6-android.apk", "SHA256SUMS.txt"]:
            with self.assertRaises(SystemExit):
                feed.package_kind(name, "0.1.7+build.1")

    def test_first_numbered_release_can_follow_an_unnumbered_windows_build(self):
        before = feed.merge_release(self.repository, self.release(self.first, self.windows), "0.1.7", [self.windows], None)
        after = feed.merge_release(self.repository, self.release(self.next_tag, self.android), "0.1.7+build.1", [self.android], before)
        self.assertEqual({entry["name"]: entry["version"] for entry in after["files"]}, {
            self.windows.name: "0.1.7", self.android.name: "0.1.7+build.1",
        })
        with self.assertRaises(SystemExit):
            feed.package_kind(self.android.name, "0.1.7")

    @patch("distribution_feed.subprocess.run")
    @patch("distribution_feed.subprocess.check_output")
    def test_never_start_over_when_channels_exists_or_verification_fails(self, command, seal):
        settings = f"repository={self.repository}\nbuild=1\n"
        (self.directory / "distribution.properties").write_text(settings)
        (self.directory / "Cargo.toml").write_text('[workspace.package]\nversion = "0.1.7"\n')
        release = json.dumps(self.release(self.first, self.windows))
        with patch.object(feed, "ROOT", self.directory):
            command.side_effect = [release, '[{"ref":"refs/heads/channels"}]']
            with patch("sys.argv", ["script", "--bootstrap", self.first, str(self.windows)]), self.assertRaisesRegex(SystemExit, "already exists"):
                feed.main()
            command.side_effect = [
                release, json.dumps({"content": base64.b64encode(settings.encode()).decode()}),
                '{"content":"e30="}', subprocess.CalledProcessError(1, "open"),
            ]
            with patch("sys.argv", ["script", self.first, str(self.windows)]), self.assertRaises(subprocess.CalledProcessError):
                feed.main()
            self.assertEqual(command.call_args.args[0][1], "open")
        seal.assert_not_called()

    @patch("sys.stderr", new_callable=io.StringIO)
    @patch("distribution_feed.subprocess.run")
    @patch("distribution_feed.subprocess.check_output")
    def test_publish_requires_a_previous_signed_feed(self, command, run, stderr):
        for mode in ["--bootstrap", "--initial"]:
            with patch("sys.argv", ["script", mode, self.first, "--publish"]), self.assertRaises(SystemExit):
                feed.main()
        command.assert_not_called()
        run.assert_not_called()

    @patch("sys.stdout", new_callable=io.StringIO)
    @patch("distribution_feed.subprocess.run")
    @patch("distribution_feed.subprocess.check_output")
    def test_an_unnumbered_feed_can_be_renewed_without_relabelling_the_installer(self, command, run, stdout):
        (self.directory / "distribution.properties").write_text(f"repository={self.repository}\nbuild=1\n")
        (self.directory / "Cargo.toml").write_text('[workspace.package]\nversion = "0.1.7"\n')
        release = self.release(self.first, self.windows)
        before = feed.merge_release(self.repository, release, "0.1.7", [self.windows], None)
        output = self.directory / "stable.sig.json"
        command.side_effect = [json.dumps(release), '{"sha":"old-sha","content":"e30="}', json.dumps(before)]

        def sign(args, **kwargs):
            renewed = json.loads(args[2].read_text())
            self.assertEqual(renewed["version"], "0.1.7")
            self.assertEqual(renewed["files"], before["files"])
            self.assertGreater(renewed["seq"], before["seq"])
            args[3].write_bytes(b"renewed")

        run.side_effect = sign
        argv = ["script", "--refresh", "--out", str(output), self.first, str(self.windows)]
        with patch.object(feed, "ROOT", self.directory), patch("sys.argv", argv):
            feed.main()
        self.assertEqual(output.read_bytes(), b"renewed")
        run.assert_called_once()

    @patch("sys.stdout", new_callable=io.StringIO)
    @patch.dict("os.environ", {"FEED_SIGNING_KEY": "test-key"})
    @patch("distribution_feed.subprocess.run")
    @patch("distribution_feed.subprocess.check_output")
    @patch("distribution_feed.verify_apk")
    def test_publish_compares_the_verified_blob_and_does_not_publish_twice(self, verify, command, run, stdout):
        before = feed.merge_release(self.repository, self.release(self.first, self.windows), "0.1.7", [self.windows], None)
        release = self.release(self.next_tag, self.android)
        settings = f"repository={self.repository}\nbuild=1\n"
        (self.directory / "distribution.properties").write_text(settings)
        (self.directory / "Cargo.toml").write_text('[workspace.package]\nversion = "0.1.7"\n')
        output = self.directory / "stable.sig.json"
        argv = ["script", "--publish", "--out", str(output), self.next_tag, str(self.android)]
        metadata = [json.dumps(release), json.dumps({"content": base64.b64encode(settings.encode()).decode()})]
        blob = {"sha": "original-sha", "content": base64.b64encode(b"original envelope").decode()}
        signed = {}

        def sign_or_publish(args, **kwargs):
            if args[1] == "seal":
                signed.update(json.loads(args[2].read_text()))
                args[3].write_bytes(b"signed release")
            else:
                self.assertEqual(args[:5], ["gh", "api", "--method", "PUT", f"repos/{self.repository}/contents/stable.sig.json"])
                self.assertNotIn("FEED_SIGNING_KEY", kwargs["env"])
                request = json.loads(kwargs["input"])
                self.assertEqual(request["branch"], "channels")
                self.assertEqual(request["sha"], "original-sha")
                self.assertEqual(base64.b64decode(request["content"]), b"signed release")

        run.side_effect = sign_or_publish
        with patch.object(feed, "ROOT", self.directory), patch("sys.argv", argv):
            command.side_effect = [*metadata, json.dumps(blob), json.dumps(before)]
            feed.main()
            verify.assert_called_once()
            self.assertEqual(run.call_count, 2)
            self.assertEqual(output.read_bytes(), b"signed release")
            self.assertEqual(len(signed["files"]), 2)
            for call in command.call_args_list:
                self.assertNotIn("FEED_SIGNING_KEY", call.kwargs["env"])
            run.reset_mock()
            blob = {"sha": "new-sha", "content": base64.b64encode(output.read_bytes()).decode()}
            command.side_effect = [*metadata, json.dumps(blob), json.dumps(signed)]
            feed.main()
            run.assert_not_called()
