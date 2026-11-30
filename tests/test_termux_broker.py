import importlib.util
import os
import signal
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
HELPER = ROOT / "android/app/src/main/assets/dcode_termux_broker.py"
SPEC = importlib.util.spec_from_file_location("dcode_termux_broker", HELPER)
if SPEC is None or SPEC.loader is None:
    raise RuntimeError("could not load the Termux broker helper")
BROKER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BROKER)


def process_is_running(pid: int) -> bool:
    stat_path = Path(f"/proc/{pid}/stat")
    try:
        stat = stat_path.read_text(encoding="utf-8")
    except FileNotFoundError:
        return False
    state = stat[stat.rfind(")") + 2 :].split(maxsplit=1)[0]
    return state not in {"Z", "X"}


@unittest.skipUnless(sys.platform.startswith("linux"), "requires Linux /proc and process groups")
class TermuxBrokerProcessCleanupTests(unittest.TestCase):
    def test_spawn_cwd_must_be_inside_selected_project(self):
        with tempfile.TemporaryDirectory(prefix="dcode-project-") as temporary:
            root = Path(temporary)
            nested = root / ".dcode" / "worktrees" / "delegate"
            nested.mkdir(parents=True)
            sibling = root.parent / (root.name + "-other")
            sibling.mkdir()
            try:
                request = {
                    "program": "git",
                    "args": ["rev-parse", "HEAD"],
                    "env": {},
                    "cwd": str(nested),
                    "mode": "background",
                }
                validated = BROKER.validate_spawn(request, str(root))
                self.assertEqual(validated[-1], str(nested.resolve()))

                request["cwd"] = str(sibling)
                with self.assertRaisesRegex(ValueError, "inside the selected Project"):
                    BROKER.validate_spawn(request, str(root))

                outside = root.parent / (root.name + "-outside")
                outside.mkdir()
                link = root / "escape"
                link.symlink_to(outside, target_is_directory=True)
                request["cwd"] = str(link)
                with self.assertRaisesRegex(ValueError, "inside the selected Project"):
                    BROKER.validate_spawn(request, str(root))
                outside.rmdir()
            finally:
                sibling.rmdir()

    def test_background_process_keeps_stdout_and_stderr_separate(self):
        with tempfile.TemporaryDirectory(prefix="dcode-broker-bg-") as temporary:
            code = "import sys; sys.stdout.write('out\\n'); sys.stderr.write('err\\n')"
            process = BROKER.start_child(
                sys.executable,
                ["-c", code],
                os.environ.copy(),
                temporary,
                "background",
            )
            stdout, stderr = process.communicate(timeout=5)
            self.assertEqual(process.returncode, 0)
            self.assertEqual(stdout, b"out\n")
            self.assertEqual(stderr, b"err\n")

    def test_stdio_process_echoes_raw_lsp_frame_without_stderr_channel(self):
        with tempfile.TemporaryDirectory(prefix="dcode-broker-stdio-") as temporary:
            frame = b"Content-Length: 4\r\n\r\nping"
            process = BROKER.start_child(
                sys.executable,
                ["-c", "import sys; sys.stdout.buffer.write(sys.stdin.buffer.read())"],
                os.environ.copy(),
                temporary,
                "stdio",
            )
            stdout, stderr = process.communicate(input=frame, timeout=5)
            self.assertEqual(process.returncode, 0)
            self.assertEqual(stdout, frame)
            self.assertIsNone(stderr)

    def test_kills_descendants_after_group_leader_exits(self):
        leader_code = (
            "import subprocess,sys; "
            "child=subprocess.Popen([sys.executable,'-c','import time; time.sleep(60)']); "
            "print(child.pid, flush=True)"
        )
        leader = subprocess.Popen(
            [sys.executable, "-c", leader_code],
            stdout=subprocess.PIPE,
            text=True,
            start_new_session=True,
        )
        descendant_pid = None
        try:
            assert leader.stdout is not None
            descendant_pid = int(leader.stdout.readline().strip())
            leader.wait(timeout=5)
            self.assertTrue(process_is_running(descendant_pid), "test descendant exited too early")

            BROKER.terminate_group({"process": leader, "lock": threading.RLock()})

            deadline = time.monotonic() + 3
            while process_is_running(descendant_pid) and time.monotonic() < deadline:
                time.sleep(0.05)
            self.assertFalse(
                process_is_running(descendant_pid),
                "process-group descendant survived after its leader exited",
            )
        finally:
            try:
                os.killpg(leader.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            if leader.poll() is None:
                leader.kill()
                leader.wait(timeout=5)
            if leader.stdout is not None:
                leader.stdout.close()
            if descendant_pid is not None and process_is_running(descendant_pid):
                try:
                    os.kill(descendant_pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass


if __name__ == "__main__":
    unittest.main()
