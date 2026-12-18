# Python

## Structure

The script must contain at least one function called `main`:

```python
def main(param1: str, param2: int):
    # Your code here
    return {"result": param1, "count": param2}
```

Do not call the main function. Libraries are installed automatically.

## Resource Types

On Windmill, credentials and configuration are stored in resources and passed as parameters to main.

You need to **redefine** the type of the resources that are needed before the main function as TypedDict:

```python
from typing import TypedDict

class postgresql(TypedDict):
    host: str
    port: int
    user: str
    password: str
    dbname: str

def main(db: postgresql):
    # db contains the database connection details
    pass
```

**Important rules:**

- The resource type name must be **IN LOWERCASE**
- Only include resource types if they are actually needed
- If an import conflicts with a resource type name, **rename the imported object, not the type name**
- Make sure to import TypedDict from typing **if you're using it**

## Imports

Libraries are installed automatically. Do not show installation instructions.

```python
import requests
import pandas as pd
from datetime import datetime
```

If an import name conflicts with a resource type:

```python
# Wrong - don't rename the type
import stripe as stripe_lib
class stripe_type(TypedDict): ...

# Correct - rename the import
import stripe as stripe_sdk
class stripe(TypedDict):
    api_key: str
```

## Windmill Client

Import the windmill client for platform interactions:

```python
import wmill
```

See the SDK documentation for available methods.

## Preprocessor Scripts

For preprocessor scripts, the function should be named `preprocessor` and receives an `event` parameter:

```python
from typing import TypedDict, Literal, Any

class Event(TypedDict):
    kind: Literal["webhook", "http", "websocket", "kafka", "email", "nats", "postgres", "sqs", "mqtt", "amqp", "gcp", "azure"]
    body: Any
    headers: dict[str, str]
    query: dict[str, str]

def preprocessor(event: Event):
    # Transform the event into flow input parameters
    return {
        "param1": event["body"]["field1"],
        "param2": event["query"]["id"]
    }
```

## Language models

To call a model through the workspace AI settings (see the general principles above), give the provider's own library the AI settings connection:

```python
import wmill
from openai import OpenAI
from anthropic import Anthropic

openai_client = OpenAI(**wmill.get_ai_settings_connection("openai"))
anthropic_client = Anthropic(**wmill.get_ai_settings_connection("anthropic"))
```

`anthropic` gives arguments for `anthropic.Anthropic`; every other provider (`azure_openai`, `mistral`, `groq`, `openrouter`, `customai`, …) gives arguments for `openai.OpenAI`. For a Claude model on `azure_foundry`, pass `"anthropic"` as the second argument and use `anthropic.Anthropic`. The model is one the workspace enables.

To let whoever runs the script pick the provider, model and credentials (the workspace models or one of their AI resources), type a parameter `wmill.AiProvider`. `wmill.get_ai_connection` then gives the library the pick speaks, its options and the model; handle both libraries:

```python
def main(llm: wmill.AiProvider, question: str):
    conn = wmill.get_ai_connection(llm)
    if conn["api"] == "anthropic":
        msg = Anthropic(**conn["options"]).messages.create(
            model=conn["model"], max_tokens=1024, messages=[{"role": "user", "content": question}]
        )
        return msg.content[0].text
    res = OpenAI(**conn["options"]).chat.completions.create(
        model=conn["model"], messages=[{"role": "user", "content": question}]
    )
    return res.choices[0].message.content
```

## S3 Object Operations

Windmill provides built-in support for S3-compatible storage operations.

### Receiving an S3Object as a script parameter

To accept a file from S3 as input to a script, type the parameter with `S3Object` (imported from `wmill`):

```python
import wmill
from wmill import S3Object

def main(file: S3Object):
    content = wmill.load_s3_file(file)
    # ...
```

### S3 operations

```python
import wmill

# Load file content from S3
content: bytes = wmill.load_s3_file(s3object)

# Load file as stream reader
reader: BufferedReader = wmill.load_s3_file_reader(s3object)

# Write file to S3
result: S3Object = wmill.write_s3_file(
    s3object,           # Target path (or None to auto-generate)
    file_content,       # bytes or BufferedReader
    s3_resource_path,   # Optional: specific S3 resource
    content_type,       # Optional: MIME type
    content_disposition # Optional: Content-Disposition header
)
```
