import { lstat, realpath } from "node:fs/promises";
import * as path from "node:path";

function isWithin(root: string, candidate: string): boolean {
  const rel = path.relative(root, candidate);
  return rel === "" || (!rel.startsWith("..") && !path.isAbsolute(rel));
}

function isMissing(e: unknown): boolean {
  const code = (e as NodeJS.ErrnoException)?.code;
  return code === "ENOENT" || code === "ENOTDIR";
}

/**
 * Throws unless `target` can be written or removed as a regular file inside
 * `root`: the target must not be a symbolic link, and its deepest existing
 * parent directory must resolve inside `root`. A sync writes only plain files,
 * so following a link would land the content somewhere the checkout does not
 * show.
 */
export async function assertPlainTargetInside(
  root: string,
  target: string,
): Promise<void> {
  const realRoot = await realpath(root);
  const abs = path.resolve(root, target);
  if (!isWithin(path.resolve(root), abs)) {
    throw new Error(`Refusing to write ${target}: it is outside ${root}`);
  }
  try {
    if ((await lstat(abs)).isSymbolicLink()) {
      throw new Error(`Refusing to write ${target}: it is a symbolic link`);
    }
  } catch (e) {
    if (!isMissing(e)) throw e;
  }
  let dir = path.dirname(abs);
  for (;;) {
    let real: string;
    try {
      real = await realpath(dir);
    } catch (e) {
      if (!isMissing(e) || dir === path.dirname(dir)) throw e;
      dir = path.dirname(dir);
      continue;
    }
    if (!isWithin(realRoot, real)) {
      throw new Error(
        `Refusing to write ${target}: its directory resolves outside ${root}`,
      );
    }
    return;
  }
}

/**
 * Whether a symbolic link met while walking `root` may be read as the file it
 * points to: only a link to a regular file inside `root` is. Links to
 * directories are not followed.
 */
export async function isReadableLinkInside(
  root: string,
  link: string,
): Promise<boolean> {
  try {
    const [realRoot, real] = await Promise.all([realpath(root), realpath(link)]);
    if (!isWithin(realRoot, real)) return false;
    return (await lstat(real)).isFile();
  } catch {
    return false;
  }
}
