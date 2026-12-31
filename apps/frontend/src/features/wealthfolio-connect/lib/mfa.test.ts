import type { User } from "@supabase/supabase-js";
import { describe, expect, it } from "vitest";
import { backendError } from "@/lib/backend-error";
import {
  hasVerifiedTotpFactor,
  isMfaCodeRejected,
  isMfaRequiredError,
  isSavedLoginGone,
} from "./mfa";

describe("two-factor helpers", () => {
  // Commands reach the app as a BackendError that keeps only a reviewed code.
  it.each([
    ["API error 403: MFA_REQUIRED: Two-factor required (request_id=r)", isMfaRequiredError],
    ["API error (403): MFA_REQUIRED: Enter a code", isMfaRequiredError],
    [{ code: 403, errorCode: "MFA_REQUIRED", message: "Enter a code" }, isMfaRequiredError],
    ["CONNECT_SESSION_EXPIRED: Session expired. Please sign in again.", isSavedLoginGone],
    [{ code: 403, errorCode: "CONNECT_SESSION_EXPIRED", message: "" }, isSavedLoginGone],
    ["CONNECT_MFA_CODE_REJECTED: Invalid TOTP code entered (r)", isMfaCodeRejected],
    [{ code: 400, errorCode: "CONNECT_MFA_CODE_REJECTED", message: "" }, isMfaCodeRejected],
  ])("keeps the two-factor outcome of a command error: %j", (payload, isOutcome) => {
    const error = backendError(payload);
    expect(isOutcome(error)).toBe(true);
    expect(
      [isMfaRequiredError, isSavedLoginGone, isMfaCodeRejected].filter((is) => is(error)),
    ).toEqual([isOutcome]);
    expect(isOutcome(backendError({ code: 500, errorCode: "internal_error" }))).toBe(false);
  });

  it.each([
    [new Error("Unexpected error: API error 403: MFA_REQUIRED: Enter a code (requestId=x)"), true],
    ["API error (403): MFA_REQUIRED: Enter a code", true],
    [new Error("API error 403: SUBSCRIPTION_CANCELED: Denied"), false],
    [new Error("API error 403: NOT_MFA_REQUIRED_X"), false],
    [null, false],
    [{ code: "MFA_REQUIRED" }, false],
  ])("detects the cloud API's MFA denial: %s", (error, expected) => {
    expect(isMfaRequiredError(error)).toBe(expected);
  });

  it.each([
    [{ code: "mfa_verification_failed" }, true],
    [{ code: "mfa_challenge_expired" }, true],
    [{ code: "over_request_rate_limit" }, false],
    [new Error("CONNECT_MFA_CODE_REJECTED: Invalid TOTP code entered (requestId=x)"), true],
    ["CONNECT_MFA_CODE_REJECTED: Invalid TOTP code entered", true],
    [new Error("network"), false],
    [undefined, false],
  ])("tells a rejected code from other failures: %s", (error, expected) => {
    expect(isMfaCodeRejected(error)).toBe(expected);
  });

  it("counts only verified authenticator apps", () => {
    const user = (factors: User["factors"]) => ({ factors }) as User;
    const factor = (status: "verified" | "unverified", type: "totp" | "phone" = "totp") => ({
      id: `${type}-${status}`,
      factor_type: type,
      status,
      created_at: "",
      updated_at: "",
    });
    expect(hasVerifiedTotpFactor(user([factor("verified")]))).toBe(true);
    expect(hasVerifiedTotpFactor(user([factor("unverified")]))).toBe(false);
    expect(hasVerifiedTotpFactor(user([factor("verified", "phone")]))).toBe(false);
    expect(hasVerifiedTotpFactor(user(undefined))).toBe(false);
    expect(hasVerifiedTotpFactor(null)).toBe(false);
  });

  it.each([
    [Object.assign(new Error("Auth session missing!"), { name: "AuthSessionMissingError" }), true],
    [{ code: "refresh_token_not_found" }, true],
    [
      new Error(
        "Unexpected error: CONNECT_SESSION_EXPIRED: Session expired. Please sign in again.",
      ),
      true,
    ],
    [new Error("API error 403: MFA_REQUIRED: Enter a code"), false],
    [new Error("Request failed: network"), false],
    [{ code: "mfa_verification_failed" }, false],
  ])("tells a deleted login from other failures: %s", (error, expected) => {
    expect(isSavedLoginGone(error)).toBe(expected);
  });
});
