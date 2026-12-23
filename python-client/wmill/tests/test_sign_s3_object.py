import httpx

from wmill.client import Windmill


def test_sign_s3_object_sends_a_uri_as_an_object():
    client = Windmill(base_url="http://wm.test", token="t", workspace="ws")
    # the server answers with the objects it was sent
    transport = httpx.MockTransport(lambda r: httpx.Response(200, content=r.content[len(b'{"s3_objects":') : -1]))
    client.client = httpx.Client(base_url=client.base_url, transport=transport)
    assert client.sign_s3_object("s3://backup/a.txt") == {"s3": "a.txt", "storage": "backup"}
