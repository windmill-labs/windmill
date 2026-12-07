import { expect, test } from "bun:test";
import { deployItem } from "../windmill-utils-internal/src/deploy.ts";

// A folder's owners, ACL and identity rules name `u/<username>`, which is per-(workspace, email).
// Alice is the same person under two usernames, Bob exists only in the source, `g/only-src` is a
// source-only group and `g/igroup` an instance group.
function folderProvider(
  captured: [string, any][],
  folder: Record<string, unknown>,
  target?: Record<string, unknown>,
) {
  const users: Record<string, { email: string; username: string }[]> = {
    src: [
      { username: "alice_src", email: "alice@corp" },
      { username: "bob", email: "bob@corp" },
    ],
    dst: [{ username: "alice_dst", email: "alice@corp" }],
  };
  return {
    existsFolder: async () => !!target,
    getFolder: async (p: { workspace: string }) =>
      p.workspace === "src" ? folder : target,
    listUsers: async (p: { workspace: string }) => users[p.workspace],
    listGroups: async (p: { workspace: string; page?: number }) =>
      p.workspace === "dst" && p.page === 1 ? [{ name: "both" }] : [],
    listGroupNames: async (p: { workspace: string }) =>
      p.workspace === "dst" ? ["both", "igroup"] : [],
    createFolder: async (p: any) =>
      void captured.push(["createFolder", p.requestBody]),
    updateFolder: async (p: any) =>
      void captured.push(["updateFolder", p.requestBody]),
  } as any;
}

const source = {
  name: "x",
  owners: ["u/alice_src", "u/bob", "g/both", "g/igroup"],
  extra_perms: {
    "u/alice_src": true,
    "u/bob": true,
    "g/both": true,
    "g/only-src": false,
    "g/igroup": true,
  },
  default_permissioned_as: [{ path_glob: "**", permissioned_as: "u/alice_src" }],
};

test("deployItem: folder principals are translated into the target's naming", async () => {
  for (const [target, fn] of [
    [undefined, "createFolder"],
    [{ owners: ["u/alice_dst"] }, "updateFolder"],
  ] as const) {
    const captured: [string, any][] = [];
    const result = await deployItem(
      folderProvider(captured, source, target),
      "folder" as any,
      "f/x",
      "src",
      "dst",
    );

    expect(result.success).toBe(true);
    expect(captured.map(([name]) => name)).toEqual([fn]);
    const body = captured[0][1];
    expect(body.owners).toEqual(["u/alice_dst", "g/both", "g/igroup"]);
    expect(body.extra_perms).toEqual({
      "u/alice_dst": true,
      "g/both": true,
      "g/igroup": true,
    });
    expect(body.default_permissioned_as).toEqual([
      { path_glob: "**", permissioned_as: "u/alice_dst" },
    ]);
    expect(result.droppedAccess).toEqual(["u/bob", "g/only-src"]);
  }
});

test("deployItem: an instance group is not accepted as an identity rule", async () => {
  const captured: [string, any][] = [];
  const result = await deployItem(
    folderProvider(captured, {
      ...source,
      default_permissioned_as: [{ path_glob: "**", permissioned_as: "g/igroup" }],
    }),
    "folder" as any,
    "f/x",
    "src",
    "dst",
  );

  expect(result.success).toBe(false);
  expect(captured).toEqual([]);
  expect(result.error).toContain("g/igroup");
});

test("deployItem: updating a folder none of whose owners translate keeps the target's owners writable", async () => {
  // Owners are omitted so the target keeps its own, but `update_folder` writes the ACL on its own
  // and rejects one that does not grant every remaining owner write.
  const captured: [string, any][] = [];
  const result = await deployItem(
    folderProvider(
      captured,
      {
        ...source,
        owners: ["u/bob"],
        extra_perms: { "u/bob": true, "u/alice_src": false },
      },
      { owners: ["u/carol"] },
    ),
    "folder" as any,
    "f/x",
    "src",
    "dst",
  );

  expect(result.success).toBe(true);
  const body = JSON.parse(JSON.stringify(captured[0][1]));
  expect("owners" in body).toBe(false);
  expect(body.extra_perms).toEqual({ "u/alice_dst": false, "u/carol": true });
  expect(result.droppedAccess).toEqual(["u/bob"]);
});
