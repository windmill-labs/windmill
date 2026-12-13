import { lstat, realpath } from "node:fs/promises";
import * as path from "node:path";

/**
 * Whether `candidate` is inside `root` and outside git's own files: a `.git`
 * segment at any depth (in any case, for case-insensitive file systems).
 */
function isWithin(root: string, candidate: string): boolean {
  const rel = path.relative(root, candidate);
  if (rel === "") return true;
  if (rel.startsWith("..") || path.isAbsolute(rel)) return false;
  return !rel.split(path.sep).some((s) => s.toLowerCase() === ".git");
}

function isMissing(e: unknown): boolean {
  const code = (e as NodeJS.ErrnoException)?.code;
  return code === "ENOENT" || code === "ENOTDIR";
}

/**
 * Throws unless writing or removing `target` stays inside `root`: a target that
 * is a symbolic link must resolve to a file inside `root`, and the target's
 * deepest existing parent directory must resolve inside `root`.
 */
export async function assertPlainTargetInside(
  root: string,
  target: string,
): Promise<void> {
  const realRoot = await realpath(root);
  const abs = path.resolve(root, target);
  if (!isWithin(path.resolve(root), abs)) {
    throw new Error(`Refusing to write ${target}: it is outside ${root} or in its .git`);
  }
  let isLink = false;
  try {
    isLink = (await lstat(abs)).isSymbolicLink();
  } catch (e) {
    if (!isMissing(e)) throw e;
  }
  if (isLink && !(await isReadableLinkInside(root, abs))) {
    throw new Error(
      `Refusing to write ${target}: it is a symbolic link that does not resolve to a file inside ${root} (outside its .git)`,
    );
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
        `Refusing to write ${target}: its directory resolves outside ${root} or into its .git`,
      );
    }
    return;
  }
}

/** Whether the symbolic link `link` resolves to an existing path inside `root`. */
export async function linkResolvesInside(
  root: string,
  link: string,
): Promise<boolean> {
  try {
    const [realRoot, real] = await Promise.all([realpath(root), realpath(link)]);
    return isWithin(realRoot, real);
  } catch {
    return false;
  }
}

/** Whether the symbolic link `link` resolves to a regular file inside `root`. */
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
