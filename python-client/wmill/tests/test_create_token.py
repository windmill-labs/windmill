import datetime as dt
import time
from unittest.mock import patch

import pytest

from wmill.client import Windmill


@pytest.mark.skipif(not hasattr(time, "tzset"), reason="needs time.tzset")
def test_expiration_is_utc_in_another_timezone(monkeypatch):
    client = Windmill(base_url="http://wm.test", token="t", workspace="ws")
    with monkeypatch.context() as m, patch.object(client, "post") as post:
        m.setenv("TZ", "UTC+5")
        time.tzset()
        client.create_token(dt.timedelta(hours=1))
    time.tzset()
    in_30_min = dt.datetime.now(dt.timezone.utc) + dt.timedelta(minutes=30)
    assert post.call_args.kwargs["json"]["expiration"] > in_30_min.isoformat()
