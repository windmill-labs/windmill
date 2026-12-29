import { mkdir, stat, writeFile } from "node:fs/promises";
import { dirname } from "node:path";
import { stringify as yamlStringify } from "yaml";

import { requireLogin } from "../../core/auth.ts";
import { resolveWorkspace, validatePath } from "../../core/context.ts";
import {
  GlobalOptions,
  isSuperset,
  parseFromFile,
  removeType,
} from "../../types.ts";
import { Command } from "@cliffy/command";
import { Table } from "@cliffy/table";
import { colors } from "@cliffy/ansi/colors";
import { Confirm } from "@cliffy/prompt/confirm";
import * as log from "../../core/log.ts";
import { sep as SEP } from "node:path";

import * as wmill from "../../../gen/services.gen.ts";
import { ListableVariable } from "../../../gen/types.gen.ts";
import { applyExtraPermsDiff } from "../../core/extra_perms.ts";
import { Secret } from "@cliffy/prompt/secret";
import { yamlParseFile } from "../../utils/yaml.ts";
import { sealValue, vaultScope } from "../../utils/sealed_secrets.ts";

async function list(opts: GlobalOptions & { json?: boolean }) {
  if (opts.json) log.setSilent(true);
  const workspace = await resolveWorkspace(opts);
  await requireLogin(opts);

  const variables = await wmill.listVariable({
    workspace: workspace.workspaceId,
  });

  if (opts.json) {
    console.log(JSON.stringify(variables));
  } else {
    new Table()
      .header(["Path", "Is Secret", "Account", "Value"])
      .padding(2)
      .border(true)
      .body(
        variables.map((x) => [
          x.path,
          x.is_secret ? "true" : "false",
          x.account ?? "-",
          x.value ?? "-",
        ])
      )
      .render();
  }
}

async function newVariable(opts: GlobalOptions, path: string) {
  if (!validatePath(path)) {
    return;
  }
  const filePath = path + ".variable.yaml";
  try {
    await stat(filePath);
    throw new Error("File already exists: " + filePath);
  } catch (e: any) {
    if (e.message?.startsWith("File already exists")) throw e;
  }
  const template: VariableFile = {
    value: "",
    is_secret: false,
    description: "",
  };
  await mkdir(dirname(filePath), { recursive: true });
  await writeFile(filePath, yamlStringify(template as Record<string, any>), {
    flag: "wx",
    encoding: "utf-8",
  });
  log.info(colors.green(`Created ${filePath}`));
}

async function get(opts: GlobalOptions & { json?: boolean }, path: string) {
  if (opts.json) log.setSilent(true);
  const workspace = await resolveWorkspace(opts);
  await requireLogin(opts);
  const v = await wmill.getVariable({
    workspace: workspace.workspaceId,
    path,
  });
  if (opts.json) {
    console.log(JSON.stringify(v));
  } else {
    console.log(colors.bold("Path:") + " " + v.path);
    console.log(colors.bold("Value:") + " " + (v.value ?? "-"));
    console.log(colors.bold("Is Secret:") + " " + (v.is_secret ? "true" : "false"));
    console.log(colors.bold("Description:") + " " + (v.description ?? ""));
    console.log(colors.bold("Account:") + " " + (v.account ?? "-"));
  }
}

export interface VariableFile {
  value: string;
  is_secret: boolean;
  description: string;
  account?: number;
  is_oauth?: boolean;
  value_valid_until?: string;
  extra_perms?: Record<string, boolean>;
}

/**
 * Whether `value` has the structural shape of a workspace-encrypted secret
 * (the form produced by `sync pull` without --plain-secrets), as opposed to a
 * plaintext value a user authored by hand.
 *
 * Mirrors the server guard (windmill-store/src/variables.rs): workspace
 * ciphertext (AES-256-GCM or legacy AES-256-CBC, base64) is standard base64
 * decoding to a non-zero
 * multiple of the 16-byte block size. External secret-backend markers
 * ($vault:/$aws_sm:/$azure_kv:/$http_store:) and `$external:` references to a secret in
 * an external store are stored verbatim too, so they count as already-encrypted.
 * This is a shape check only — it never decrypts.
 */
