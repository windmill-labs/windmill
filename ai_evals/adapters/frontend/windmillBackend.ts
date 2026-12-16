import type { WindmillBackendSettings } from "../../core/windmillBackendSettings";

const tokenCache = new Map<string, Promise<string>>();

export class WindmillBackendClient {
  constructor(private readonly settings: WindmillBackendSettings) {}

  async request(path: string, init?: RequestInit): Promise<Response> {
    const token = await this.getToken();
    return await fetch(`${this.settings.baseUrl}/api${path}`, {
      ...init,
      headers: {
        Authorization: `Bearer ${token}`,
        ...(init?.headers ?? {}),
      },
    });
  }

  async getToken(): Promise<string> {
    const cacheKey = `${this.settings.baseUrl}|${this.settings.email}`;
    let tokenPromise = tokenCache.get(cacheKey);
    if (!tokenPromise) {
      tokenPromise = this.login().catch((error) => {
        if (tokenCache.get(cacheKey) === tokenPromise) {
          tokenCache.delete(cacheKey);
        }
        throw error;
      });
      tokenCache.set(cacheKey, tokenPromise);
    }
    return await tokenPromise;
  }

  async upsertResource(input: {
    workspaceId: string;
    path: string;
    resourceType: string;
    value: Record<string, unknown>;
  }): Promise<void> {
    const response = await this.request(
      `/w/${encodeURIComponent(input.workspaceId)}/resources/create?update_if_exists=true`,
      {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          path: input.path,
          resource_type: input.resourceType,
          value: input.value,
        }),
      },
    );
    await expectOk(response, `upsert resource ${input.path}`);
  }

  private async login(): Promise<string> {
    const response = await fetch(`${this.settings.baseUrl}/api/auth/login`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        email: this.settings.email,
        password: this.settings.password,
      }),
    });
    await expectOk(response, "login to Windmill backend");
    return (await response.text()).trim();
  }
}

export async function assertWindmillBackendReachable(
  settings: WindmillBackendSettings,
): Promise<void> {
  try {
    await new WindmillBackendClient(settings).getToken();
  } catch (error) {
    const details = error instanceof Error ? error.message : String(error);
    throw new Error(
      [
        `Could not initialize the Windmill backend for AI eval proxy at ${settings.baseUrl}.`,
        "Start a Windmill backend at that URL, or set WMILL_AI_EVAL_BACKEND_URL=<url>.",
        `Using login ${settings.email}; if authentication failed, set WMILL_AI_EVAL_BACKEND_EMAIL and WMILL_AI_EVAL_BACKEND_PASSWORD.`,
        `Details: ${details}`,
      ].join("\n"),
    );
  }
}

async function expectOk(response: Response, context: string): Promise<void> {
  if (response.ok) {
    return;
  }
  throw new Error(
    `${context} failed: ${response.status} ${response.statusText} - ${await response.text()}`,
  );
}
