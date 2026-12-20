#!/usr/bin/env python3
"""Offline shell integration tests with mocked build/package tools.
These do NOT compile Rust or create real AppImage/Flatpak packages.
Run: python3 tests/test_packaging_scripts.py
"""
import os
import shutil
import subprocess
import tempfile
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]

class PackagingScripts(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.base = Path(self.temp.name)
        self.project = self.base / "project"
        self.project.mkdir()
        for directory in ("src", "scripts", "packaging"):
            shutil.copytree(ROOT / directory, self.project / directory)
        for name in ("Cargo.toml", "build.rs", "LICENSE"):
            shutil.copy2(ROOT / name, self.project / name)
        self.bin = self.base / "bin"
        self.bin.mkdir()
        self.env = dict(os.environ, PATH=str(self.bin) + ":" + os.environ["PATH"],
                        TEST_BUILD_LOG=str(self.base / "build.log"))
        self.mock("cargo", """case "$1" in
          build) test -f Cargo.toml; mkdir -p target/release; cp /bin/true target/release/linux-media-player ;;
          generate-lockfile) touch Cargo.lock ;;
          vendor) mkdir -p vendor; printf '[source.crates-io]\\nreplace-with = "vendored-sources"\\n[source.vendored-sources]\\ndirectory = "vendor"\\n' ;;
          *) exit 2 ;;
        esac""")
        self.mock("rustc", "echo 'rustc 1.85.0 (mock)'")
        self.mock("pkg-config", "exit 0")
        self.mock("appimagetool", """test -x "$1/AppRun"
        test -x "$1/usr/bin/linux-media-player"
        test -f "$1/org.linuxmediaplayer.Player.desktop"
        test -f "$1/org.linuxmediaplayer.Player.svg"
        printf 'MOCK PACKAGE' > "$2" """)
        self.mock("flatpak", """case "$1" in
          remote-add|install) exit 0 ;;
          build-bundle) printf 'MOCK PACKAGE' > "$3" ;;
          *) exit 2 ;;
        esac""")
        self.mock("flatpak-builder", """for manifest in "$@"; do :; done
        stage="$(dirname "$(dirname "$manifest")")"
        test -f "$stage/.cargo/config.toml"
        test -f "$stage/Cargo.lock"
        test -d "$stage/vendor"
        echo "$stage" > "$TEST_BUILD_LOG" """)

    def mock(self, cmd, body):
        p = self.bin / cmd
        p.write_text("#!/bin/bash\nset -euo pipefail\n" + body + "\n")
        p.chmod(0o755)

    def run_script(self, name, success=True):
        p = subprocess.run(["bash", str(self.project / "scripts" / name)],
                           cwd=self.base, env=self.env, capture_output=True, text=True, timeout=30)
        if success:
            self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        else:
            self.assertNotEqual(p.returncode, 0, p.stdout + p.stderr)
        return p

    def test_linux_build_from_other_directory(self):
        self.run_script("build_linux.sh")
        self.assertTrue((self.project / "target/release/linux-media-player").is_file())

    def test_old_rust_fails_before_build(self):
        self.mock("rustc", "echo 'rustc 1.70.0 (mock)'")
        p = self.run_script("build_linux.sh", success=False)
        self.assertIn("too old", p.stderr)
        self.assertFalse((self.project / "target").exists())

    def test_appimage_stages_files(self):
        self.run_script("build_appimage.sh")
        out = self.project / "dist"
        package = next(out.glob("*.AppImage"))
        self.assertEqual(package.read_text(), "MOCK PACKAGE")

    def test_va_loader_selection(self):
        self.run_script("build_appimage.sh")
        root = self.project / "target/AppDir"
        (root / "usr/lib/va-fallback/libva.so.2").touch()
        launcher = root / "AppRun"
        launcher.write_text(launcher.read_text().replace('LD_TRACE_LOADED_OBJECTS=1', 'SIMULATE_TRACE=1'))
        binary = root / "usr/bin/linux-media-player"
        binary.write_text("""#!/bin/bash
if [[ -n "$SIMULATE_TRACE" ]]; then echo "$MOCK_TRACE"; exit 0; fi
echo "$KPLAYER_VA_STACK|$LIBVA_DRIVERS_PATH|$LD_LIBRARY_PATH"
""")
        for trace, stack in [("libva.so.2 => /lib64/libva.so.2", "system"),
                             ("libva.so.2 => not found", "bundled"),
                             ("libva.so.2 => /lib64/libva.so.2\\nlibva-x11.so.2 => not found", "bundled")]:
            env = dict(self.env, MOCK_TRACE=trace, LIBVA_DRIVERS_PATH="/custom/dri")
            result = subprocess.check_output([str(root / "AppRun")], env=env, text=True)
            self.assertTrue(result.startswith(stack + "|/custom/dri|"), result)
            self.assertEqual("va-fallback" in result, stack == "bundled")

    def test_appimage_missing_lib_fails(self):
        self.mock("ldd", "echo 'libmpv.so => not found'")
        p = self.run_script("build_appimage.sh", success=False)
        self.assertIn("Missing library dependency", p.stderr)
        self.assertFalse((self.project / "dist").exists())

    def test_flatpak_preserves_user_files_and_cleans_stage(self):
        config = self.project / ".cargo"
        config.mkdir()
        sentinel = config / "config.toml"
        sentinel.write_text("# keep my config")
        vend = self.project / "vendor"
        vend.mkdir()
        (vend / "keep.txt").write_text("keep")
        self.run_script("build_flatpak.sh")
        self.assertEqual(sentinel.read_text(), "# keep my config")
        self.assertEqual((vend / "keep.txt").read_text(), "keep")
        stage = Path((self.base / "build.log").read_text().strip())
        self.assertFalse(stage.exists(), "temporary source stage must be removed")
        self.assertEqual(next((self.project / "dist").glob("*.flatpak")).read_text(), "MOCK PACKAGE")

    def test_flatpak_cleanup_on_builder_failure(self):
        self.mock("flatpak-builder", """for manifest in "$@"; do :; done
        stage="$(dirname "$(dirname "$manifest")")"
        echo "$stage" > "$TEST_BUILD_LOG"
        exit 42""")
        p = self.run_script("build_flatpak.sh", success=False)
        self.assertEqual(p.returncode, 42)
        stage = Path((self.base / "build.log").read_text().strip())
        self.assertFalse(stage.exists())
        self.assertFalse((self.project / "dist").exists())

if __name__ == "__main__":
    unittest.main(verbosity=2)