export function looksLikeWorkspaceCiphertext(value: string): boolean {
  if (
    value.startsWith("$vault:") ||
    value.startsWith("$aws_sm:") ||
    value.startsWith("$azure_kv:") ||
    value.startsWith("$http_store:") ||
    value.startsWith("$external:")
  ) {
    return true;
  }
  if (value.length === 0 || value.length % 4 !== 0) return false;
  if (!/^[A-Za-z0-9+/]+={0,2}$/.test(value)) return false;
  const decodedLen = Buffer.from(value, "base64").length;
  return decodedLen > 0 && decodedLen % 16 === 0;
}

export async function pushVariable(
  workspace: string,
  remotePath: string,
  variable: VariableFile | ListableVariable | undefined,
  localVariable: VariableFile,
  plainSecrets: boolean,
  wsSpecific?: boolean,
  // Whether a secret->non-secret downgrade may be applied. Only an authoritative
  // single-file `variable push` sets this. Bulk `sync push` leaves it false: a
  // pulled secret's spec value is ciphertext, and demoting it would store that
  // ciphertext verbatim as a visible non-secret value.
  allowSecretDowngrade: boolean = false,
): Promise<void> {
  remotePath = removeType(remotePath, "variable");
  log.debug(`Processing local variable ${remotePath}`);

  try {
    variable = await wmill.getVariable({
      workspace: workspace,
      path: remotePath.replaceAll(SEP, "/"),
      decryptSecret: plainSecrets,
      includeEncrypted: true,
    });
    log.debug(`Variable ${remotePath} exists on remote`);
  } catch {
    log.debug(`Variable ${remotePath} does not exist on remote`);
  }

  // extra_perms is synced independently via /acls/* (see applyExtraPermsDiff)
  // so a perm-only edit never rewrites the variable value. Strip the field from
  // the body that goes to update_variable / create_variable and treat it as a
  // separate step both for the up-to-date short-circuit and after the write.
  const { extra_perms: localPerms, ...localVariableBody } = localVariable;

  if (variable) {
    // An expiry removed from the file is sent as `null` (absent keeps the stored date), and
    // `isSuperset` cannot see a removed key, so the clear is detected here.
    const clearsValueValidUntil =
      localVariableBody.value_valid_until === undefined &&
      variable.value_valid_until !== undefined &&
      variable.value_valid_until !== null;

    if (!clearsValueValidUntil && isSuperset(localVariableBody, variable)) {
      log.debug(`Variable ${remotePath} is up-to-date`);
    } else {
      log.debug(`Variable ${remotePath} is not up-to-date, updating`);

      // Apply is_secret only when it differs from the remote (the value is always
      // sent, so the server allows the flag change). Upgrades (non-secret->secret)
      // always apply; downgrades only when explicitly allowed (single-file push) —
      // see allowSecretDowngrade. `undefined` leaves the flag untouched.
      let nextIsSecret: boolean | undefined = undefined;
      if (localVariableBody.is_secret !== variable.is_secret) {
        if (localVariableBody.is_secret) {
          nextIsSecret = true;
        } else if (allowSecretDowngrade) {
          nextIsSecret = false;
        }
      }

      await wmill.updateVariable({
        workspace,
        path: remotePath.replaceAll(SEP, "/"),
        alreadyEncrypted: !plainSecrets,
        requestBody: {
          ...localVariableBody,
          is_secret: nextIsSecret,
          ...(wsSpecific !== undefined ? { ws_specific: wsSpecific } : {}),
          ...(clearsValueValidUntil ? { value_valid_until: null } : {}),
        },
      });
    }
  } else {
    log.info(colors.yellow.bold(`Creating new variable ${remotePath}...`));
    await wmill.createVariable({
      workspace,
      alreadyEncrypted: !plainSecrets,
      requestBody: {
        path: remotePath.replaceAll(SEP, "/"),
        ...localVariableBody,
        ...(wsSpecific !== undefined ? { ws_specific: wsSpecific } : {}),
      },
    });
  }

  // Synced whether or not the body changed. No refetch: folder perms are never
  // merged onto item.extra_perms, and the update/create body carries no
  // extra_perms, so the value getVariable read above is still the remote one.
  await applyExtraPermsDiff(
    workspace,
    "variable",
    remotePath.replaceAll(SEP, "/"),
    localPerms,
    (variable as any)?.extra_perms,
  );
}

