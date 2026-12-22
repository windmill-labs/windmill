"""Windmill.wait_job honors its timeout while a status request is in flight."""

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import threading
import time

import pytest

from wmill.client import Windmill


@pytest.fixture
def server():
    """Serves each status poll with the next (delay, status), the last one repeating."""
    polls, cancels = [], []

    class Handler(BaseHTTPRequestHandler):
        def _reply(self, status, body):
            payload = json.dumps(body).encode()
            try:
                self.send_response(status)
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)
            except ConnectionError:
                pass  # the client gave up on the request

        def do_GET(self):
            delay, status = polls.pop(0) if len(polls) > 1 else polls[0]
            time.sleep(delay)
            self._reply(status, {"started": True, "completed": True, "success": True, "result": 42})

        def do_POST(self):
            self.rfile.read(int(self.headers["Content-Length"]))
            cancels.append(self.path)
            self._reply(cancel_status[0], "")

        def log_message(self, *args):
            pass

    cancel_status = [200]
    httpd = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    client = Windmill(base_url=f"http://127.0.0.1:{httpd.server_port}", token="t", workspace="ws")
    yield client, polls, cancels, cancel_status
    httpd.shutdown()
    httpd.server_close()


@pytest.mark.parametrize(
    "responses, timeout, cancel_status",
    [
        ([(2, 200)], 0.2, 200),
        # a failed cancel does not replace the TimeoutError
        ([(2, 200)], 0.2, 500),
        # the retry of a transient error gets only the time the first attempt left
        ([(0.5, 503), (3, 200)], 2, 200),
    ],
)
def test_slow_status_request_times_out(server, responses, timeout, cancel_status):
    client, polls, cancels, server_cancel_status = server
    polls.extend(responses)
    server_cancel_status[0] = cancel_status
    start = time.monotonic()
    with pytest.raises(TimeoutError, match="reached timeout"):
        client.wait_job("job", timeout=timeout, cleanup=False)
    assert timeout <= time.monotonic() - start < timeout + 0.8
    assert cancels == ["/api/w/ws/jobs_u/queue/cancel/job"]


def test_completed_job_is_returned_within_timeout(server):
    client, polls, cancels, _ = server
    polls.append((0, 200))
    assert client.wait_job("job", timeout=5, cleanup=False) == 42
    assert cancels == []
