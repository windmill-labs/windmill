#!/usr/bin/env bash
set -eou pipefail
script_dirpath="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

rm -rf "${script_dirpath}/src"

npx --yes @hey-api/openapi-ts@0.43.0  --input "${script_dirpath}/../backend/windmill-api/openapi.yaml" --output "${script_dirpath}/src" --useOptions  --schemas false
cat <<EOF - src/core/OpenAPI.ts > temp_file && mv temp_file src/core/OpenAPI.ts
const getEnv = (key: string) => {
  if (typeof window === "undefined") {
    // \`typeof\` first: where \`process\` is undeclared entirely (web worker), even
    // \`process?.env\` throws a ReferenceError.
    if (typeof process !== "undefined") {
      return process?.env?.[key];
    }
    return globalThis?.process?.env?.[key];
  }
  // browser
  return window?.process?.env?.[key];
};

const baseUrl = getEnv("BASE_INTERNAL_URL") ?? getEnv("BASE_URL") ?? "http://localhost:8000";
const baseUrlApi = (baseUrl ?? '') + "/api";

EOF
# Windmill's raw app wrapper sets WM_RAW_APP: such a bundle may call the API
# cross-origin (sandboxed apps run on an opaque origin), and the API answers
# `Access-Control-Allow-Origin: *`, which a credentialed request can never pair
# with. Every other consumer keeps credentials on.
if [[ "$OSTYPE" == "darwin"* ]]; then
  sed -i '' 's/WITH_CREDENTIALS: false/WITH_CREDENTIALS: !getEnv("WM_RAW_APP")/g' src/core/OpenAPI.ts
  sed -i '' 's/TOKEN: undefined/TOKEN: getEnv("WM_TOKEN")/g' src/core/OpenAPI.ts
  sed -i '' "s/BASE: '\/api'/BASE: baseUrlApi/g" src/core/OpenAPI.ts
else
  sed -i 's/WITH_CREDENTIALS: false/WITH_CREDENTIALS: !getEnv("WM_RAW_APP")/g' src/core/OpenAPI.ts
  sed -i 's/TOKEN: undefined/TOKEN: getEnv("WM_TOKEN")/g' src/core/OpenAPI.ts
  sed -i "s/BASE: '\/api'/BASE: baseUrlApi/g" src/core/OpenAPI.ts
fi



cp "${script_dirpath}/client.ts" "${script_dirpath}/src/"
cp "${script_dirpath}/wacError.ts" "${script_dirpath}/src/"
cp "${script_dirpath}/taskParams.ts" "${script_dirpath}/src/"
cp "${script_dirpath}/s3Types.ts" "${script_dirpath}/src/"
cp "${script_dirpath}/aiSettings.ts" "${script_dirpath}/src/"
cp "${script_dirpath}/sqlUtils.ts" "${script_dirpath}/src/"
echo "" >> "${script_dirpath}/src/index.ts"
echo 'export type { DenoS3LightClientSettings } from "./s3Types";' >> "${script_dirpath}/src/index.ts"
echo "" >> "${script_dirpath}/src/index.ts"
echo 'export { type Base64, setClient, getWorkspace, workerHasInternalServer, SHARED_FOLDER, getStatePath, getInternalState, setInternalState, getResumeEndpoints, getResult, getResultMaybe, resolveDefaultResource, databaseUrlFromResource, base64ToUint8Array, uint8ArrayToBase64, getVariable, setVariable, getResource, setResource, getResumeUrls, setState, setProgress, getProgress, workerIsDraining, getState, getIdToken, getAiSettingsConnection, getVercelAiSettingsConnection, getLangchainAiSettingsConnection, getAiConnection, type AiProvider, type AiConnection, type AnthropicKeyConnection, type AiSettingsProvider, type OpenAiConnection, type AnthropicConnection, type VercelOpenAiConnection, type VercelAnthropicConnection, type LangchainOpenAiConnection, type LangchainAnthropicConnection, denoS3LightClientSettings, cancelJob, loadS3FileStream, loadS3File, writeS3File, deleteS3File, signS3Objects, signS3Object, getPresignedS3PublicUrls, getPresignedS3PublicUrl, task, taskScript, taskFlow, workflow, step, sleep, parallel, waitForApproval, getApprovalUrls, type TaskOptions, type TaskRetry, type Jsonified, type JsonifiedFn, WorkflowCtx, _workflowCtx, setWorkflowCtx, StepSuspend, runScript, runScriptAsync, runScriptByPath, runScriptByHash, runScriptByPathAsync, runScriptByHashAsync, type RunScriptAsyncOptions, runFlow, runFlowAsync, testFlow, testFlowAsync, waitJob, getRootJobId, setFlowUserState, getFlowUserState, usernameToEmail, requestInteractiveSlackApproval, type Sql, requestInteractiveTeamsApproval, appendToResultStream, streamResult, datatable, ducklake, upsertPartition, appendPartition, type DucklakeMaterializeOptions, type SqlStatement, type DatatableSqlTemplateFunction, type SqlTemplateFunction, type S3Object, type S3ObjectRecord, type S3ObjectURI, commitKafkaOffsets } from "./client";' >> "${script_dirpath}/src/index.ts"

