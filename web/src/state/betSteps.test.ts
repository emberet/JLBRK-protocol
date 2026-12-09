import { describe, expect, it } from "vitest";
import { type BetInputs, STEP_TEXT, betStep, fixFor } from "./betSteps";
import { BETTING_OFF_NOTICE } from "./bettingCopy";

const ready: BetInputs = {
  bettingEnabled: true,
  ageOk: true,
  tosAccepted: true,
  connected: true,
  canSign: true,
  signed: true,
  windowOpen: true,
  epochBetting: true,
};

describe("betStep", () => {
  it("never asks for a signature while betting is off, whatever else is true", () => {
    expect(betStep({ ...ready, bettingEnabled: false })).toBe("display_only");
    expect(betStep({ ...ready, bettingEnabled: undefined })).toBe("display_only");
    expect(STEP_TEXT.display_only).toBe(
      "Betting isn't open yet. Matches are live now; entries open once the arena's betting goes live. " +
        "You can connect a wallet to show your address; this site will not ask it to sign anything.",
    );
    expect(STEP_TEXT.display_only.startsWith(BETTING_OFF_NOTICE)).toBe(true);
    // Nothing in the notice reads as if an entry could be made now.
    expect(STEP_TEXT.display_only).not.toMatch(/\$1|TWAP|refund|burn|prize|Display-only/i);
  });

  it("walks the gates in order", () => {
    expect(betStep({ ...ready, ageOk: null })).toBe("age");
    expect(betStep({ ...ready, ageOk: false })).toBe("age");
    expect(betStep({ ...ready, tosAccepted: false })).toBe("terms_page");
    expect(betStep({ ...ready, connected: false })).toBe("connect");
    expect(betStep({ ...ready, canSign: false })).toBe("cannot_sign");
    expect(betStep({ ...ready, signed: false })).toBe("sign_terms");
    expect(betStep({ ...ready, windowOpen: false })).toBe("wait_window");
    expect(betStep({ ...ready, epochBetting: false })).toBe("epoch_display_only");
    expect(betStep(ready)).toBe("ready");
  });

  it("lets the Terms be signed before the betting window opens", () => {
    expect(betStep({ ...ready, signed: false, windowOpen: false })).toBe("sign_terms");
  });

  it("maps server codes to fixes", () => {
    expect(fixFor("no_token_account")).toBe("buy");
    expect(fixFor("insufficient_tokens")).toBe("buy");
    expect(fixFor("insufficient_sol")).toBe("sol");
    expect(fixFor("terms_needed")).toBe("terms");
    expect(fixFor("something_new")).toBeNull();
    expect(fixFor(null)).toBeNull();
  });
});
