import { useId, useState } from "react";
import { useTranslation } from "react-i18next";

import { setSecret } from "@/adapters";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Input } from "@wealthfolio/ui/components/ui/input";

const CREDENTIAL_REFERENCE = /^__SECRET__(custom-provider-key:[0-9a-f-]{36})$/;

function findCredential(headers: string | undefined) {
  if (!headers) return undefined;
  try {
    const parsed: unknown = JSON.parse(headers);
    if (!parsed || typeof parsed !== "object") return undefined;
    for (const [header, value] of Object.entries(parsed)) {
      const key = typeof value === "string" ? CREDENTIAL_REFERENCE.exec(value)?.[1] : undefined;
      if (key) return { header, key };
    }
  } catch {
    return undefined;
  }
}

export function CustomProviderCredential({ headers }: { headers?: string }) {
  const { t } = useTranslation();
  const id = useId();
  const credential = findCredential(headers);
  const [value, setValue] = useState("");
  const [status, setStatus] = useState<"idle" | "saving" | "saved" | "error">("idle");
  if (!credential) return null;

  const isSaving = status === "saving";
  const trimmedValue = value.trim();
  const save = async () => {
    if (isSaving || !trimmedValue) return;
    setStatus("saving");
    try {
      await setSecret(credential.key, trimmedValue);
      setValue("");
      setStatus("saved");
    } catch {
      setStatus("error");
    }
  };

  return (
    <div className="space-y-2 rounded-xl border p-4">
      <label className="text-sm font-medium" htmlFor={id}>
        {t("settings:market_data_page.credential_header", { header: credential.header })}
      </label>
      <p className="text-muted-foreground text-xs">
        {t("settings:market_data_page.credential_header_help")}
      </p>
      <div className="flex gap-2">
        <Input
          id={id}
          type="password"
          autoComplete="off"
          value={value}
          disabled={isSaving}
          onChange={(event) => setValue(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              void save();
            }
          }}
        />
        <Button type="button" disabled={!trimmedValue || isSaving} onClick={save}>
          {t("common:save")}
        </Button>
      </div>
      {status === "saved" && (
        <p className="text-xs" role="status">
          {t("common:notifications.api_key_saved")}
        </p>
      )}
      {status === "error" && (
        <p className="text-destructive text-xs" role="alert">
          {t("common:notifications.failed_to_save_api_key")}
        </p>
      )}
    </div>
  );
}
