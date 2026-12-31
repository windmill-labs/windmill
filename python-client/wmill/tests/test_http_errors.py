"""A request the server refuses raises with the status and the server's message."""

import httpx
import pytest

from wmill.client import Windmill


def _client(monkeypatch, status, text):
    def handler(request: httpx.Request) -> httpx.Response:
        if "get_root_job_id" in request.url.path:
            return httpx.Response(200, json="flow")
        return httpx.Response(status, text=text)

    client = Windmill(base_url="http://wm.test", token="t", workspace="ws")
    client.client = httpx.Client(
        base_url=client.base_url, headers=client.headers, transport=httpx.MockTransport(handler)
    )
    # write_s3_file sends its request outside the client
    monkeypatch.setattr(
        httpx,
        "post",
        lambda url, **_: httpx.Response(status, text=text, request=httpx.Request("POST", url)),
    )
    return client


CALLS = {
    "get_flow_user_state": lambda c: c.get_flow_user_state("key"),
    "set_flow_user_state": lambda c: c.set_flow_user_state("key", 1),
    "write_s3_file": lambda c: c.write_s3_file({"s3": "k"}, b"x", None),
    "delete_s3_object": lambda c: c.delete_s3_object({"s3": "k"}),
}


@pytest.mark.parametrize("call", CALLS.values(), ids=CALLS.keys())
def test_refused_request_raises_the_server_message(call, monkeypatch):
    client = _client(monkeypatch, 403, "no access to this path")
    with pytest.raises(Exception, match=r"^http://wm\.test/api/w/ws/.*: 403, no access to this path$"):
        call(client)


@pytest.mark.parametrize("name", ["get_flow_user_state", "set_flow_user_state"])
def test_flow_user_state_outside_a_flow_is_none(name, monkeypatch):
    assert CALLS[name](_client(monkeypatch, 404, "Flow job not found")) is None


def test_set_flow_user_state_sends_none_as_null(monkeypatch):
    client = _client(monkeypatch, 200, "ok")
    sent = []
    client.client.event_hooks["request"].append(sent.append)
    client.set_flow_user_state("key", None)
    assert sent[-1].content == b"null"
    assert sent[-1].headers["content-type"] == "application/json"
