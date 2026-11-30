import importlib.util
import json
import os
import socket
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
HELPER = ROOT / "android/app/src/main/assets/dcode_termux_broker.py"
SPEC = importlib.util.spec_from_file_location("dcode_termux_broker", HELPER)
BROKER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BROKER)
PROTOCOL_VERSION = 2


def read_json_line(sock, limit=256 * 1024):
    data = bytearray()
    while len(data) <= limit:
        byte = sock.recv(1)
        if not byte:
            raise EOFError("socket closed")
        if byte == b"\n":
            return json.loads(data.decode("utf-8"))
        data.extend(byte)
    raise ValueError("frame exceeds limit")


def send_json_line(sock, value):
    sock.sendall(json.dumps(value, separators=(",", ":")).encode() + b"\n")


class BrokerHarness:
    def __init__(self, workspace):
        self.workspace = str(workspace)
        self.listener = socket.socket()
        self.listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.listener.bind(("127.0.0.1", 0))
        self.listener.listen()
        self.listener.settimeout(3)
        self.bootstrap = "a1" * 32
        self.session = "b2" * 32
        startup = {
            "host": "127.0.0.1",
            "port": self.listener.getsockname()[1],
            "token": self.bootstrap,
            "workspace": self.workspace,
        }
        self.process = subprocess.Popen(
            [sys.executable, str(HELPER)],
            stdin=subprocess.PIPE,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        self.process.stdin.write(json.dumps(startup).encode() + b"\n")
        self.process.stdin.close()
        self.control, _ = self.listener.accept()
        self.control.settimeout(3)
        hello = read_json_line(self.control, 16 * 1024)
        if hello != {"type": "control", "version": PROTOCOL_VERSION, "token": self.bootstrap}:
            raise AssertionError(f"unexpected helper handshake: {hello}")
        send_json_line(self.control, {"ok": True, "version": PROTOCOL_VERSION, "session_token": self.session})
        self.next_id = 1

    def request(self, op, **fields):
        request_id = self.next_id
        self.next_id += 1
        send_json_line(self.control, {"version": PROTOCOL_VERSION, "request_id": request_id, "op": op, **fields})
        response = read_json_line(self.control)
        if response.get("request_id") != request_id:
            raise AssertionError(f"response ID mismatch: {response}")
        return response

    def spawn(self, program, args, mode):
        response = self.request(
            "spawn",
            program=program,
            args=args,
            env={},
            cwd=self.workspace,
            mode=mode,
        )
        if response.get("ok") is not True:
            raise AssertionError(f"spawn failed: {response}")
        return response["child_id"]

    def open_stdio(self, child_id):
        stream, _ = self.listener.accept()
        stream.settimeout(3)
        hello = read_json_line(stream, 16 * 1024)
        if hello != {
            "type": "stdio",
            "version": PROTOCOL_VERSION,
            "token": self.session,
            "child_id": child_id,
        }:
            raise AssertionError(f"unexpected stdio handshake: {hello}")
        send_json_line(stream, {"ok": True})
        return stream

    def open_background_channels(self, child_id):
        channels = {}
        for _ in range(2):
            stream, _ = self.listener.accept()
            stream.settimeout(3)
            hello = read_json_line(stream, 16 * 1024)
            channel = hello.get("channel")
            if hello != {
                "type": "background",
                "version": PROTOCOL_VERSION,
                "token": self.session,
                "child_id": child_id,
                "channel": channel,
            } or channel not in {"stdout", "stderr"} or channel in channels:
                stream.close()
                raise AssertionError(f"unexpected background channel handshake: {hello}")
            send_json_line(stream, {"ok": True})
            channels[channel] = stream
        return channels

    def close(self):
        try:
            self.control.close()
        except Exception:
            pass
        try:
            self.process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.process.terminate()
            self.process.wait(timeout=5)
        self.listener.close()


class TermuxBrokerTests(unittest.TestCase):
    def test_authentication_rejection(self):
        listener = socket.socket()
        listener.bind(("127.0.0.1", 0))
        listener.listen()
        listener.settimeout(3)
        token = "cc" * 32
        workspace = tempfile.mkdtemp(prefix="dcode-broker-auth-")
        process = subprocess.Popen(
            [sys.executable, str(HELPER)],
            stdin=subprocess.PIPE,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        process.stdin.write(json.dumps({
            "host": "127.0.0.1",
            "port": listener.getsockname()[1],
            "token": token,
            "workspace": workspace,
        }).encode() + b"\n")
        process.stdin.close()
        peer, _ = listener.accept()
        hello = read_json_line(peer, 16 * 1024)
        self.assertEqual(hello["token"], token)
        peer.close()  # A Dcode listener that rejects the bootstrap credential.
        self.assertEqual(process.wait(timeout=3), 1)
        listener.close()

    def test_wrong_workspace_and_invalid_mode_are_rejected(self):
        with tempfile.TemporaryDirectory(prefix="dcode-broker-workspace-") as temporary:
            root = Path(temporary)
            nested = root / ".dcode" / "worktrees" / "delegate"
            nested.mkdir(parents=True)
            sibling = root.parent / (root.name + "-outside")
            outside = root.parent / (root.name + "-symlink-target")
            sibling.mkdir()
            outside.mkdir()
            try:
                valid = {
                    "program": sys.executable,
                    "args": ["-c", "pass"],
                    "env": {},
                    "cwd": str(nested),
                    "mode": "stdio",
                }
                self.assertEqual(BROKER.validate_spawn(valid, str(root))[-1], str(nested.resolve()))

                valid["cwd"] = str(sibling)
                with self.assertRaisesRegex(ValueError, "inside the selected Project"):
                    BROKER.validate_spawn(valid, str(root))

                link = root / "escape"
                link.symlink_to(outside, target_is_directory=True)
                valid["cwd"] = str(link)
                with self.assertRaisesRegex(ValueError, "inside the selected Project"):
                    BROKER.validate_spawn(valid, str(root))

                valid["cwd"] = str(root)
                valid["mode"] = "shell"
                with self.assertRaisesRegex(ValueError, "invalid process mode"):
                    BROKER.validate_spawn(valid, str(root))
            finally:
                sibling.rmdir()
                outside.rmdir()

    def test_process_uses_exact_selected_project_directory(self):
        with tempfile.TemporaryDirectory(prefix="dcode-broker-direct-project-") as temporary:
            workspace = Path(temporary)
            marker = workspace / "cwd-proof.txt"
            harness = BrokerHarness(workspace)
            stream = None
            try:
                child_id = harness.spawn(
                    sys.executable,
                    ["-c", "import pathlib,sys; pathlib.Path(sys.argv[1]).write_text(str(pathlib.Path.cwd()))", str(marker)],
                    "stdio",
                )
                stream = harness.open_stdio(child_id)
                deadline = time.monotonic() + 3
                status = harness.request("status", child_id=child_id)
                while status.get("running") and time.monotonic() < deadline:
                    time.sleep(0.02)
                    status = harness.request("status", child_id=child_id)
                self.assertTrue(status.get("ok"), status)
                self.assertFalse(status.get("running"), status)
                self.assertEqual(status.get("exit_code"), 0)
                self.assertEqual(marker.read_text(), str(workspace.resolve()))
                self.assertEqual(marker.parent, workspace)
            finally:
                if stream is not None:
                    stream.close()
                harness.close()

    def test_oversized_and_malformed_frames_are_rejected(self):
        receiver, sender = socket.socketpair()
        sender.sendall(b"123456789")
        with self.assertRaisesRegex(ValueError, "exceeds limit"):
            BROKER.recv_json_line(receiver, limit=8)
        receiver.close()
        sender.close()

        receiver, sender = socket.socketpair()
        sender.sendall(b"{not-json}\n")
        with self.assertRaises(json.JSONDecodeError):
            BROKER.recv_json_line(receiver)
        receiver.close()
        sender.close()

    def test_malformed_and_oversized_control_frames_stop_helper(self):
        for frame in (b"{not-json}\n", b"x" * (BROKER.MAX_CONTROL_BYTES + 1) + b"\n"):
            with self.subTest(frame_length=len(frame)), tempfile.TemporaryDirectory(prefix="dcode-broker-frame-") as workspace:
                harness = BrokerHarness(workspace)
                harness.control.sendall(frame)
                self.assertEqual(harness.process.wait(timeout=5), 1)
                harness.close()

    def test_lsp_content_length_stdio_round_trip(self):
        frame = b"Content-Length: 4\r\n\r\nping"
        echo = "import sys; n=int(sys.argv[1]); data=sys.stdin.buffer.read(n); sys.stdout.buffer.write(data); sys.stdout.flush()"
        with tempfile.TemporaryDirectory(prefix="dcode-broker-lsp-") as workspace:
            harness = BrokerHarness(workspace)
            stream = None
            try:
                child_id = harness.spawn(sys.executable, ["-u", "-c", echo, str(len(frame))], "stdio")
                stream = harness.open_stdio(child_id)
                stream.sendall(frame)
                received = bytearray()
                while len(received) < len(frame):
                    chunk = stream.recv(len(frame) - len(received))
                    if not chunk:
                        break
                    received.extend(chunk)
                self.assertEqual(bytes(received), frame)
                deadline = time.monotonic() + 3
                while time.monotonic() < deadline:
                    status = harness.request("status", child_id=child_id)
                    if status.get("ok") and not status.get("running"):
                        break
                    time.sleep(0.05)
                self.assertEqual(status.get("exit_code"), 0)
                stream.close()
            finally:
                if stream is not None:
                    stream.close()
                harness.close()

    def test_mcp_jsonl_stdio_round_trip(self):
        frame = b'{"jsonrpc":"2.0","id":1,"method":"ping"}\n'
        echo = "import sys; data=sys.stdin.buffer.readline(); sys.stdout.buffer.write(data); sys.stdout.flush()"
        with tempfile.TemporaryDirectory(prefix="dcode-broker-mcp-") as workspace:
            harness = BrokerHarness(workspace)
            stream = None
            try:
                child_id = harness.spawn(sys.executable, ["-u", "-c", echo], "stdio")
                stream = harness.open_stdio(child_id)
                stream.sendall(frame)
                received = bytearray()
                while len(received) < len(frame):
                    chunk = stream.recv(len(frame) - len(received))
                    if not chunk:
                        break
                    received.extend(chunk)
                self.assertEqual(bytes(received), frame)
                deadline = time.monotonic() + 3
                while time.monotonic() < deadline:
                    status = harness.request("status", child_id=child_id)
                    if status.get("ok") and not status.get("running"):
                        break
                    time.sleep(0.05)
                self.assertEqual(status.get("exit_code"), 0)
            finally:
                if stream is not None:
                    stream.close()
                harness.close()

    def test_background_output_status_kill_and_disconnect_cleanup(self):
        with tempfile.TemporaryDirectory(prefix="dcode-broker-bg-") as workspace:
            harness = BrokerHarness(workspace)
            streams = None
            try:
                completed_id = harness.spawn(
                    sys.executable,
                    ["-u", "-c", "print('done', flush=True)"],
                    "background",
                )
                completed_streams = harness.open_background_channels(completed_id)
                completed_output = bytearray()
                while True:
                    chunk = completed_streams["stdout"].recv(64)
                    if not chunk:
                        break
                    completed_output.extend(chunk)
                self.assertEqual(bytes(completed_output), b"done\n")
                self.assertEqual(completed_streams["stderr"].recv(64), b"")
                completed_status = harness.request("status", child_id=completed_id)
                deadline = time.monotonic() + 3
                while completed_status.get("running") and time.monotonic() < deadline:
                    time.sleep(0.05)
                    completed_status = harness.request("status", child_id=completed_id)
                self.assertTrue(completed_status.get("ok"), completed_status)
                self.assertFalse(completed_status["running"])
                self.assertEqual(completed_status["exit_code"], 0)
                for completed_stream in completed_streams.values():
                    completed_stream.close()

                child_id = harness.spawn(
                    sys.executable,
                    ["-u", "-c", "import time; print('ready', flush=True); time.sleep(30)"],
                    "background",
                )
                streams = harness.open_background_channels(child_id)
                self.assertEqual(streams["stdout"].recv(64), b"ready\n")
                status = harness.request("status", child_id=child_id)
                self.assertTrue(status["running"])
                killed = harness.request("kill", child_id=child_id)
                self.assertTrue(killed["ok"])
                self.assertFalse(killed["running"])
                self.assertNotEqual(killed["exit_code"], 0)
                for stream in streams.values():
                    stream.close()
                streams = None
                self.assertFalse(harness.request("status", child_id=child_id)["running"])

                pid_file = Path(workspace) / "child.pid"
                cleanup_id = harness.spawn(
                    sys.executable,
                    ["-u", "-c", "import os,sys,time; open(sys.argv[1],'w').write(str(os.getpid())); time.sleep(30)", str(pid_file)],
                    "background",
                )
                cleanup_streams = harness.open_background_channels(cleanup_id)
                deadline = time.monotonic() + 3
                while not pid_file.exists() and time.monotonic() < deadline:
                    time.sleep(0.02)
                self.assertTrue(pid_file.exists(), "child failed to start")
                child_pid = int(pid_file.read_text())
                harness.control.close()  # Dcode disconnect; helper must terminate owned process groups.
                self.assertEqual(harness.process.wait(timeout=5), 0)
                with self.assertRaises(ProcessLookupError):
                    os.kill(child_pid, 0)
                for cleanup_stream in cleanup_streams.values():
                    cleanup_stream.close()
            finally:
                if streams is not None:
                    for stream in streams.values():
                        stream.close()
                harness.close()

    def test_completed_child_history_is_bounded_and_requests_remain_responsive(self):
        with tempfile.TemporaryDirectory(prefix="dcode-broker-history-") as workspace:
            harness = BrokerHarness(workspace)
            try:
                child_ids = []
                for _ in range(BROKER.MAX_COMPLETED_CHILDREN + 12):
                    child_id = harness.spawn(sys.executable, ["-c", "pass"], "background")
                    child_ids.append(child_id)
                    streams = harness.open_background_channels(child_id)
                    for stream in streams.values():
                        while stream.recv(64):
                            pass
                        stream.close()
                    deadline = time.monotonic() + 3
                    while time.monotonic() < deadline:
                        status = harness.request("status", child_id=child_id)
                        if status.get("ok") and not status.get("running"):
                            break
                        time.sleep(0.01)
                    self.assertTrue(status.get("ok"), status)
                    self.assertFalse(status["running"])

                # The bounded history evicts only the oldest completed records.
                oldest = harness.request("status", child_id=child_ids[0])
                self.assertFalse(oldest["ok"])
                newest = harness.request("status", child_id=child_ids[-1])
                self.assertTrue(newest["ok"], newest)
                self.assertFalse(newest["running"])

                start = time.monotonic()
                responsive = harness.spawn(sys.executable, ["-c", "pass"], "background")
                self.assertLess(time.monotonic() - start, 3)
                streams = harness.open_background_channels(responsive)
                for stream in streams.values():
                    while stream.recv(64):
                        pass
                    stream.close()
                self.assertTrue(harness.request("status", child_id=responsive)["ok"])
            finally:
                harness.close()


if __name__ == "__main__":
    unittest.main()
