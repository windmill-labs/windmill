"""Windmill.wait_job honors its timeout while a status request is in flight."""

import time

import httpx
import pytest

from wmill.client import Windmill


def _client(polls):
    """Answers each status poll with the next (delay, status); every cancel fails."""
    polls, cancels = iter(polls), []

    def handler(request: httpx.Request) -> httpx.Response:
        if request.method == "POST":
            cancels.append(request.url.path)
            return httpx.Response(500)
        delay, status = next(polls)
        allowed = request.extensions["timeout"]["read"]
        time.sleep(min(delay, allowed))
        if delay > allowed:
            raise httpx.ReadTimeout("timed out")
        return httpx.Response(status, json={"started": True, "completed": True, "success": True, "result": 42})

    client = Windmill(base_url="http://wm.test", token="t", workspace="ws")
    client.client = httpx.Client(
        base_url=client.base_url, transport=httpx.MockTransport(handler), timeout=900
    )
    return client, cancels


# In the second case the retry after a 503 gets only the time the first attempt left.
@pytest.mark.parametrize("polls, timeout", [([(1, 200)], 0.1), ([(0.3, 503), (1.3, 200)], 1.5)])
def test_slow_poll_times_out(polls, timeout):
    client, cancels = _client(polls)
    with pytest.raises(TimeoutError, match="reached timeout"):
        client.wait_job("job", timeout=timeout, cleanup=False)
    assert cancels == ["/api/w/ws/jobs_u/queue/cancel/job"]


def test_completed_job_is_returned():
    client, cancels = _client([(0, 200)])
    assert client.wait_job("job", timeout=5, cleanup=False) == 42
    assert cancels == []
