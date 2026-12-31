import pytest

from wmill.client import Windmill


def _client():
    return Windmill(base_url="https://wm.example", token="tok", workspace="ws")


def _headers(provider):
    return {"X-Provider": provider, "x-windmill-ai-settings": "sdk"}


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


def _conn(kind, resource, model="m"):
    return _client().get_ai_connection({"kind": kind, "resource": resource, "model": model})


def test_workspace_models_go_through_the_proxy_claude_on_foundry_with_anthropic():
    assert _conn("openai", "$ai_settings")["api"] == "openai"
    foundry = _conn("azure_foundry", "$ai_settings", "claude-sonnet-4-5")
    assert foundry["api"] == "anthropic"
    assert foundry["options"]["default_headers"]["x-windmill-ai-settings"] == "sdk-input"
    assert foundry["model"] == "claude-sonnet-4-5"


@pytest.mark.parametrize(
    "kind,extra,api,base_url",
    [
        ("openai", {}, "openai", "https://api.openai.com/v1"),
        ("anthropic", {"base_url": "https://gw.example/v1/"}, "anthropic", "https://gw.example"),
        ("googleai", {}, "openai", "https://generativelanguage.googleapis.com/v1beta/openai"),
        ("azure_openai", {"base_url": "https://x.openai.azure.com"}, "openai", "https://x.openai.azure.com/openai/v1"),
        ("openai", {"base_url": "https://proxy.corp/openai/deployments/d"}, "openai", "https://proxy.corp/openai/v1"),
    ],
)
def test_resource_contents_reach_the_provider(kind, extra, api, base_url):
    conn = _conn(kind, {"api_key": "k", **extra})
    assert (conn["api"], conn["options"]["base_url"]) == (api, base_url)


def test_camel_cased_hub_resource_types_are_read_too():
    anthropic = _conn("anthropic", {"apiKey": "k"})["options"]
    assert (anthropic["base_url"], anthropic["api_key"]) == ("https://api.anthropic.com", "k")
    azure = _conn("azure_openai", {"apiKey": "k", "baseUrl": "https://x.openai.azure.com"})["options"]
    assert (azure["base_url"], azure["api_key"]) == ("https://x.openai.azure.com/openai/v1", "k")


def test_an_openai_resource_organization_goes_along():
    conn = _conn("openai", {"api_key": "k", "organization_id": "org-1"})
    assert conn["options"]["default_headers"] == {"OpenAI-Organization": "org-1"}


def test_azure_sends_the_key_once_as_the_bearer():
    conn = _conn("azure_openai", {"api_key": "k", "base_url": "https://x.openai.azure.com", "headers": {"X-A": "1"}})
    assert (conn["options"]["api_key"], conn["options"]["default_headers"]) == ("k", {"X-A": "1"})


def test_claude_on_foundry_goes_to_the_anthropic_surface():
    assert _conn("azure_foundry", {"api_key": "k", "base_url": "https://x.services.ai.azure.com/openai/v1"}, "claude-opus-4") == {
        "api": "anthropic",
        "options": {"base_url": "https://x.services.ai.azure.com/anthropic", "api_key": "k", "default_headers": {}},
        "model": "claude-opus-4",
    }


@pytest.mark.parametrize(
    "resource,message",
    [
        ({}, "has no API key"),
        ({"api_key": "k", "base_url": "https://llm.corp", "request_overrides": {"*": {}}}, "rewrites requests"),
        ("not resolved: u/x", "not resolved: u/x"),
    ],
)
def test_unusable_picks_are_refused(resource, message):
    with pytest.raises(ValueError, match=message):
        _conn("customai", resource)


def test_a_workload_identity_resource_is_refused():
    with pytest.raises(ValueError, match="Azure workload identity"):
        _conn("azure_openai", {"api_key": " ms_entraid\n", "base_url": "https://x.openai.azure.com"})
