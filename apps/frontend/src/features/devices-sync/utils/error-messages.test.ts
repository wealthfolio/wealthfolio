import i18n from "i18next";
import { describe, expect, it } from "vitest";
import {
  BackendError,
  backendError,
  PAIRING_INVALID_CODE,
  PAIRING_SESSION_EXPIRED,
} from "@/lib/backend-error";
import { SyncError } from "../types";
import { cloudSubscriptionErrorMessage, userFacingSyncErrorMessage } from "./error-messages";

describe("cloud subscription messages", () => {
  it.each([
    ["SUBSCRIPTION_REQUIRED", "connect:subscription.syncPausedDescription"],
    ["PLAN_UPGRADE_REQUIRED", "connect:upgrade.title"],
  ])("reads the code both runtimes now send (%s)", (code, key) => {
    expect(cloudSubscriptionErrorMessage(new BackendError(code))).toBe(i18n.t(key));
  });

  it("keeps reading the code inside event text", () => {
    expect(cloudSubscriptionErrorMessage("API error 403: SUBSCRIPTION_CANCELED: required")).toBe(
      i18n.t("connect:subscription.syncPausedDescription"),
    );
    expect(cloudSubscriptionErrorMessage(new BackendError("internal_error"))).toBeNull();
  });
});

describe("pairing error messages", () => {
  it("maps PAIRING_INVALID_CODE and PAIRING_SESSION_EXPIRED across BackendError, SyncError, and desktop API strings", () => {
    expect(userFacingSyncErrorMessage(new BackendError(PAIRING_INVALID_CODE))).toBe(
      i18n.t("sync:errors.invalidCode"),
    );
    expect(
      userFacingSyncErrorMessage(
        backendError("API error (400): PAIRING_INVALID_CODE: Invalid or already used pairing code"),
      ),
    ).toBe(i18n.t("sync:errors.invalidCode"));
    expect(userFacingSyncErrorMessage(SyncError.from(new BackendError(PAIRING_INVALID_CODE)))).toBe(
      i18n.t("sync:errors.invalidCode"),
    );
    expect(userFacingSyncErrorMessage(PAIRING_INVALID_CODE)).toBe(
      i18n.t("sync:errors.invalidCode"),
    );
    expect(userFacingSyncErrorMessage(new BackendError(PAIRING_SESSION_EXPIRED))).toBe(
      i18n.t("sync:errors.expired"),
    );
    expect(
      userFacingSyncErrorMessage(
        backendError("API error (400): PAIRING_SESSION_EXPIRED: Pairing session expired"),
      ),
    ).toBe(i18n.t("sync:errors.expired"));
    expect(userFacingSyncErrorMessage(PAIRING_SESSION_EXPIRED)).toBe(i18n.t("sync:errors.expired"));
  });
});
