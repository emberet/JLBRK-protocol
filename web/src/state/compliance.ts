// 18+ and Terms acknowledgements (spec §8.7). Stored locally now; the bet
// flow also records a wallet-signed acceptance server-side (decision 2).
// Wallet connect and betting fail closed until both are given.

import { useCallback, useEffect, useState } from "react";

const AGE_KEY = "jlbrk.age_ok";
const TOS_KEY = "jlbrk.tos_version";

function read(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function write(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    // Private mode or blocked storage: the answer lasts for this page only.
  }
}

export interface Compliance {
  /** null = not answered yet */
  ageOk: boolean | null;
  tosAccepted: boolean;
  answerAge: (ok: boolean) => void;
  acceptTos: () => void;
  canBet: boolean;
}

export function useCompliance(tosVersion: string | undefined): Compliance {
  const [ageOk, setAgeOk] = useState<boolean | null>(() => {
    const v = read(AGE_KEY);
    return v === "yes" ? true : v === "no" ? false : null;
  });
  const [tosSeen, setTosSeen] = useState<string | null>(() => read(TOS_KEY));
  useEffect(() => {
    const onStorage = () => setTosSeen(read(TOS_KEY));
    window.addEventListener("storage", onStorage);
    window.addEventListener("jlbrk:tos", onStorage);
    return () => {
      window.removeEventListener("storage", onStorage);
      window.removeEventListener("jlbrk:tos", onStorage);
    };
  }, []);
  const answerAge = useCallback((ok: boolean) => {
    write(AGE_KEY, ok ? "yes" : "no");
    setAgeOk(ok);
  }, []);
  const acceptTos = useCallback(() => {
    if (!tosVersion) return;
    write(TOS_KEY, tosVersion);
    setTosSeen(tosVersion);
    window.dispatchEvent(new Event("jlbrk:tos"));
  }, [tosVersion]);
  const tosAccepted = !!tosVersion && tosSeen === tosVersion;
  return { ageOk, tosAccepted, answerAge, acceptTos, canBet: ageOk === true && tosAccepted };
}