async function push(
  opts: GlobalOptions & { plainSecrets: boolean },
  filePath: string,
  remotePath: string
) {
  const workspace = await resolveWorkspace(opts);
  await requireLogin(opts);

  if (!validatePath(remotePath)) {
    return;
  }

  const fstat = await stat(filePath);
  if (!fstat.isFile()) {
    throw new Error("file path must refer to a file.");
  }

  log.info(colors.bold.yellow("Pushing variable..."));

  const local = parseFromFile(filePath) as VariableFile;

  // A secret value in a single-file push is authored by the user and is
  // therefore plaintext that must be encrypted server-side — unless it has the
  // shape of workspace ciphertext (a value round-tripped from `sync pull`).
  // Pushing plaintext as already-encrypted would brick the variable. An explicit
  // --plain-secrets always forces the plaintext (encrypt) path.
  let plainSecrets = opts.plainSecrets ?? false;
  if (opts.plainSecrets === undefined && local.is_secret) {
    if (!looksLikeWorkspaceCiphertext(local.value)) {
      log.info(
        colors.yellow(
          "Secret value is not in encrypted form; pushing as plaintext to be encrypted server-side (pass --plain-secrets to silence)."
        )
      );
      plainSecrets = true;
    } else {
      // The value has the shape of workspace ciphertext, so it's stored as-is.
      // A plaintext secret that coincidentally looks like ciphertext (e.g. a
      // base64 token) would be stored unreadable, so surface the assumption.
      log.warn(
        "Secret value looks already-encrypted; pushing it as-is. If it is a plaintext secret, re-run with --plain-secrets so it gets encrypted."
      );
    }
  }

  await pushVariable(
    workspace.workspaceId,
    remotePath,
    undefined,
    local,
    plainSecrets,
    undefined,
    true // single-file push is authoritative: allow secret->non-secret downgrade
  );
  log.info(colors.bold.underline.green(`Variable ${remotePath} pushed`));
}

async function add(
  opts: GlobalOptions & {
    public?: boolean;
    plainSecrets?: boolean;
    yes?: boolean;
    secret?: boolean;
    description?: string;
  },
  value: string,
  remotePath: string
) {
  const workspace = await resolveWorkspace(opts);
  await requireLogin(opts);

  if (!validatePath(remotePath)) {
    return;
  }

  // --secret/--no-secret take precedence over the legacy --public flag;
  // undefined means "secret on create, preserve current setting on update"
  const isSecret = opts.secret ?? (opts.public ? false : undefined);

  if (
    await wmill.existsVariable({
      workspace: workspace.workspaceId,
      path: remotePath,
    })
  ) {
    if (
      !opts.yes &&
      !(await Confirm.prompt({
        message: `Variable already exist, do you want to update its value?`,
        default: true,
      }))
    ) {
      return;
    }
    if (isSecret === false) {
      const existing = await wmill.getVariable({
        workspace: workspace.workspaceId,
        path: remotePath,
        decryptSecret: false,
      });
      if (existing.is_secret) {
        log.warn(
          colors.yellow(
            `Variable ${remotePath} is currently secret and will be downgraded to non-secret: its value will be stored in plaintext`
          )
        );
      }
    }
    log.info(colors.bold.yellow("Updating variable..."));
    await wmill.updateVariable({
      workspace: workspace.workspaceId,
      path: remotePath,
      alreadyEncrypted: false, // value from CLI is always plaintext
      requestBody: {
        value,
        ...(isSecret !== undefined ? { is_secret: isSecret } : {}),
        ...(opts.description !== undefined
          ? { description: opts.description }
          : {}),
      },
    });
  } else {
    log.info(colors.bold.yellow("Creating variable..."));
    await wmill.createVariable({
      workspace: workspace.workspaceId,
      alreadyEncrypted: false, // value from CLI is always plaintext
      requestBody: {
        path: remotePath,
        value,
        is_secret: isSecret ?? true,
        description: opts.description ?? "",
      },
    });
  }
  log.info(colors.bold.underline.green(`Variable ${remotePath} pushed`));
}

async function readSecretInput(): Promise<string> {
  if (process.stdin.isTTY) {
    return await Secret.prompt("Value to seal");
  }
  const chunks: Buffer[] = [];
  for await (const chunk of process.stdin) chunks.push(chunk as Buffer);
  return Buffer.concat(chunks).toString("utf-8").replace(/\r?\n$/, "");
}

