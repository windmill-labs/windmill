//this is purely for cloudflare pages redirection purposes

const DEFAULT_TARGET = "app.windmill.dev";
// Backends a `remote_url` cookie may select. Any other value falls back to the default;
// session credentials are only ever sent to the default.
const ALLOWED_TARGETS = new Set<string>([DEFAULT_TARGET]);

// `ignored` is the cookie's raw value when it named no allowed backend.
function resolveTarget(cookieHeader: string): { target: string; ignored?: string } {
  const match = cookieHeader.match(/(?:^|;\s*)remote_url=([^;]*)/);
  if (!match) return { target: DEFAULT_TARGET };
  let value: string | undefined;
  try {
    value = decodeURIComponent(match[1]).trim().toLowerCase();
  } catch {}
  return value !== undefined && ALLOWED_TARGETS.has(value)
    ? { target: value }
    : { target: DEFAULT_TARGET, ignored: match[1] };
}

export async function onRequest(context) {
  // Contents of context object
  const {
    request, // same as existing Worker API
    env, // same as existing Worker API
    params, // if filename includes [id] or [[path]]
    waitUntil, // same as ctx.waitUntil in existing Worker API
    next, // used for middleware or to fetch assets
    data, // arbitrary space for passing data between middlewares
  } = context;

  try {
    const url = new URL(request.url);

    const { target: targetHostname, ignored } = resolveTarget(request.headers.get("cookie") || "");
    url.hostname = targetHostname;
    const headers = new Headers(request.headers);
    if (targetHostname !== DEFAULT_TARGET) {
      headers.delete("cookie");
      headers.delete("authorization");
    }
    const res = await fetch(url.toString(), {
      method: request.method,
      body: request.body,
      headers,
      redirect: "manual",
    });
    const newResponse = new Response(res.body, res);

    // Each cookie is passed on by itself, without its Domain: the backend's (e.g.
    // `windmill.dev`) does not match this host, and a browser drops a cookie whose Domain
    // does not match. Reading them joined (`headers.get`) would merge the session cookie with
    // the `wm_session` hint set beside it, Domain included.
    // Pages runs without a compatibility date, where `getSetCookie` does not exist; its
    // `getAll` returns the same list there, and only for `set-cookie`.
    const setCookies: string[] | undefined =
      typeof res.headers.getSetCookie === "function"
        ? res.headers.getSetCookie()
        : typeof res.headers.getAll === "function"
          ? res.headers.getAll("set-cookie")
          : undefined;
    if (setCookies) {
      newResponse.headers.delete("set-cookie");
      for (const c of setCookies) {
        newResponse.headers.append("set-cookie", c.replace(/;\s*Domain=[^;]*/gi, ""));
      }
    }

    if (ignored !== undefined) {
      newResponse.headers.set(
        "X-Windmill-Preview-Target",
        `remote_url=${ignored.slice(0, 200)} is not an allowed backend; using ${DEFAULT_TARGET} (allowed: ${[...ALLOWED_TARGETS].join(", ")})`
      );
      newResponse.headers.append("set-cookie", "remote_url=; Path=/; Max-Age=0; Secure; SameSite=Strict");
    }

    newResponse.headers.set("Cross-Origin-Resource-Policy", "cross-origin");
    return newResponse;
  } catch (e) {
    return new Response(e.message, { status: 500 });
  }
}
