import { colors } from "@cliffy/ansi/colors";
import * as log from "../../core/log.ts";

let GLOBAL_VERSIONS: {
  remoteMajor: number | undefined;
  remoteMinor: number | undefined;
} = {
  remoteMajor: undefined,
  remoteMinor: undefined,
};

export function updateGlobalVersions(version: string) {
  // A server answers with the edition alone ("EE"/"CE") when the request's token cannot
  // authenticate on a global route (none, scoped, workspace-bound or a job token). Only
  // servers far past 1.585 do that, so it reads as a current one.
  if (!/\d/.test(version)) {
    GLOBAL_VERSIONS = {
      remoteMajor: 1,
      remoteMinor: Number.MAX_SAFE_INTEGER,
    };
    return;
  }
  try {
    const [prefix, remoteMinorStr] = version.split(".");

    GLOBAL_VERSIONS = {
      remoteMajor: parseInt(prefix.split("v")[1]),
      remoteMinor: parseInt(remoteMinorStr),
    };
  } catch (e) {
    log.info(colors.gray(`Error reading remote version: ${e}`));
  }
}

export function isVersionsGeq1585(): boolean {
  return (
    GLOBAL_VERSIONS.remoteMajor !== undefined &&
    GLOBAL_VERSIONS.remoteMajor >= 1 &&
    GLOBAL_VERSIONS.remoteMinor !== undefined &&
    GLOBAL_VERSIONS.remoteMinor >= 585
  );
}
