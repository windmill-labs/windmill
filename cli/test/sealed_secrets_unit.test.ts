import { expect, test } from "bun:test";
import { createPrivateKey, createPublicKey } from "node:crypto";
import { hpkeSeal, vaultScope } from "../src/utils/sealed_secrets.ts";

const hex = (s: string) => new Uint8Array(Buffer.from(s, "hex"));
const b64u = (s: string) => Buffer.from(s, "hex").toString("base64url");

// RFC 9180 A.1.1, the vector frontend/src/lib/sealedSecrets/crypto.test.ts also checks: the
// browser opens what this seals only while both match it.
test("hpkeSeal matches the RFC 9180 base mode vector", () => {
  const pkEm = "37fda3567bdbd628e88668c3c8d7e97d1d1253b6d4ea6d44c150f741f1bf4431";
  const skEm = "52c4a758a802cd8b936eceea314432798d5baf2d7e9235dc084ab1b9cfa2f736";
  const jwk = { kty: "OKP", crv: "X25519", x: b64u(pkEm), d: b64u(skEm) };
  const sealed = hpkeSeal(
    hex("3948cfe0ad1ddb695d780e59077195da6c56506b027329794ab02bca80815c4d"),
    hex("4f6465206f6e2061204772656369616e2055726e"),
    hex("436f756e742d30"),
    hex("4265617574792069732074727574682c20747275746820626561757479"),
    {
      privateKey: createPrivateKey({ key: jwk, format: "jwk" }),
      publicKey: createPublicKey({ key: jwk, format: "jwk" }),
    }
  );
  expect(Buffer.from(sealed).toString("hex")).toBe(
    pkEm +
      "f938558b5d72f1a23810b4be2ab4f84331acc02fc97babc53a52ae8218a355a96d8770ac83d07bea87e13c512a"
  );
});

test("vaultScope", () => {
  expect(vaultScope("f/payments/stripe")).toBe("f/payments");
  expect(vaultScope("u/alice/a/b")).toBe("u/alice");
  expect(vaultScope("f/payments")).toBeUndefined();
});
