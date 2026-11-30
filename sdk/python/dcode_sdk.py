"""Minimal Python client for dcode-daemon (stdlib only)."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
from typing import Any, Iterator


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
            # The protocol is carried on stdout and stderr is not consumed;
            # a PIPE could fill and block the daemon before it writes a reply.
            stderr=subprocess.DEVNULL,
            text=True,
            bufsize=1,
            env=merged,
        )
        self._next = 0
        self._active_prompt: str | None = None

    def _send(self, payload: dict[str, Any]) -> str:
        if self._proc.poll() is not None:
            raise DcodeError("daemon exited")
        self._next += 1
        request_id = str(self._next)
        # The correlation ID is reserved; a caller-provided payload id is ignored.
        message = {**payload, "id": request_id}
        assert self._proc.stdin
        self._proc.stdin.write(json.dumps(message) + "\n")
        self._proc.stdin.flush()
        return request_id

    def _read(self) -> dict[str, Any]:
        assert self._proc.stdout
        line = self._proc.stdout.readline()
        if not line:
            raise DcodeError("daemon closed stdout")
        try:
            return json.loads(line)
        except json.JSONDecodeError as error:
            raise DcodeError(f"daemon returned invalid JSON: {error}") from error

    def request(self, payload: dict[str, Any]) -> dict[str, Any]:
        """Send a legacy request and wait for its terminal response."""
        request_id = self._send(payload)
        while True:
            reply = self._read()
            if reply.get("id") != request_id:
                raise DcodeError(f"unexpected response id: {reply.get('id')!r}")
            if reply.get("event") is not None or reply.get("accepted"):
                continue
            if not reply.get("ok"):
                raise DcodeError(reply.get("error", "daemon error"))
            return reply

    def ping(self) -> bool:
        return bool(self.request({"ping": True}).get("pong"))

    def prompt(self, text: str) -> str:
        return self.request({"prompt": text})["text"]

    def prompt_events(
        self, text: str, *, interactive_approval: bool = False
    ) -> Iterator[dict[str, Any]]:
        """Yield live agent events, then a final ``{"type": "done", ...}`` record.

        While the iterator is paused on an ``approval_required`` event, call
        ``respond_approval`` before requesting the next event. ``cancel()`` may
        likewise be called between yielded events.
        """
        request_id = self._send(
            {"prompt": text, "stream": True, "interactive_approval": interactive_approval}
        )
        self._active_prompt = request_id
        try:
            while True:
                reply = self._read()
                if reply.get("id") != request_id:
                    yield {"type": "control_response", "response": reply}
                    continue
                if reply.get("event") is not None:
                    yield reply["event"]
                    continue
                if reply.get("accepted"):
                    continue
                if reply.get("done"):
                    if not reply.get("ok"):
                        raise DcodeError(reply.get("error", "daemon error"))
                    yield {
                        "type": "done",
                        "text": reply.get("text", ""),
                        "session_id": reply.get("session_id"),
                    }
                    return
                if not reply.get("ok"):
                    raise DcodeError(reply.get("error", "daemon error"))
        finally:
            self._active_prompt = None

    def respond_approval(self, approval_id: str, decision: str) -> str:
        """Send ``once``, ``always``, or ``deny`` for a pending approval event.

        ``always`` can only use the non-empty command key supplied by the daemon.
        """
        return self._send({"approval_id": approval_id, "decision": decision})

    def cancel(self, prompt_id: str | None = None) -> str:
        """Request cooperative cancellation of the active streamed prompt."""
        target = prompt_id or self._active_prompt
        if target is None:
            raise DcodeError("no active prompt; use prompt_events() first")
        return self._send({"cancel": target})

    def slash(self, command: str) -> dict[str, Any]:
        return self.request({"slash": command})

    def close(self) -> None:
        try:
            if self._proc.poll() is None:
                try:
                    self.request({"slash": "/quit"})
                except Exception:
                    pass
                try:
                    self._proc.terminate()
                except ProcessLookupError:
                    pass
            try:
                self._proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                try:
                    self._proc.kill()
                except ProcessLookupError:
                    pass
                self._proc.wait()
        finally:
            for stream in (self._proc.stdin, self._proc.stdout, self._proc.stderr):
                if stream is not None:
                    try:
                        stream.close()
                    except OSError:
                        pass

    def __enter__(self) -> "DcodeDaemon":
        return self

    def __exit__(self, *_: object) -> None:
        self.close()
