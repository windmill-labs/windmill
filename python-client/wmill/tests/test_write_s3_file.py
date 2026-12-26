import httpx
import pytest
from wmill.client import Windmill


def _mock_post(monkeypatch, status_code: int, content: bytes, content_type: str):
    def fake_post(url, **kwargs):
        request = httpx.Request("POST", url)
        return httpx.Response(
            status_code,
            headers={"content-type": content_type},
            content=content,
            request=request,
        )

    monkeypatch.setattr(httpx, "post", fake_post)


def test_write_s3_file_surfaces_http_error_text(monkeypatch):
    _mock_post(monkeypatch, 403, b"Access denied to S3 bucket", "text/plain")
    client = Windmill(base_url="https://wm.example", token="tok", workspace="ws")

    with pytest.raises(Exception) as exc_info:
        client.write_s3_file("s3:///out.txt", b"hello", None)

    msg = str(exc_info.value)
    assert "403" in msg
    assert "Access denied to S3 bucket" in msg


def test_write_s3_file_surfaces_http_error_json(monkeypatch):
    _mock_post(monkeypatch, 500, b'{"error": "bucket full"}', "application/json")
    client = Windmill(base_url="https://wm.example", token="tok", workspace="ws")

    with pytest.raises(Exception) as exc_info:
        client.write_s3_file("s3:///out.txt", b"hello", None)

    msg = str(exc_info.value)
    assert "500" in msg
    assert "bucket full" in msg


def test_write_s3_file_success(monkeypatch):
    _mock_post(monkeypatch, 200, b'{"file_key": "out.txt"}', "application/json")
    client = Windmill(base_url="https://wm.example", token="tok", workspace="ws")

    res = client.write_s3_file("s3:///out.txt", b"hello", None)
    assert res == {"s3": "out.txt", "storage": None}
