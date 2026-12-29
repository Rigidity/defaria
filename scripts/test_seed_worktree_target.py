#!/usr/bin/env python3
"""Exercise the worktree seed with tiny Cargo projects without compiling Rust."""
from concurrent.futures import ThreadPoolExecutor
import ctypes
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().with_name("seed-worktree-target.sh")
DEP = Path("debug/build/bevy/hash/out/library")


def write(path, text=""):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


def private_bytes(path):
    # Darwin getattrlist(2), ATTR_CMNEXT_PRIVATESIZE with FSOPT_ATTR_CMN_EXTENDED.
    # du and st_blocks also count blocks shared with the seed.
    attrs = struct.pack("=HHIIIII", 5, 0, 0, 0, 0, 0, 0x8)
    result = ctypes.create_string_buffer(12)
    if ctypes.CDLL(None).getattrlist(os.fsencode(path), attrs, result, len(result), 0x20):
        raise unittest.SkipTest("no private size reporting on this volume")
    return struct.unpack("=IQ", result.raw)[1]


class Seed(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="seed test ")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.seed = self.root / "cache" / "seed"
        self.source = self.root / "source" / "target"
        self.target = self.root / "worktree" / "target"
        for checkout in (self.source.parent, self.target.parent):
            subprocess.run(["git", "init", "-q", checkout], check=True)
            shutil.copyfile(SCRIPT.parents[1] / "rust-toolchain.toml", checkout / "rust-toolchain.toml")
            write(checkout / "Cargo.toml", '[package]\nname = "defaria"\nversion = "0.1.0"\n')
            write(checkout / "src/lib.rs")
        write(self.source / "debug/.cargo-lock")
        write(self.source / DEP, "original")
        (self.source / DEP).chmod(0o755)
        os.utime(self.source / DEP, (1600000000, 1600000000))

    def invoke(self, save=False, fail=False, **overrides):
        env = dict(os.environ)
        for key in ("CARGO_TARGET_DIR", "CARGO_BUILD_BUILD_DIR", "GIT_DIR", "GIT_WORK_TREE"):
            env.pop(key, None)
        env["DEFARIA_TARGET_SEED"] = self.seed
        env.update(overrides)
        result = subprocess.run(
            [SCRIPT, "--save"] if save else [SCRIPT],
            cwd=self.source.parent if save else self.target.parent,
            env=env, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode != 0, fail, result.stdout + result.stderr)

    def test_save_merge_and_seed(self):
        self.invoke()
        self.assertFalse((self.target / "debug").exists())
        fingerprint = Path("debug/.fingerprint/bevy-123/lib-bevy")
        write(self.source / fingerprint, "dependency fingerprint")
        write(self.source / "CACHEDIR.TAG")
        write(self.source / "scenarios/shot.png")
        game = ("defaria", "build/defaria_core/out/test", "deps/libdefaria_client.rlib",
                "incremental/defaria_editor-123/part", ".fingerprint/defaria_server-123/lib")
        for name in game:
            write(self.source / "debug" / name)
        self.invoke(save=True)
        self.assertFalse((self.seed / "scenarios").exists())
        self.assertFalse(list(self.seed.rglob("*defaria*")))
        write(self.seed / "debug/deps/older.rlib")
        write(self.source / "debug/deps/newer.rlib")
        self.invoke(save=True)
        for name in game:
            write(self.seed / "debug" / name)
        write(self.target / "scenarios/keep")
        self.invoke()
        for name in ("CACHEDIR.TAG", "debug/.cargo-lock", "debug/deps/older.rlib",
                     "debug/deps/newer.rlib", "scenarios/keep"):
            self.assertTrue((self.target / name).is_file(), name)
        self.assertFalse(list(self.target.rglob("*defaria*")))
        for root in (self.source, self.seed, self.target):
            self.assertEqual((root / fingerprint).read_text(), "dependency fingerprint")
            info = (root / DEP).stat()
            self.assertEqual(info.st_nlink, 1)
            self.assertEqual(info.st_mtime, 1600000000)
            self.assertTrue(info.st_mode & 0o100)
        write(self.target / DEP, "changed")
        self.invoke()
        self.assertEqual((self.target / DEP).read_text(), "changed")
        self.assertEqual((self.seed / DEP).read_text(), "original")
        self.assertEqual((self.source / DEP).read_text(), "original")

    def test_plain_copy_without_clone_flags(self):
        # A Linux cp without GNU extensions must still preserve timestamps.
        tools = self.root / "bin"
        write(tools / "uname", "#!/bin/sh\necho Linux\n")
        write(tools / "cp", '#!/bin/sh\n[ "$1" = -Rpf ] || exit 1\nexec /bin/cp "$@"\n')
        for tool in tools.iterdir():
            tool.chmod(0o755)
        path = f"{tools}:{os.environ['PATH']}"
        self.invoke(save=True, PATH=path)
        self.invoke(PATH=path)
        self.assertEqual((self.target / DEP).stat().st_mtime, 1600000000)
        # Build scripts can leave read-only files, which a save replaces.
        (self.seed / DEP).chmod(0o444)
        self.invoke(save=True, PATH=path)
        write(self.target / DEP, "changed")
        self.assertEqual((self.seed / DEP).read_text(), "original")

    def fake_tool(self, name, body):
        tool = self.root / "bin" / name
        write(tool, "#!/bin/sh\n" + body)
        tool.chmod(0o755)
        return f"{tool.parent}:{os.environ['PATH']}"

    def test_copy_on_write_is_requested(self):
        write(self.source / "debug/other/file")
        for system, flag in (("Darwin", "-c"), ("Linux", "--reflink=auto")):
            with self.subTest(system=system):
                log = self.root / f"{system}.log"
                self.fake_tool("uname", f"echo {system}\n")
                path = self.fake_tool("cp", '[ "$2" = --version ] && exit 0\n'
                                      f'echo "$*" >> "{log}"\nshift\nexec /bin/cp "$@"\n')
                self.invoke(save=True, PATH=path)
                self.invoke(PATH=path)
                calls = log.read_text().splitlines()
                self.assertTrue(any("/debug/build/" in call for call in calls))
                for call in calls:
                    self.assertTrue(call.startswith(flag + " -Rpf "), call)
                shutil.rmtree(self.target)

    def test_existing_profile_is_kept(self):
        write(self.source / "release/.cargo-lock")
        self.invoke(save=True)
        write(self.target / "release/mine", "keep")
        self.invoke()
        self.assertEqual((self.target / DEP).read_text(), "original")
        self.assertEqual([p.name for p in (self.target / "release").iterdir()], ["mine"])

    def test_lock_during_copy(self):
        # Probe the lock independently while cp runs. No timing assumptions.
        path = self.fake_tool("cp", """[ "$2" = --version ] && exit 1
python3 - <<'PYTHON' || exit 1
import fcntl, os
parent = os.path.dirname(os.environ["DEFARIA_TARGET_SEED"])
fd = os.open(parent, os.O_RDONLY)
if os.environ["OP"] == "read":
    fcntl.flock(fd, fcntl.LOCK_SH | fcntl.LOCK_NB)
try:
    mode = fcntl.LOCK_EX if os.environ["OP"] == "read" else fcntl.LOCK_SH
    fcntl.flock(fd, mode | fcntl.LOCK_NB)
except BlockingIOError:
    pass
else:
    raise SystemExit("seed is unlocked")
PYTHON
exec /bin/cp "$@"
""")
        self.invoke(save=True, PATH=path, OP="save")
        self.invoke(PATH=path, OP="read")

    def test_failed_copies_are_discarded(self):
        self.invoke(save=True)
        # Interrupt a copy or run out of space after creating debug/.
        for failure in ("exit 1", 'kill -TERM "$PPID"'):
            with self.subTest(failure=failure):
                path = self.fake_tool("cp", '[ "$2" = --version ] && exit 1\n'
                                      'for dest do :; done\nmkdir -p "$dest/debug"\n' + failure)
                self.invoke(fail=True, PATH=path)
                self.invoke(save=True, fail=True, PATH=path)
                self.assertFalse((self.target / "debug").exists())
                self.assertFalse(list(self.root.rglob(".defaria-seed.*")))
                self.assertEqual((self.seed / DEP).read_text(), "original")
        self.invoke()
        self.assertEqual((self.target / DEP).read_text(), "original")

    def test_retry_cleans_abandoned_worktree_copy(self):
        self.invoke(save=True)
        path = self.fake_tool("cp", '[ "$2" = --version ] && exit 1\n'
                              '/bin/cp "$@" || exit 1\nkill -KILL "$PPID"\n')
        self.invoke(fail=True, PATH=path)
        self.assertFalse((self.target / "debug").exists())
        self.invoke()
        self.assertEqual((self.target / DEP).read_text(), "original")
        self.assertFalse(list(self.target.glob(".defaria-seed.*")))

    def test_concurrent_runs(self):
        # Two saves and two seeds of one worktree, all at once, with copies
        # slow enough to overlap if the locks didn't keep them apart.
        self.invoke(save=True)
        write(self.source / "debug/deps/newer.rlib")
        path = self.fake_tool("cp", '[ "$2" = --version ] && exit 1\n'
                              'sleep 0.2\nexec /bin/cp "$@"\n')
        with ThreadPoolExecutor() as pool:
            runs = [pool.submit(self.invoke, save=save, PATH=path)
                    for save in (True, False, True, False)]
        for run in runs:
            run.result()
        for root in (self.source, self.seed, self.target):
            self.assertEqual((root / DEP).read_text(), "original")
        self.assertTrue((self.seed / "debug/deps/newer.rlib").is_file())
        self.assertFalse(list(self.root.rglob(".defaria-seed.*")))

    def test_failed_dependency_batch(self):
        self.invoke(save=True)
        write(self.source / DEP, "updated")
        path = self.fake_tool("cp", 'for dest do :; done\n'
                              'case "$dest" in */build/) exit 1;; esac\nexec /bin/cp "$@"\n')
        self.invoke(save=True, fail=True, PATH=path)
        self.assertEqual((self.seed / DEP).read_text(), "original")

    def test_recover_seed_when_publication_fails(self):
        self.invoke(save=True)
        write(self.source / DEP, "updated")
        path = self.fake_tool("mv", 'case "$1" in */new)\n'
                    '  if [ "$INTERRUPT" = yes ]; then kill -KILL "$PPID"; fi\n'
                    '  exit 1;;\nesac\nexec /bin/mv "$@"\n')
        self.invoke(save=True, fail=True, PATH=path, INTERRUPT="no")
        self.assertEqual((self.seed / DEP).read_text(), "original")
        self.invoke(save=True, fail=True, PATH=path, INTERRUPT="yes")
        # Even if putting the old seed back fails too, it isn't deleted.
        broken = self.fake_tool("mv", "exit 1\n")
        self.invoke(fail=True, PATH=broken)
        self.fake_tool("mv", 'exec /bin/mv "$@"\n')
        self.invoke()
        self.assertEqual((self.target / DEP).read_text(), "original")
        self.assertFalse(list(self.root.rglob(".defaria-seed.*")))
        self.invoke(save=True)
        self.assertEqual((self.seed / DEP).read_text(), "updated")

    def test_deleted_seed_stays_deleted(self):
        # Killed after publishing, while deleting the old seed.
        self.invoke(save=True)
        path = self.fake_tool("rm", 'case "$2" in */old)\n'
                              '  /bin/rm -rf "$2/debug/.cargo-lock"\n'
                              '  kill -KILL "$PPID"; exit 1;;\nesac\nexec /bin/rm "$@"\n')
        self.invoke(save=True, fail=True, PATH=path)
        self.assertTrue((self.seed / DEP).is_file())
        shutil.rmtree(self.seed)
        self.invoke()
        self.assertFalse((self.target / "debug").exists())
        self.assertFalse(self.seed.exists())
        self.assertFalse(list(self.root.rglob(".defaria-seed.*")))

    def test_reject_aliased_target(self):
        alias = self.source.with_name("TARGET")
        if not alias.exists():
            self.skipTest("case-sensitive filesystem")
        game = self.source / "debug/defaria"
        write(game, "keep")
        for seed in (alias, alias / "nested"):
            self.invoke(save=True, fail=True, DEFARIA_TARGET_SEED=seed)
            self.assertEqual(game.read_text(), "keep")

    def test_bad_profile_does_not_replace_a_good_seed(self):
        self.invoke(save=True)
        write(self.source / DEP, "updated")
        (self.source / "release/.cargo-lock").mkdir(parents=True)
        self.invoke(save=True, fail=True)
        self.assertEqual((self.seed / DEP).read_text(), "original")
        self.assertFalse((self.seed / "release").exists())

    def test_seed_with_file_in_place_of_profile(self):
        write(self.seed / "debug")
        self.invoke(fail=True)
        self.assertFalse((self.target / "debug").exists())

    def test_recover_empty_stage_only(self):
        stage = self.seed.parent / ".defaria-seed.seed"
        stage.mkdir(parents=True)
        self.invoke(save=True)
        self.assertFalse(stage.exists())
        write(stage / "unrelated", "keep")
        self.invoke(save=True, fail=True)
        self.assertEqual((stage / "unrelated").read_text(), "keep")

    def test_file_in_place_of_dependency_directory(self):
        write(self.source / "debug/deps")
        self.invoke(save=True, fail=True)
        self.assertFalse(self.seed.exists())
        write(self.seed / "debug/.cargo-lock")
        write(self.seed / "debug/deps")
        self.invoke(fail=True)
        self.assertFalse((self.target / "debug").exists())

    @unittest.skipUnless(sys.platform == "darwin", "requires macOS tools")
    def test_corrupt_library(self):
        self.invoke(save=True)
        lib = Path("debug/libexample.dylib")
        write(self.seed / lib, "corrupt")
        self.invoke(fail=True)
        self.assertFalse((self.target / "debug").exists())
        (self.seed / lib).unlink()
        write(self.source / lib, "corrupt")
        self.invoke(save=True, fail=True)
        self.assertFalse((self.seed / lib).exists())

    def test_malformed_seed(self):
        write(self.seed / "debug/deps/defaria-stale")
        self.invoke(fail=True)
        self.assertFalse((self.target / "debug").exists())
        self.invoke(save=True, fail=True)
        self.assertTrue((self.seed / "debug/deps/defaria-stale").is_file())

    @unittest.skipUnless(sys.platform == "darwin", "requires macOS tools")
    def test_relocating_a_library_keeps_most_of_it_shared(self):
        lib = Path("debug/libexample.dylib")
        subprocess.run(["cc", "-dynamiclib", "-Wl,-headerpad_max_install_names",
                        "-x", "c", "-", "-o", self.source / lib],
                       input=b"const char payload[4 << 20] = {1};", check=True)
        probe = self.root / "clone"
        subprocess.run(["cp", "-c", self.source / lib, probe], check=True)
        if private_bytes(probe) != 0:
            self.skipTest("no copy-on-write on this volume")
        self.invoke(save=True)
        self.invoke()
        installed = self.target / lib
        subprocess.run(["codesign", "--verify", installed], check=True)
        self.assertLess(private_bytes(installed), installed.stat().st_size // 4)

    @unittest.skipUnless(sys.platform == "darwin", "requires macOS tools")
    def test_dylib_is_local_and_signed_before_publication(self):
        # Only the profile's incremental directory is excluded from discovery.
        self.target = self.root / "incremental/target"
        (self.root / "worktree").rename(self.target.parent)
        lib = Path("debug/libexample.dylib")
        subprocess.run(["cc", "-dynamiclib", "-Wl,-headerpad_max_install_names",
                        "-x", "c", "-", "-o", self.source / lib],
                       input=b"int example(void) {return 0;}", check=True)
        nested = Path("debug/build/example/hash/out") / lib.name
        (self.source / nested).parent.mkdir(parents=True)
        shutil.copy2(self.source / lib, self.source / nested)
        self.invoke(save=True)
        self.invoke(fail=True, PATH=self.fake_tool("codesign", "exit 1\n"))
        self.assertFalse((self.target / "debug").exists())
        for repair in (False, True):
            if repair:
                shutil.copy2(self.source / lib, self.target / nested)
                # Kill the relocation helper with its scratch copy still present.
                before = set(self.target.rglob("*"))
                self.invoke(fail=True, PATH=self.fake_tool("codesign", 'kill -KILL "$PPID"; exit 1\n'))
                self.assertEqual(set(self.target.rglob("*")), before)
                self.assertEqual((self.target / nested).read_bytes(), (self.source / lib).read_bytes())
                # A rebuild that replaced the file while signing must win.
                tool = self.fake_tool("codesign", """
cp -p "$BUILT" "$BUILT.new" && mv "$BUILT.new" "$BUILT" || exit 1
exec /usr/bin/codesign "$@"
""")
                self.invoke(fail=True, PATH=tool, BUILT=self.target / nested)
                self.assertEqual((self.target / nested).read_bytes(), (self.source / lib).read_bytes())
            self.invoke()
            for path in (lib, nested):
                installed = self.target / path
                name = subprocess.check_output(["otool", "-D", installed], text=True)
                self.assertEqual(name.splitlines()[1], str(installed))
                self.assertEqual(installed.stat().st_mtime_ns, (self.source / lib).stat().st_mtime_ns)
                subprocess.run(["codesign", "--verify", installed], check=True)
                self.assertEqual((self.seed / path).read_bytes(), (self.source / lib).read_bytes())
        # A link to another checkout's build must not get that build renamed.
        original = (self.source / lib).read_bytes()
        shutil.rmtree(self.target / "debug")
        (self.target / "debug").symlink_to(self.source / "debug")
        self.invoke()
        self.assertEqual((self.source / lib).read_bytes(), original)

    def test_reject_shared_directories_and_links(self):
        self.invoke(fail=True, CARGO_TARGET_DIR=self.source)
        self.invoke(fail=True, CARGO_BUILD_BUILD_DIR=self.source)
        self.invoke(save=True, fail=True, DEFARIA_TARGET_SEED=self.source / "nested")
        self.invoke(save=True)
        self.target.symlink_to(self.source)
        self.invoke(fail=True)
        self.target.unlink()
        # Copying a linked deps/ would publish a seed without dependencies.
        (self.source / "debug/deps").symlink_to(self.source / "debug/build")
        self.invoke(save=True, fail=True)
        self.assertFalse((self.seed / "debug/deps").exists())
        (self.seed / "debug/deps").symlink_to(self.source / "debug")
        self.invoke(fail=True)
        self.assertFalse((self.target / "debug").exists())


if __name__ == "__main__":
    unittest.main()
