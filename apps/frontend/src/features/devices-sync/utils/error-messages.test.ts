import i18n from "i18next";
import { describe, expect, it } from "vitest";
import {
  BackendError,
  backendError,
  DEVICE_LIMIT_EXCEEDED,
  DEVICE_SIGNATURE_EXPIRED,
  PAIRING_INVALID_CODE,
  PAIRING_SESSION_EXPIRED,
  RECENT_AUTH_REQUIRED,
} from "@/lib/backend-error";
import { SyncError, SyncErrorCodes } from "../types";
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

  it("maps DEVICE_SIGNATURE_EXPIRED and RECENT_AUTH_REQUIRED across BackendError, SyncError.from, and desktop API strings", () => {
    const expectedClock = i18n.t("sync:quietStatus.clockSkewDescription");
    expect(userFacingSyncErrorMessage(new BackendError(DEVICE_SIGNATURE_EXPIRED))).toBe(
      expectedClock,
    );
    expect(
      userFacingSyncErrorMessage(SyncError.from(new BackendError(DEVICE_SIGNATURE_EXPIRED))),
    ).toBe(expectedClock);
    expect(
      userFacingSyncErrorMessage(
        backendError("API error (401): DEVICE_SIGNATURE_EXPIRED: Timestamp outside allowed window"),
      ),
    ).toBe(expectedClock);
    expect(userFacingSyncErrorMessage(DEVICE_SIGNATURE_EXPIRED)).toBe(expectedClock);

    const expectedReauth = i18n.t("common:backendErrors.recentAuthRequired");
    expect(userFacingSyncErrorMessage(new BackendError(RECENT_AUTH_REQUIRED))).toBe(expectedReauth);
    expect(userFacingSyncErrorMessage(SyncError.from(new BackendError(RECENT_AUTH_REQUIRED)))).toBe(
      expectedReauth,
    );
    expect(
      userFacingSyncErrorMessage(
        backendError("API error (403): RECENT_AUTH_REQUIRED: Recent interactive sign-in required"),
      ),
    ).toBe(expectedReauth);
  });

  it("maps pairing cancelled and expired sync errors to user-facing messages", () => {
    expect(
      userFacingSyncErrorMessage(
        new SyncError(SyncErrorCodes.PAIRING_ENDED, "Pairing was cancelled", false),
      ),
    ).toBe(i18n.t("sync:errors.cancelled"));
    expect(userFacingSyncErrorMessage("Pairing was cancelled")).toBe(
      i18n.t("sync:errors.cancelled"),
    );
    expect(
      userFacingSyncErrorMessage(
        new SyncError(SyncErrorCodes.PAIRING_EXPIRED, "Pairing session expired", false),
      ),
    ).toBe(i18n.t("sync:errors.expired"));
  });

  it("maps DEVICE_LIMIT_EXCEEDED across BackendError, SyncError, and desktop API strings", () => {
    const expected = i18n.t("sync:errors.deviceLimitExceeded");
    expect(userFacingSyncErrorMessage(new BackendError(DEVICE_LIMIT_EXCEEDED))).toBe(expected);
    expect(
      userFacingSyncErrorMessage(SyncError.from(new BackendError(DEVICE_LIMIT_EXCEEDED))),
    ).toBe(expected);
    expect(
      userFacingSyncErrorMessage(
        backendError("API error (403): DEVICE_LIMIT_EXCEEDED: max 6 devices"),
      ),
    ).toBe(expected);
    expect(userFacingSyncErrorMessage("API error (403): DEVICE_LIMIT_EXCEEDED: max 6")).toBe(
      expected,
    );
  });
});
