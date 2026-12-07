// DEV ONLY: a stand-in Wallet Standard wallet for checking the site in a
// browser where no real wallet can be approved. Loaded from main.tsx only when
// import.meta.env.DEV and the URL has `mockwallet` (then remembered for this
// tab). Never part of a production build.
//
// Modes (query `mockwallet=reject,silent-ignore,...`):
//   reject         every prompt is rejected (code 4001)
//   silent-ignore  silent connect still opens a prompt (a wallet ignoring silent mode)
//   no-sign-tx     no solana:signTransaction feature
//   no-sign-msg    no solana:signMessage feature
//   modify-msg     signMessage returns a different signedMessage
//   mainnet-only   the wallet lists solana:mainnet only
//
// Every call is logged in window.__mockWallet.calls.

const B58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

function base58(bytes: Uint8Array): string {
  let n = 0n;
  for (const b of bytes) n = n * 256n + BigInt(b);
  let s = "";
  while (n > 0n) {
    s = B58[Number(n % 58n)] + s;
    n /= 58n;
  }
  for (const b of bytes) {
    if (b !== 0) break;
    s = "1" + s;
  }
  return s;
}

type Call = { method: string; silent?: boolean; at: number };
declare global {
  interface Window {
    __mockWallet?: { calls: Call[]; modes: string[]; address: string };
  }
}

const KEY = "jlbrk.mockwallet.key";
const AUTH = "jlbrk.mockwallet.authorized";
const ICON =
  "data:image/svg+xml;base64," +
  btoa('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect width="32" height="32" rx="6" fill="#7d2219"/><text x="16" y="22" font-size="16" text-anchor="middle" fill="#f1e9d6" font-family="monospace">M</text></svg>');

async function keyPair(): Promise<{ priv: CryptoKey; pub: Uint8Array }> {
  const stored = sessionStorage.getItem(KEY);
  if (stored) {
    const { pkcs8, raw } = JSON.parse(stored) as { pkcs8: number[]; raw: number[] };
    const priv = await crypto.subtle.importKey("pkcs8", new Uint8Array(pkcs8), { name: "Ed25519" }, false, ["sign"]);
    return { priv, pub: new Uint8Array(raw) };
  }
  const kp = (await crypto.subtle.generateKey({ name: "Ed25519" }, true, ["sign", "verify"])) as CryptoKeyPair;
  const pkcs8 = new Uint8Array(await crypto.subtle.exportKey("pkcs8", kp.privateKey));
  const raw = new Uint8Array(await crypto.subtle.exportKey("raw", kp.publicKey));
  sessionStorage.setItem(KEY, JSON.stringify({ pkcs8: [...pkcs8], raw: [...raw] }));
  return { priv: kp.privateKey, pub: raw };
}

/** An in-page Approve / Reject prompt standing in for the wallet's popup. */
function prompt(title: string, reject: boolean): Promise<boolean> {
  if (reject) return Promise.resolve(false);
  return new Promise((resolve) => {
    const box = document.createElement("div");
    box.setAttribute("data-mock-wallet-prompt", "");
    box.style.cssText =
      "position:fixed;right:16px;bottom:16px;z-index:99999;background:#111;color:#eee;padding:14px;border:2px solid #7d2219;font:13px monospace;max-width:320px";
    const p = document.createElement("p");
    p.textContent = `Mock Wallet: ${title}`;
    const yes = document.createElement("button");
    yes.textContent = "Approve";
    const no = document.createElement("button");
    no.textContent = "Reject";
    for (const b of [yes, no]) b.style.cssText = "margin:8px 8px 0 0;padding:4px 10px;border:1px solid #eee";
    const done = (ok: boolean) => {
      box.remove();
      resolve(ok);
    };
    yes.onclick = () => done(true);
    no.onclick = () => done(false);
    box.append(p, yes, no);
    document.body.append(box);
  });
}

function rejected(): Error {
  return Object.assign(new Error("User rejected the request."), { code: 4001 });
}

