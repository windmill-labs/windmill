import pytest

from wmill.client import Windmill


def _client():
    return Windmill(base_url="https://wm.example", token="tok", workspace="ws")


def _headers(provider):
    return {"X-Provider": provider, "x-windmill-ai-settings": "true"}


def test_openai_takes_the_token_as_its_api_key():
    assert _client().get_ai_settings_connection("openai") == {
        "base_url": "https://wm.example/api/w/ws/ai/proxy",
        "api_key": "tok",
        "default_headers": _headers("openai"),
    }


@pytest.mark.parametrize("provider,library", [("anthropic", None), ("azure_foundry", "anthropic")])
def test_anthropic_library_sends_the_token_as_a_bearer_and_no_api_key(provider, library):
    # Anthropic's api_key goes out as x-api-key, which Windmill does not authenticate.
    assert _client().get_ai_settings_connection(provider, library) == {
        "base_url": "https://wm.example/api/w/ws/ai/proxy",
        "auth_token": "tok",
        "default_headers": _headers(provider),
    }


@pytest.mark.parametrize("provider", ["googleai", "aws_bedrock", "typesafe"])
def test_unserved_providers_are_refused(provider):
    with pytest.raises(ValueError, match=f"{provider} can't be used through the AI settings"):
        _client().get_ai_settings_connection(provider)
