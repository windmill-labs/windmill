/**
 * Who may talk to the local dev servers (`wmill dev`, `wmill app dev`). Their
 * WebSockets act on the developer's files and Windmill token, and a browser
 * lets a page of any origin open `ws://localhost:<port>`, so the upgrade is
 * gated on the headers a page cannot choose: `Origin` and `Host`.
 */

import * as path from "node:path";
import { isIP } from "node:net";

const LOOPBACK_HOSTNAMES = new Set(["localhost", "127.0.0.1", "[::1]", "::1"]);

export function isLoopbackHostname(hostname: string): boolean {
  return LOOPBACK_HOSTNAMES.has(hostname.toLowerCase());
}

/**
 * Whether a server bound to `host` answers on `localhost`, which is where the
 * dev page connects: a loopback address, or every interface.
 */
export function bindsLocalhost(host: string): boolean {
  return isLoopbackHostname(host) || host === "0.0.0.0" || host === "::" || host === "[::]";
}

/** Whether `origin` is a page served from this machine (any loopback port). */
export function isLoopbackOrigin(origin: string): boolean {
  try {
    const u = new URL(origin);
    return (
      (u.protocol === "http:" || u.protocol === "https:") &&
      isLoopbackHostname(u.hostname)
    );
  } catch {
    return false;
  }
}

/**
 * Whether the `Host` header names this server under a name that cannot have
 * been re-pointed at it by DNS: a loopback name, an IP literal, or the host
 * the server was explicitly bound to. A server bound to a wildcard address is
 * reachable by any name the developer chose to expose, so any Host passes.
 */
export function isAllowedHostHeader(
  host: string | undefined,
  bindHost: string,
): boolean {
  if (bindHost === "0.0.0.0" || bindHost === "::") return true;
  if (host === undefined) return false;
  let hostname: string;
  try {
    hostname = new URL(`http://${host}`).hostname;
  } catch {
    return false;
  }
  const bare = hostname.replace(/^\[|\]$/g, "");
  return (
    isLoopbackHostname(hostname) ||
    isIP(bare) !== 0 ||
    hostname.toLowerCase() === bindHost.toLowerCase()
  );
}

/**
 * Whether a browser page of `origin` may open the `wmill dev` socket: the
 * workspace remote (where the dev page is served) or a page on this machine
 * (the `--proxy-port` proxy, a locally run frontend). No Origin is a
 * non-browser client; a forged one is no worse than no header at all.
 */
export function isAllowedDevPageOrigin(
  origin: string | undefined,
  remote: string,
): boolean {
  if (origin === undefined) return true;
  if (isLoopbackOrigin(origin)) return true;
  try {
    return new URL(origin).origin === new URL(remote).origin;
  } catch {
    return false;
  }
}

/** Whether `p` resolves to `folder` or somewhere below it. Both are taken
 * relative to the current directory, as the dev server's paths are. */
export function isWithinFolder(folder: string, p: string): boolean {
  const rel = path.relative(path.resolve(folder), path.resolve(p));
  return !(rel === ".." || rel.startsWith(".." + path.sep) || path.isAbsolute(rel));
}

const UUID_RE =
  /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/** Job ids are UUIDs; anything else must not reach a URL path. */
export function isJobId(id: unknown): id is string {
  return typeof id === "string" && UUID_RE.test(id);
}
