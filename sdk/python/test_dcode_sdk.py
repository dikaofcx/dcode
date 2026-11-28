import io
import json
import unittest

from dcode_sdk import DcodeDaemon


class FakeProcess:
    def __init__(self, responses: str):
        self.stdin = io.StringIO()
        self.stdout = io.StringIO(responses)

    def poll(self):
        return None


class DcodeDaemonTests(unittest.TestCase):
    def daemon(self, responses: str) -> DcodeDaemon:
        client = DcodeDaemon.__new__(DcodeDaemon)
        client._proc = FakeProcess(responses)
        client._next = 0
        client._active_prompt = None
        return client

    def test_prompt_events_can_answer_approval_and_cancel(self):
        responses = "\n".join(
            json.dumps(value)
            for value in [
                {"id": "1", "ok": True, "accepted": True},
                {
                    "id": "1",
                    "event": {
                        "type": "approval_required",
                        "approval_id": "1:approval:1",
                    },
                },
                {"id": "2", "ok": True, "approval_id": "1:approval:1"},
                {"id": "3", "ok": True, "cancel_requested": "1"},
                {"id": "1", "event": {"type": "tool_start", "name": "run_tests"}},
                {"id": "1", "ok": True, "done": True, "text": "stopped"},
            ]
        ) + "\n"
        client = self.daemon(responses)
        events = client.prompt_events("run tests", interactive_approval=True)

        approval = next(events)
        self.assertEqual(approval["type"], "approval_required")
        client.respond_approval(approval["approval_id"], "once")
        client.cancel()
        self.assertEqual(next(events)["type"], "control_response")
        self.assertEqual(next(events)["type"], "control_response")
        self.assertEqual(next(events)["type"], "tool_start")
        self.assertEqual(next(events), {"type": "done", "text": "stopped", "session_id": None})

        writes = [json.loads(line) for line in client._proc.stdin.getvalue().splitlines()]
        self.assertEqual(writes[0]["stream"], True)
        self.assertEqual(writes[1]["decision"], "once")
        self.assertEqual(writes[2]["cancel"], "1")

    def test_request_skips_live_events_until_final_response(self):
        client = self.daemon(
            "\n".join(
                [
                    json.dumps({"id": "1", "ok": True, "accepted": True}),
                    json.dumps({"id": "1", "event": {"type": "step", "step": 1}}),
                    json.dumps({"id": "1", "ok": True, "done": True, "text": "finished"}),
                ]
            )
            + "\n"
        )
        self.assertEqual(client.request({"prompt": "go", "stream": True})["text"], "finished")

    def test_request_uses_internal_id_when_payload_contains_id(self):
        client = self.daemon(json.dumps({"id": "1", "ok": True, "pong": True}) + "\n")

        self.assertTrue(client.request({"ping": True, "id": "caller-id"})["pong"])
        sent = json.loads(client._proc.stdin.getvalue())
        self.assertEqual(sent, {"ping": True, "id": "1"})


if __name__ == "__main__":
    unittest.main()