// Sealing takes only the vault's public key, so the value is never readable back from here, and
// is read from stdin or a prompt rather than the command line, which shells and CI logs keep.
async function seal(
  opts: GlobalOptions & { push?: boolean; description?: string },
  remotePath: string
) {
  const workspace = await resolveWorkspace(opts);
  await requireLogin(opts);
  if (!validatePath(remotePath)) {
    return;
  }
  const scope = vaultScope(remotePath);
  if (!scope) {
    throw new Error(
      `${remotePath}: a sealed secret must be in a folder (f/<name>/...) or a user path (u/<name>/...)`
    );
  }
  const vault = await wmill.getSealedVaultPublicKey({
    workspace: workspace.workspaceId,
    path: scope,
  });
  if (!vault) {
    throw new Error(
      `${scope} has no vault yet: create its first sealed secret from the variables page`
    );
  }
  const value = sealValue(await readSecretInput(), vault);

  if (opts.push) {
    const exists = await wmill.existsVariable({
      workspace: workspace.workspaceId,
      path: remotePath,
    });
    if (exists) {
      await wmill.updateVariable({
        workspace: workspace.workspaceId,
        path: remotePath,
        requestBody: {
          value,
          is_secret: true,
          ...(opts.description !== undefined
            ? { description: opts.description }
            : {}),
        },
      });
    } else {
      await wmill.createVariable({
        workspace: workspace.workspaceId,
        requestBody: {
          path: remotePath,
          value,
          is_secret: true,
          description: opts.description ?? "",
        },
      });
    }
    log.info(colors.bold.underline.green(`Sealed ${remotePath} pushed`));
    return;
  }

  const filePath = remotePath + ".variable.yaml";
  let file: Record<string, any> = { value: "", is_secret: true, description: "" };
  try {
    await stat(filePath);
    file = (await yamlParseFile(filePath)) as Record<string, any>;
  } catch (e: any) {
    if (e?.code !== "ENOENT") throw e;
  }
  file.value = value;
  file.is_secret = true;
  if (opts.description !== undefined) file.description = opts.description;
  await mkdir(dirname(filePath), { recursive: true });
  await writeFile(filePath, yamlStringify(file), "utf-8");
  log.info(
    colors.green(
      `Sealed ${remotePath} to the vault of ${scope} (key version ${vault.key_version}) in ${filePath}`
    )
  );
}

const command = new Command()
  .description("variable related commands")
  .option("--json", "Output as JSON (for piping to jq)")
  .action(list as any)
  .command("list", "list all variables")
  .option("--json", "Output as JSON (for piping to jq)")
  .action(list as any)
  .command("get", "get a variable's details")
  .arguments("<path:string>")
  .option("--json", "Output as JSON (for piping to jq)")
  .action(get as any)
  .command("new", "create a new variable locally")
  .arguments("<path:string>")
  .action(newVariable as any)
  .command(
    "push",
    "Push a local variable spec. This overrides any remote versions."
  )
  .arguments("<file_path:string> <remote_path:string>")
  .option("--plain-secrets", "Push secrets as plain text")
  .action(push as any)
  .command(
    "add",
    "Create a new variable on the remote. This will update the variable if it already exists."
  )
  .arguments("<value:string> <remote_path:string>")
  .option(
    "--yes",
    "Skip confirmation prompt when updating an existing variable"
  )
  .option(
    "--secret",
    "Mark the variable as secret (default when creating a new variable)"
  )
  .option(
    "--no-secret",
    "Mark the variable as non-secret (when updating, the existing setting is preserved if neither --secret nor --no-secret is passed)"
  )
  .option(
    "--description <description:string>",
    "Set the variable description (when updating, the existing description is preserved if not passed)"
  )
  .option("--plain-secrets", "Push secrets as plain text")
  .option("--public", "Legacy option, use --no-secret instead")

  .action(add as any)
  .command(
    "seal",
    "Seal a value to the vault of its folder or user, reading it from stdin or a prompt. Writes it to the local <path>.variable.yaml for sync, or with --push to the remote. Only vault members can read it back, in the browser."
  )
  .arguments("<remote_path:string>")
  .option("--push", "Create or update the remote variable instead of the local file")
  .option(
    "--description <description:string>",
    "Set the variable description"
  )
  .action(seal as any);

export default command;
