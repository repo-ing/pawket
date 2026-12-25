"""Offline installer regressions: real ZIPs, disposable folders, injected failures.

Run: python3 -m unittest discover -s scripts/install -p 'test_*.py' -v
No release downloads, Rust build, or changes to the user's installation.
"""

import hashlib
import os
from pathlib import Path
import shlex
import shutil
import stat
import subprocess
import tempfile
import unittest
from zipfile import ZipFile, ZipInfo


ROOT = Path(__file__).resolve().parents[2]
INSTALLER = ROOT / "install.sh"


def binary(version):
    return f"#!/bin/sh\nprintf 'pawket {version}\\n'\n".encode()


def executable(path, contents):
    path.write_text(contents, encoding="utf-8")
    path.chmod(0o755)


@unittest.skipUnless(shutil.which("unzip"), "the installer needs unzip")
class InstallerTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="pawket installer ")
        self.addCleanup(self.temp.cleanup)
        # Resolved, as the installer resolves it: macOS's temporary folder is a link.
        self.root = Path(self.temp.name).resolve()
        self.install = self.root / "app files" / "Pawket"
        self.bin = self.root / "command files"
        self.link = self.bin / "pawket"
        self.mocks = self.root / "mocks"
        self.mocks.mkdir()
        self.archive = self.root / "release.zip"
        self.make_archive()
        self.env = {
            **os.environ,
            "PATH": f"{self.mocks}{os.pathsep}{os.environ['PATH']}",
            "PAWKET_INSTALL_DIR": str(self.install),
            "PAWKET_BIN_DIR": str(self.bin),
            "PAWKET_ZIP": str(self.archive),
            "PAWKET_TEST_ARCHIVE": str(self.archive),
            "PAWKET_TEST_FAILURE": str(self.root / "failure-used"),
        }
        executable(self.mocks / "uname",
                   "#!/bin/sh\ncase \"$1\" in -s) echo \"${PAWKET_TEST_SYSTEM:-Linux}\";; -m) echo \"${PAWKET_TEST_MACHINE:-x86_64}\";; esac\n")
        executable(self.mocks / "sw_vers", "#!/bin/sh\necho \"$PAWKET_TEST_MACOS\"\n")
        # Never let a test accidentally contact GitHub, including the download path.
        executable(
            self.mocks / "curl",
            "#!/bin/sh\nset -eu\n"
            "case \"$2\" in\n"
            "  */pawket-*.zip) cp \"$PAWKET_TEST_ARCHIVE\" \"$4\";;\n"
            "  */SHA256SUMS) printf '%s  pawket-%s.zip\\n' \"$PAWKET_TEST_CHECKSUM\" \"${PAWKET_TEST_PLATFORM:-linux-x64}\" > \"$4\";;\n"
            "  *) echo 'Unexpected test URL' >&2; exit 99;;\n"
            "esac\n",
        )
        real_mv = shlex.quote(shutil.which("mv"))
        executable(
            self.mocks / "mv",
            "#!/bin/sh\nset -eu\n"
            "source=$1\n[ \"$1\" != -f ] || source=$2\n"
            "for destination do :; done\n"
            "case ${PAWKET_TEST_MOVE_FAILURE:-} in\n"
            "  install) match=$PAWKET_INSTALL_DIR;;\n"
            "  link|rollback) match=$PAWKET_BIN_DIR/pawket;;\n"
            "  *) match=;;\n"
            "esac\n"
            "if [ -n \"$match\" ] && [ \"$destination\" = \"$match\" ] && [ ! -f \"$PAWKET_TEST_FAILURE\" ]; then\n"
            "  touch \"$PAWKET_TEST_FAILURE\"; exit 73\n"
            "fi\n"
            "if [ \"${PAWKET_TEST_MOVE_FAILURE:-}\" = rollback ] && [ \"${source##*/}\" = previous ]; then exit 74; fi\n"
            f"{real_mv} \"$@\"\n"
            "if [ \"${PAWKET_TEST_SIGNAL:-}\" = after_install ] && [ \"${source##*/}\" = new ]; then kill -TERM \"$PPID\"; fi\n",
        )

    def make_archive(self, *, contents=None, mode=0o755, missing_binary=False, missing_start=False):
        with ZipFile(self.archive, "w") as archive:
            files = {"LICENSE": (b"license\n", 0o644), "extension/manifest.json": (b'{"version":"2"}', 0o644)}
            if not missing_binary:
                files["pawket"] = (contents if contents is not None else binary("2.0.0"), mode)
            if not missing_start:
                files["START.md"] = (b"New instructions\n", 0o644)
            for name, (data, file_mode) in files.items():
                entry = ZipInfo(f"Pawket/{name}")
                entry.create_system = 3
                entry.external_attr = (stat.S_IFREG | file_mode) << 16
                archive.writestr(entry, data)

    def old_install(self, *, marker=False, link=True):
        self.install.mkdir(parents=True)
        executable(self.install / "pawket", binary("1.0.0").decode())
        (self.install / "START.md").write_text("Old instructions\n")
        (self.install / "history.json").write_text('["keep my history"]')
        (self.install / "settings.json").write_text('{"folder":"my saves"}')
        (self.install / "downloads").mkdir()
        (self.install / "downloads" / "my video.mp4").write_bytes(b"USER VIDEO")
        (self.install / ".user-settings").write_text("keep this too")
        (self.install / "extension").mkdir()
        (self.install / "extension" / "manifest.json").write_text('{"version":"1"}')
        (self.install / "extension" / "personal-notes.txt").write_text("keep extension extras")
        if marker:
            (self.install / ".pawket-install").write_text("pawket-installer-v1\n")
        if link:
            self.bin.mkdir()
            self.link.symlink_to(self.install / "pawket")

    def run_installer(self, **changes):
        env = {**self.env, **changes}
        result = subprocess.run(["sh", str(INSTALLER)], cwd=self.root, env=env, text=True, capture_output=True, timeout=20)
        self.last_output = result.stdout + result.stderr
        return result

    def assert_version(self, version):
        result = subprocess.run([str(self.install / "pawket"), "--version"], capture_output=True, text=True, check=True)
        self.assertEqual(result.stdout, f"pawket {version}\n")

    def assert_user_data(self):
        self.assertEqual((self.install / "history.json").read_text(), '["keep my history"]')
        self.assertEqual((self.install / "settings.json").read_text(), '{"folder":"my saves"}')
        self.assertEqual((self.install / "downloads" / "my video.mp4").read_bytes(), b"USER VIDEO")
        self.assertEqual((self.install / ".user-settings").read_text(), "keep this too")
        self.assertEqual((self.install / "extension" / "personal-notes.txt").read_text(), "keep extension extras")

    def assert_clean(self):
        self.assertEqual(list(self.install.parent.glob(".pawket-install.*")), [])
        self.assertEqual(list(self.bin.glob(".pawket-link.*")), [])
        self.assertFalse((self.install.parent / ".Pawket.install-lock").exists())

    def test_new_install_and_immediately_usable_start_command(self):
        result = self.run_installer()
        self.assertEqual(result.returncode, 0, self.last_output)
        self.assert_version("2.0.0")
        self.assertEqual(self.link.resolve(), self.install / "pawket")
        self.assertEqual((self.install / ".pawket-install").read_text(), "pawket-installer-v1\n")
        command = next(line.split("Start it:", 1)[1].strip() for line in result.stdout.splitlines() if line.startswith("Start it:"))
        started = subprocess.run(["sh", "-c", command], env=self.env, capture_output=True, text=True, check=True)
        self.assertEqual(started.stdout, "pawket 2.0.0\n")
        self.assertIn("Add it to your PATH", result.stdout)
        self.assert_clean()

    def test_update_legacy_install_preserves_all_user_data(self):
        self.old_install()
        result = self.run_installer()
        self.assertEqual(result.returncode, 0, self.last_output)
        self.assert_version("2.0.0")
        self.assert_user_data()
        self.assertEqual((self.install / "extension" / "manifest.json").read_text(), '{"version":"2"}')
        self.assert_clean()

    def test_managed_install_can_recreate_missing_link(self):
        self.old_install(marker=True, link=False)
        result = self.run_installer()
        self.assertEqual(result.returncode, 0, self.last_output)
        self.assertTrue(self.link.is_symlink())
        self.assert_user_data()
        self.assert_clean()

    def test_relative_managed_link_is_accepted(self):
        self.old_install()
        self.link.unlink()
        self.link.symlink_to(os.path.relpath(self.install / "pawket", self.bin))
        self.assertEqual(self.run_installer().returncode, 0, self.last_output)
        self.assert_version("2.0.0")
        self.assert_clean()

    def test_download_checks_checksum_offline(self):
        checksum = hashlib.sha256(self.archive.read_bytes()).hexdigest()
        result = self.run_installer(PAWKET_ZIP="", PAWKET_TEST_CHECKSUM=checksum)
        self.assertEqual(result.returncode, 0, self.last_output)
        self.assert_version("2.0.0")
        self.assert_clean()

    def test_arm_linux_downloads_the_arm_build(self):
        checksum = hashlib.sha256(self.archive.read_bytes()).hexdigest()
        result = self.run_installer(PAWKET_ZIP="", PAWKET_TEST_CHECKSUM=checksum, PAWKET_TEST_MACHINE="aarch64",
                                    PAWKET_TEST_PLATFORM="linux-arm64")
        self.assertEqual(result.returncode, 0, self.last_output)
        self.assertIn("pawket-linux-arm64.zip", self.last_output)
        self.assert_version("2.0.0")
        # The x64 checksum line doesn't vouch for the ARM download.
        self.install_dir_reset()
        result = self.run_installer(PAWKET_ZIP="", PAWKET_TEST_CHECKSUM=checksum, PAWKET_TEST_MACHINE="aarch64")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("didn't match its checksum", self.last_output)

    def test_macs_get_the_build_their_macos_can_run(self):
        checksum = hashlib.sha256(self.archive.read_bytes()).hexdigest()
        for machine, macos, platform in (("arm64", "15.0", "macos-arm64"), ("arm64", "27.3", "macos-arm64"),
                                         ("arm64", "14.8.1", "macos-arm64-older"), ("arm64", "11.0", "macos-arm64-older"),
                                         ("x86_64", "14.8.1", "macos-x64")):
            with self.subTest(machine=machine, macos=macos):
                result = self.run_installer(PAWKET_ZIP="", PAWKET_TEST_CHECKSUM=checksum, PAWKET_TEST_SYSTEM="Darwin",
                                            PAWKET_TEST_MACHINE=machine, PAWKET_TEST_MACOS=macos,
                                            PAWKET_TEST_PLATFORM=platform)
                self.assertEqual(result.returncode, 0, self.last_output)
                self.assertIn(f"Downloading pawket-{platform}.zip", self.last_output)
                self.assert_version("2.0.0")
                self.install_dir_reset()

    def install_dir_reset(self):
        shutil.rmtree(self.install)
        self.link.unlink()

    def test_bad_checksum_preserves_previous_install(self):
        self.old_install()
        result = self.run_installer(PAWKET_ZIP="", PAWKET_TEST_CHECKSUM="0" * 64)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("checksum", self.last_output)
        self.assert_version("1.0.0")
        self.assert_user_data()
        self.assert_clean()

    def test_invalid_packages_preserve_previous_install(self):
        self.old_install()
        cases = [
            {"missing_binary": True},
            {"missing_start": True},
            {"mode": 0o644},
            {"contents": b"#!/bin/sh\nexit 42\n"},
            {"contents": b"#!/bin/sh\nprintf 'unrelated program\\n'\n"},
        ]
        for options in cases:
            with self.subTest(options=options):
                self.make_archive(**options)
                self.assertNotEqual(self.run_installer().returncode, 0)
                self.assert_version("1.0.0")
                self.assert_user_data()
                self.assert_clean()
        self.archive.write_bytes(b"not a zip file")
        self.assertNotEqual(self.run_installer().returncode, 0)
        self.assert_version("1.0.0")
        self.assert_clean()

    def test_unrelated_install_folder_is_preserved(self):
        self.old_install(link=False)
        self.assertNotEqual(self.run_installer().returncode, 0)
        self.assertIn("isn't an installer-managed", self.last_output)
        self.assert_version("1.0.0")
        self.assert_user_data()
        self.assert_clean()

    def test_foreign_executable_is_never_replaced(self):
        self.bin.mkdir()
        executable(self.link, "#!/bin/sh\necho 'another app'\n")
        original = self.link.read_bytes()
        self.assertNotEqual(self.run_installer().returncode, 0)
        self.assertEqual(self.link.read_bytes(), original)
        self.assertFalse(self.install.exists())
        self.assert_clean()

    def test_foreign_links_are_never_replaced(self):
        self.bin.mkdir()
        foreign = self.root / "another executable"
        foreign.write_text("another app")
        for target in (foreign, self.root / "missing executable", self.install / "pawket"):
            with self.subTest(target=target):
                self.link.symlink_to(target)
                self.assertNotEqual(self.run_installer().returncode, 0)
                self.assertEqual(os.readlink(self.link), str(target))
                self.assertFalse(self.install.exists())
                self.assert_clean()
                self.link.unlink()
        self.assertEqual(foreign.read_text(), "another app")

    def test_symlinked_install_is_refused(self):
        self.old_install()
        original = self.root / "real install"
        self.install.rename(original)
        self.install.symlink_to(original, target_is_directory=True)
        self.assertNotEqual(self.run_installer().returncode, 0)
        self.assertTrue(self.install.is_symlink())
        self.assertEqual((original / "pawket").read_bytes(), binary("1.0.0"))
        self.assert_clean()

    def test_release_overlay_does_not_follow_data_symlinks(self):
        self.old_install()
        foreign = self.root / "outside file"
        foreign.write_text("do not overwrite")
        (self.install / "extension" / "manifest.json").unlink()
        (self.install / "extension" / "manifest.json").symlink_to(foreign)
        self.assertNotEqual(self.run_installer().returncode, 0)
        self.assertEqual(foreign.read_text(), "do not overwrite")
        self.assert_version("1.0.0")
        self.assert_user_data()
        self.assert_clean()

    def test_marker_symlink_is_refused_without_writing_its_target(self):
        self.old_install()
        foreign = self.root / "outside marker"
        foreign.write_text("pawket-installer-v1\n")
        (self.install / ".pawket-install").symlink_to(foreign)
        self.assertNotEqual(self.run_installer().returncode, 0)
        self.assertEqual(foreign.read_text(), "pawket-installer-v1\n")
        self.assert_version("1.0.0")
        self.assert_clean()

    def test_failed_update_rename_restores_old_install(self):
        self.old_install()
        result = self.run_installer(PAWKET_TEST_MOVE_FAILURE="install")
        self.assertNotEqual(result.returncode, 0)
        self.assertTrue((self.root / "failure-used").exists())
        self.assert_version("1.0.0")
        self.assert_user_data()
        self.assertTrue(self.link.is_file())
        self.assert_clean()

    def test_link_failure_after_update_restores_old_install(self):
        self.old_install()
        result = self.run_installer(PAWKET_TEST_MOVE_FAILURE="link")
        self.assertNotEqual(result.returncode, 0)
        self.assert_version("1.0.0")
        self.assert_user_data()
        self.assertTrue(self.link.is_file())
        self.assert_clean()

    def test_link_failure_on_first_install_leaves_no_partial_install(self):
        self.assertNotEqual(self.run_installer(PAWKET_TEST_MOVE_FAILURE="link").returncode, 0)
        self.assertFalse(self.install.exists())
        self.assertFalse(self.link.is_symlink())
        self.assert_clean()

    def test_interrupt_after_replacement_restores_old_install(self):
        self.old_install()
        result = self.run_installer(PAWKET_TEST_SIGNAL="after_install")
        self.assertEqual(result.returncode, 143, self.last_output)
        self.assert_version("1.0.0")
        self.assert_user_data()
        self.assert_clean()

    def test_failed_rollback_keeps_recovery_copy(self):
        self.old_install()
        self.assertNotEqual(self.run_installer(PAWKET_TEST_MOVE_FAILURE="rollback").returncode, 0)
        backups = list(self.install.parent.glob(".pawket-install.*/previous"))
        self.assertEqual(len(backups), 1, self.last_output)
        self.assertEqual((backups[0] / "pawket").read_bytes(), binary("1.0.0"))
        self.assertEqual((backups[0] / "downloads" / "my video.mp4").read_bytes(), b"USER VIDEO")
        self.assertIn(str(backups[0]), self.last_output)

    def test_an_existing_lock_is_never_removed(self):
        self.install.parent.mkdir(parents=True)
        lock = self.install.parent / ".Pawket.install-lock"
        lock.mkdir()
        self.assertNotEqual(self.run_installer().returncode, 0)
        self.assertTrue(lock.is_dir())
        self.assertFalse(self.install.exists())

    def test_paths_with_spaces_and_shell_metacharacters(self):
        self.install = self.root / "app's $(do-not-run) files" / "Pawket"
        self.bin = self.root / "command's $(do-not-run) files"
        self.link = self.bin / "pawket"
        self.env["PAWKET_INSTALL_DIR"] = str(self.install)
        self.env["PAWKET_BIN_DIR"] = str(self.bin)
        result = self.run_installer()
        self.assertEqual(result.returncode, 0, self.last_output)
        command = next(line.split("Start it:", 1)[1].strip() for line in result.stdout.splitlines() if line.startswith("Start it:"))
        self.assertEqual(shlex.split(command), [str(self.link), "serve", "--open"])
        started = subprocess.run(["sh", "-c", command], env=self.env, capture_output=True, text=True, check=True)
        self.assertEqual(started.stdout, "pawket 2.0.0\n")
        self.assertEqual(started.stderr, "")
        self.assert_clean()


if __name__ == "__main__":
    unittest.main()