# Build default export by combining client utilities + services
# This preserves backward compatibility for `import wmill from "windmill-client"`
# while enabling tree-shaking for named imports
cat >> "${script_dirpath}/src/index.ts" << 'INDEXEOF'

import {
  setClient,
  getVariable,
  setVariable,
  getResource,
  setResource,
  getResumeUrls,
  setState,
  setProgress,
  getProgress,
  workerIsDraining,
  getState,
  getIdToken,
  getAiSettingsConnection,
  getVercelAiSettingsConnection,
  getLangchainAiSettingsConnection,
  getAiConnection,
  denoS3LightClientSettings,
  cancelJob,
  loadS3FileStream,
  loadS3File,
  writeS3File,
  deleteS3File,
  signS3Objects,
  signS3Object,
  getPresignedS3PublicUrls,
  getPresignedS3PublicUrl,
  task,
  taskScript,
  taskFlow,
  workflow,
  step,
  sleep,
  parallel,
  waitForApproval,
  getApprovalUrls,
  WorkflowCtx,
  _workflowCtx,
  setWorkflowCtx,
  StepSuspend,
  runScript,
  runScriptAsync,
  runScriptByPath,
  runScriptByHash,
  runScriptByPathAsync,
  runScriptByHashAsync,
  runFlow,
  runFlowAsync,
  testFlow,
  testFlowAsync,
  waitJob,
  getRootJobId,
  setFlowUserState,
  getFlowUserState,
  usernameToEmail,
  requestInteractiveSlackApproval,
  requestInteractiveTeamsApproval,
  appendToResultStream,
  streamResult,
  datatable,
  ducklake,
  upsertPartition,
  appendPartition,
  SHARED_FOLDER,
  getWorkspace,
  getStatePath,
  getInternalState,
  setInternalState,
  getResumeEndpoints,
  getResult,
  getResultMaybe,
  resolveDefaultResource,
  databaseUrlFromResource,
  base64ToUint8Array,
  uint8ArrayToBase64,
  parseS3Object,
  commitKafkaOffsets,
} from "./client";

import {
  AdminService,
  AuditService,
  FlowService,
  GranularAclService,
  GroupService,
  JobService,
  ResourceService,
  VariableService,
  ScriptService,
  ScheduleService,
  SettingsService,
  UserService,
  WorkspaceService,
  TeamsService,
} from "./services.gen";

const wmill = {
  // Client utilities
  setClient,
  getVariable,
  setVariable,
  getResource,
  setResource,
  getResumeUrls,
  setState,
  setProgress,
  getProgress,
  workerIsDraining,
  getState,
  getIdToken,
  getAiSettingsConnection,
  getVercelAiSettingsConnection,
  getLangchainAiSettingsConnection,
  getAiConnection,
  denoS3LightClientSettings,
  cancelJob,
  loadS3FileStream,
  loadS3File,
  writeS3File,
  deleteS3File,
  signS3Objects,
  signS3Object,
  getPresignedS3PublicUrls,
  getPresignedS3PublicUrl,
  task,
  taskScript,
  taskFlow,
  workflow,
  step,
  sleep,
  parallel,
  waitForApproval,
  getApprovalUrls,
  WorkflowCtx,
  _workflowCtx,
  setWorkflowCtx,
  StepSuspend,
  runScript,
  runScriptAsync,
  runScriptByPath,
  runScriptByHash,
  runScriptByPathAsync,
  runScriptByHashAsync,
  runFlow,
  runFlowAsync,
  testFlow,
  testFlowAsync,
  waitJob,
  getRootJobId,
  setFlowUserState,
  getFlowUserState,
  usernameToEmail,
  requestInteractiveSlackApproval,
  requestInteractiveTeamsApproval,
  appendToResultStream,
  streamResult,
  datatable,
  ducklake,
  upsertPartition,
  appendPartition,
  SHARED_FOLDER,
  getWorkspace,
  getStatePath,
  getInternalState,
  setInternalState,
  getResumeEndpoints,
  getResult,
  getResultMaybe,
  resolveDefaultResource,
  databaseUrlFromResource,
  base64ToUint8Array,
  uint8ArrayToBase64,
  parseS3Object,
  commitKafkaOffsets,
  // Services
  AdminService,
  AuditService,
  FlowService,
  GranularAclService,
  GroupService,
  JobService,
  ResourceService,
  VariableService,
  ScriptService,
  ScheduleService,
  SettingsService,
  UserService,
  WorkspaceService,
  TeamsService,
};

export default wmill;
INDEXEOF