export async function installMockWallet(modeText: string): Promise<void> {
  const modes = modeText.split(",").map((m) => m.trim()).filter(Boolean);
  const has = (m: string) => modes.includes(m);
  const { priv, pub } = await keyPair();
  const address = base58(pub);
  const calls: Call[] = [];
  window.__mockWallet = { calls, modes, address };
  const chains = (has("mainnet-only") ? ["solana:mainnet"] : ["solana:mainnet", "solana:devnet", "solana:localnet"]) as `${string}:${string}`[];
  const features = [
    "standard:connect",
    "standard:disconnect",
    "standard:events",
    ...(has("no-sign-msg") ? [] : ["solana:signMessage"]),
    ...(has("no-sign-tx") ? [] : ["solana:signTransaction"]),
  ] as `${string}:${string}`[];
  const account = { address, publicKey: pub, chains, features, label: "Mock account" };
  let accounts: (typeof account)[] = [];
  const listeners = new Set<(p: { accounts: (typeof account)[] }) => void>();
  const emit = () => listeners.forEach((l) => l({ accounts }));
  const sign = async (bytes: Uint8Array) => new Uint8Array(await crypto.subtle.sign({ name: "Ed25519" }, priv, new Uint8Array(bytes)));

  const wallet = {
    version: "1.0.0" as const,
    name: "Mock Wallet",
    icon: ICON as `data:image/svg+xml;base64,${string}`,
    chains,
    get accounts() {
      return accounts;
    },
    features: {
      "standard:connect": {
        version: "1.0.0",
        async connect(input?: { silent?: boolean }) {
          const silent = !!input?.silent;
          calls.push({ method: "connect", silent, at: Date.now() });
          if (silent && !has("silent-ignore")) {
            accounts = sessionStorage.getItem(AUTH) ? [account] : [];
            return { accounts };
          }
          if (!(await prompt("connect to this site?", has("reject")))) throw rejected();
          sessionStorage.setItem(AUTH, "1");
          accounts = [account];
          return { accounts };
        },
      },
      "standard:disconnect": {
        version: "1.0.0",
        async disconnect() {
          calls.push({ method: "disconnect", at: Date.now() });
          sessionStorage.removeItem(AUTH);
          accounts = [];
          emit();
        },
      },
      "standard:events": {
        version: "1.0.0",
        on(_event: "change", l: (p: { accounts: (typeof account)[] }) => void) {
          listeners.add(l);
          return () => listeners.delete(l);
        },
      },
      ...(has("no-sign-msg")
        ? {}
        : {
            "solana:signMessage": {
              version: "1.0.0",
              async signMessage(...inputs: { message: Uint8Array }[]) {
                calls.push({ method: "signMessage", at: Date.now() });
                if (!(await prompt("sign a message?", has("reject")))) throw rejected();
                return Promise.all(
                  inputs.map(async ({ message }) => {
                    const signedMessage = has("modify-msg") ? new TextEncoder().encode("something else") : message;
                    return { signedMessage, signature: await sign(signedMessage) };
                  }),
                );
              },
            },
          }),
      ...(has("no-sign-tx")
        ? {}
        : {
            "solana:signTransaction": {
              version: "1.0.0",
              supportedTransactionVersions: ["legacy"],
              async signTransaction(...inputs: { transaction: Uint8Array }[]) {
                calls.push({ method: "signTransaction", at: Date.now() });
                if (!(await prompt("sign a transaction?", has("reject")))) throw rejected();
                return Promise.all(
                  inputs.map(async ({ transaction }) => {
                    // Legacy wire: shortvec signature count (one byte here), the
                    // signatures, then the message. The wallet is signer 0.
                    const n = transaction[0];
                    const msg = transaction.slice(1 + 64 * n);
                    const out = transaction.slice();
                    out.set(await sign(msg), 1);
                    return { signedTransaction: out };
                  }),
                );
              },
            },
          }),
    },
  };

  const register = (api: { register: (w: unknown) => void }) => api.register(wallet);
  window.addEventListener("wallet-standard:app-ready", (e) => register((e as CustomEvent).detail));
  window.dispatchEvent(new CustomEvent("wallet-standard:register-wallet", { detail: register }));
}
