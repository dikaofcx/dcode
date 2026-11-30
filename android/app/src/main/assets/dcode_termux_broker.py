#!/data/data/com.termux/files/usr/bin/python
"""Dcode-owned Termux process broker. Protocol v2; only Dcode connects over loopback."""
import json
import os
import secrets
import signal
import socket
import subprocess
import sys
import threading
import time

VERSION = 2
MAX_CONTROL_BYTES = 256 * 1024
MAX_STARTUP_BYTES = 16 * 1024
MAX_ARGS = 512
MAX_ARG_BYTES = 128 * 1024
MAX_ENV = 256
MAX_ENV_BYTES = 64 * 1024
MAX_CHILDREN = 64
# Keep status available for the most recent completed children, without allowing
# repeated short-lived processes to grow the broker's record table indefinitely.
MAX_COMPLETED_CHILDREN = 128
MAX_PROGRAM_BYTES = 4096


def recv_json_line(sock, limit=MAX_CONTROL_BYTES):
    data = bytearray()
    while len(data) <= limit:
        byte = sock.recv(1)
        if not byte:
            raise EOFError("socket closed")
        if byte == b"\n":
            return json.loads(data.decode("utf-8"))
        data.extend(byte)
    raise ValueError("broker frame exceeds limit")


def send_json_line(sock, value):
    encoded = json.dumps(value, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    if len(encoded) > MAX_CONTROL_BYTES:
        raise ValueError("broker response exceeds limit")
    sock.sendall(encoded + b"\n")


def valid_token(value):
    return isinstance(value, str) and len(value) == 64 and all(char in "0123456789abcdef" for char in value)


def terminate_group(entry):
    with entry["lock"]:
        process = entry["process"]
        try:
            os.killpg(process.pid, signal.SIGTERM)
        except ProcessLookupError:
            return

        deadline = time.monotonic() + 2.0
        while time.monotonic() < deadline:
            try:
                os.killpg(process.pid, 0)
            except ProcessLookupError:
                break
            except PermissionError:
                pass
            time.sleep(0.05)
        else:
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass

        try:
            process.wait(timeout=2.0)
        except subprocess.TimeoutExpired:
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            try:
                process.wait(timeout=2.0)
            except subprocess.TimeoutExpired:
                pass


def relay_child(entry, sock):
    process = entry["process"]

    def feed_stdin():
        try:
            while True:
                chunk = sock.recv(64 * 1024)
                if not chunk:
                    break
                if process.stdin is not None:
                    process.stdin.write(chunk)
                    process.stdin.flush()
        except (OSError, BrokenPipeError):
            pass
        finally:
            try:
                if process.stdin is not None:
                    process.stdin.close()
            except OSError:
                pass
            # Closing a Dcode process channel is an explicit lifecycle end.
            terminate_group(entry)

    feeder = threading.Thread(target=feed_stdin, daemon=True)
    feeder.start()
    try:
        while True:
            chunk = process.stdout.read(64 * 1024)
            if not chunk:
                break
            sock.sendall(chunk)
    except OSError:
        terminate_group(entry)
    finally:
        try:
            sock.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        try:
            sock.close()
        except OSError:
            pass
        feeder.join(timeout=1.0)
        terminate_group(entry)


def relay_output(entry, pipe, sock):
    try:
        while True:
            chunk = pipe.read(64 * 1024)
            if not chunk:
                break
            sock.sendall(chunk)
    except OSError:
        terminate_group(entry)
    finally:
        try:
            sock.shutdown(socket.SHUT_WR)
        except OSError:
            pass
        try:
            sock.close()
        except OSError:
            pass


def attach_background_channel(entry, host, port, token, child_id, channel):
    try:
        sock = socket.create_connection((host, port), timeout=10)
        sock.settimeout(10)
        send_json_line(sock, {
            "type": "background",
            "version": VERSION,
            "token": token,
            "child_id": child_id,
            "channel": channel,
        })
        response = recv_json_line(sock, 16 * 1024)
        if response.get("ok") is not True:
            sock.close()
            terminate_group(entry)
            return
        sock.settimeout(None)
        pipe = getattr(entry["process"], channel, None)
        if pipe is None:
            sock.close()
            terminate_group(entry)
            return
        relay_output(entry, pipe, sock)
    except Exception:
        terminate_group(entry)


def attach_stdio(entry, host, port, token, child_id):
    try:
        sock = socket.create_connection((host, port), timeout=10)
        sock.settimeout(10)
        send_json_line(sock, {
            "type": "stdio",
            "version": VERSION,
            "token": token,
            "child_id": child_id,
        })
        response = recv_json_line(sock, 16 * 1024)
        if response.get("ok") is not True:
            sock.close()
            terminate_group(entry)
            return
        sock.settimeout(None)
        relay_child(entry, sock)
    except Exception:
        terminate_group(entry)


def cwd_within_workspace(cwd, workspace):
    try:
        canonical_workspace = os.path.realpath(workspace)
        canonical_cwd = os.path.realpath(cwd)
        return (
            os.path.isdir(canonical_workspace)
            and os.path.isdir(canonical_cwd)
            and os.path.commonpath((canonical_workspace, canonical_cwd)) == canonical_workspace
        )
    except (OSError, ValueError):
        return False


def validate_spawn(request, workspace):
    program = request.get("program")
    args = request.get("args")
    env = request.get("env", {})
    cwd = request.get("cwd")
    mode = request.get("mode")
    if not isinstance(program, str) or not program or len(program.encode("utf-8")) > MAX_PROGRAM_BYTES or "\x00" in program:
        raise ValueError("invalid program")
    if not isinstance(args, list) or len(args) > MAX_ARGS or any(not isinstance(item, str) or "\x00" in item for item in args):
        raise ValueError("invalid argument list")
    if sum(len(item.encode("utf-8")) for item in args) > MAX_ARG_BYTES:
        raise ValueError("argument list exceeds limit")
    if not isinstance(env, dict) or len(env) > MAX_ENV:
        raise ValueError("invalid environment")
    if any(not isinstance(key, str) or not key or "=" in key or "\x00" in key or not isinstance(value, str) or "\x00" in value for key, value in env.items()):
        raise ValueError("invalid environment entry")
    if sum(len(key.encode("utf-8")) + len(value.encode("utf-8")) for key, value in env.items()) > MAX_ENV_BYTES:
        raise ValueError("environment exceeds limit")
    if not os.path.isabs(workspace) or not os.path.isdir(workspace):
        raise ValueError("selected Project path is not accessible to Termux")
    if not isinstance(cwd, str) or not os.path.isabs(cwd) or not cwd_within_workspace(cwd, workspace):
        raise ValueError("working directory must be inside the selected Project folder")
    if mode not in ("stdio", "background"):
        raise ValueError("invalid process mode")
    return program, args, env, mode, os.path.realpath(cwd)


def prune_completed_children(children):
    """Retain only the newest MAX_COMPLETED_CHILDREN exited process records."""
    completed = [
        child_id for child_id, entry in children.items()
        if entry["process"].poll() is not None
    ]
    excess = len(completed) - MAX_COMPLETED_CHILDREN
    for child_id in completed[:max(0, excess)]:
        del children[child_id]


def start_child(program, args, env, cwd, mode):
    """Use one raw full-duplex stream for stdio, but separate output pipes for jobs."""
    return subprocess.Popen(
        [program] + args,
        cwd=cwd,
        env=env,
        stdin=subprocess.PIPE if mode == "stdio" else subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL if mode == "stdio" else subprocess.PIPE,
        bufsize=0,
        start_new_session=True,
    )


def serve():
    startup_line = sys.stdin.readline(MAX_STARTUP_BYTES + 1)
    if len(startup_line.encode("utf-8")) > MAX_STARTUP_BYTES or not startup_line.endswith("\n"):
        raise ValueError("invalid or oversized startup configuration")
    startup = json.loads(startup_line)
    host = startup.get("host")
    port = startup.get("port")
    bootstrap_token = startup.get("token")
    workspace = startup.get("workspace")
    if host != "127.0.0.1" or not isinstance(port, int) or not (1 <= port <= 65535):
        raise ValueError("invalid broker endpoint")
    if not valid_token(bootstrap_token):
        raise ValueError("invalid one-time broker credential")
    if not isinstance(workspace, str) or not os.path.isabs(workspace) or not os.path.isdir(workspace):
        raise ValueError("selected Project path is not accessible to Termux")

    control = socket.create_connection((host, port), timeout=10)
    control.settimeout(10)
    send_json_line(control, {"type": "control", "version": VERSION, "token": bootstrap_token})
    response = recv_json_line(control, 16 * 1024)
    token = response.get("session_token")
    if response.get("ok") is not True or response.get("version") != VERSION or not valid_token(token):
        control.close()
        raise ValueError("Dcode rejected the broker handshake")
    startup.pop("token", None)
    bootstrap_token = None
    control.settimeout(None)

    children = {}
    children_lock = threading.RLock()
    try:
        reader = control.makefile("rb")
        while True:
            line = reader.readline(MAX_CONTROL_BYTES + 1)
            if not line:
                break
            if len(line) > MAX_CONTROL_BYTES or not line.endswith(b"\n"):
                raise ValueError("control frame exceeds limit")
            request = json.loads(line.decode("utf-8"))
            request_id = request.get("request_id")
            op = request.get("op")
            try:
                if op == "spawn":
                    program, args, env, mode, cwd = validate_spawn(request, workspace)
                    with children_lock:
                        active = sum(entry["process"].poll() is None for entry in children.values())
                        if active >= MAX_CHILDREN:
                            raise ValueError("Termux broker process limit reached")
                        child_id = secrets.token_hex(16)
                        child_env = os.environ.copy()
                        child_env.update(env)
                        process = start_child(program, args, child_env, cwd, mode)
                        entry = {"process": process, "mode": mode, "lock": threading.RLock(), "started": time.monotonic()}
                        children[child_id] = entry
                        prune_completed_children(children)
                    if mode == "stdio":
                        threading.Thread(
                            target=attach_stdio,
                            args=(entry, host, port, token, child_id),
                            daemon=True,
                        ).start()
                    else:
                        for channel in ("stdout", "stderr"):
                            threading.Thread(
                                target=attach_background_channel,
                                args=(entry, host, port, token, child_id, channel),
                                daemon=True,
                            ).start()
                    response = {"request_id": request_id, "ok": True, "child_id": child_id}
                elif op == "status":
                    child_id = request.get("child_id")
                    with children_lock:
                        entry = children.get(child_id)
                    if entry is None:
                        raise ValueError("no such broker process")
                    code = entry["process"].poll()
                    response = {"request_id": request_id, "ok": True, "running": code is None, "exit_code": code}
                elif op == "kill":
                    child_id = request.get("child_id")
                    with children_lock:
                        entry = children.get(child_id)
                    if entry is None:
                        raise ValueError("no such broker process")
                    terminate_group(entry)
                    response = {"request_id": request_id, "ok": True, "running": False, "exit_code": entry["process"].poll()}
                else:
                    raise ValueError("unsupported broker operation")
            except Exception as error:
                response = {"request_id": request_id, "ok": False, "error": str(error)[:2048]}
            send_json_line(control, response)
    finally:
        try:
            reader.close()
        except Exception:
            pass
        try:
            control.close()
        except OSError:
            pass
        with children_lock:
            owned = list(children.values())
        for entry in owned:
            terminate_group(entry)


if __name__ == "__main__":
    def handle_shutdown(signum, frame):
        raise SystemExit(0)

    signal.signal(signal.SIGTERM, handle_shutdown)
    signal.signal(signal.SIGINT, handle_shutdown)
    try:
        serve()
    except Exception:
        # Do not write the bootstrap credential, command arguments, or project data to a log.
        sys.exit(1)
