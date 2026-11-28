"""Minimal Python client for dcode-daemon (stdlib only)."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
from typing import Any


class DcodeError(RuntimeError):
    pass


class DcodeDaemon:
    def __init__(self, command: str | None = None, env: dict[str, str] | None = None):
        binary = command or os.environ.get("DCODE_DAEMON") or shutil.which("dcode-daemon")
        if not binary:
            raise DcodeError("dcode-daemon not found; set DCODE_DAEMON")
        merged = os.environ.copy()
        if env:
            merged.update(env)
        self._proc = subprocess.Popen(
            [binary],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            bufsize=1,
            env=merged,
        )
        self._next = 0

    def request(self, payload: dict[str, Any]) -> dict[str, Any]:
        if self._proc.poll() is not None:
            raise DcodeError("daemon exited")
        self._next += 1
        payload = {"id": str(self._next), **payload}
        assert self._proc.stdin and self._proc.stdout
        self._proc.stdin.write(json.dumps(payload) + "\n")
        self._proc.stdin.flush()
        line = self._proc.stdout.readline()
        if not line:
            raise DcodeError("daemon closed stdout")
        reply = json.loads(line)
        if not reply.get("ok"):
            raise DcodeError(reply.get("error", "daemon error"))
        return reply

    def ping(self) -> bool:
        return bool(self.request({"ping": True}).get("pong"))

    def prompt(self, text: str) -> str:
        return self.request({"prompt": text})["text"]

    def slash(self, command: str) -> dict[str, Any]:
        return self.request({"slash": command})

    def close(self) -> None:
        if self._proc.poll() is None:
            try:
                self.request({"slash": "/quit"})
            except Exception:
                pass
            self._proc.terminate()
        self._proc.wait(timeout=5)

    def __enter__(self) -> "DcodeDaemon":
        return self

    def __exit__(self, *_: object) -> None:
        self.close()
