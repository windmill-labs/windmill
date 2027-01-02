import * as wmill from "../../gen/services.gen.ts";

const POLL_MS = 3000;
const MAX_WAIT_MS = 10 * 60 * 1000;

/** Deletes a workspace and returns once it is gone: the server answers before finishing a deletion
 * that outlasts the request. */
export async function deleteWorkspaceAndWait(workspace: string): Promise<string> {
  const answer = await wmill.deleteWorkspace({ workspace });
  if (!answer.includes("continues in the background")) return answer;
  const deadline = Date.now() + MAX_WAIT_MS;
  while (Date.now() < deadline) {
    await new Promise((resolve) => setTimeout(resolve, POLL_MS));
    if (!(await wmill.existsWorkspace({ requestBody: { id: workspace } }))) {
      return `Deleted workspace ${workspace}`;
    }
  }
  throw new Error(
    `${workspace} is still being deleted, or its deletion failed. Try again later.`,
  );
}
