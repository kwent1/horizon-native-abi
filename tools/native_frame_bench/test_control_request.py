"""Exercise the real TCP controller, including a valid but trickling reply."""

from contextlib import contextmanager
import json
from pathlib import Path
import socket
import tempfile
import threading
import time
import unittest
from unittest.mock import patch

import run


@contextmanager
def server(reply, *, auth=b'{"ok":true}\n'):
    token = "a" * 32
    failures = []
    stop = threading.Event()
    with tempfile.TemporaryDirectory() as tmp, socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        listener.listen()
        listener.settimeout(3)
        endpoint = Path(tmp) / "control.json"
        endpoint.write_text(json.dumps(dict(port=listener.getsockname()[1], token=token)))

        def serve():
            try:
                conn, _ = listener.accept()
                with conn, conn.makefile("rb") as stream:
                    conn.settimeout(3)
                    if stream.readline() != f"auth {token}\n".encode():
                        raise AssertionError("unexpected auth")
                    conn.sendall(auth)
                    if auth == b'{"ok":true}\n':
                        if stream.readline() != b"status\n":
                            raise AssertionError("unexpected command")
                        reply(conn, stop)
            except (BrokenPipeError, ConnectionResetError):
                pass
            except Exception as exc:
                failures.append(exc)

        thread = threading.Thread(target=serve)
        thread.start()
        try:
            yield endpoint
        finally:
            stop.set()
            thread.join(timeout=4)
            if thread.is_alive():
                raise AssertionError("control test server did not stop")
            if failures:
                raise failures[0]


class ControlRequestTests(unittest.TestCase):
    def test_real_auth_and_split_reply(self):
        def reply(conn, stop):
            conn.sendall(b'{"player":')
            conn.sendall(b'{"present":true}}\n')

        with server(reply) as endpoint:
            self.assertEqual(run.request(endpoint, "status", timeout=2), {"player": {"present": True}})

    def test_trickle_cannot_reset_total_deadline(self):
        def reply(conn, stop):
            # This is valid JSON if read to the end, but each byte would renew
            # the old readline inactivity timeout. A successful request would
            # take seconds and a malicious/stuck producer could keep it open.
            for byte in b'{"player":"a slowly produced response"}\n':
                if stop.wait(0.03):
                    return
                conn.sendall(bytes([byte]))

        with server(reply) as endpoint:
            with self.assertRaises(TimeoutError):
                run.request(endpoint, "status", timeout=0.25)

    def test_reject_oversized_and_objectless_responses(self):
        with server(lambda conn, stop: conn.sendall(b" " * 40)) as endpoint, patch.object(
            run, "MAX_CONTROL_REPLY", 32
        ):
            with self.assertRaisesRegex(ValueError, "size limit"):
                run.request(endpoint, "status", timeout=2)
        with server(lambda conn, stop: conn.sendall(b"[]\n")) as endpoint:
            with self.assertRaisesRegex(ValueError, "invalid game control response"):
                run.request(endpoint, "status", timeout=2)

    def test_auth_must_be_true_and_token_must_be_safe(self):
        with server(lambda conn, stop: None, auth=b'{"ok":1}\n') as endpoint:
            with self.assertRaisesRegex(RuntimeError, "auth failed"):
                run.request(endpoint, "status", timeout=2)
        with tempfile.TemporaryDirectory() as tmp, patch.object(run.socket, "create_connection") as connect:
            endpoint = Path(tmp) / "control.json"
            endpoint.write_text(json.dumps(dict(port=42, token="x\nstatus")))
            with self.assertRaisesRegex(ValueError, "invalid game control endpoint"):
                run.request(endpoint, "status")
            connect.assert_not_called()


if __name__ == "__main__":
    unittest.main()
