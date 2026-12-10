import { updateToolResult } from "@/adapters";
import { useCategorizationRuleMutations } from "@/features/spending/hooks/use-categorization-rules";
import { useCreatePayee } from "@/features/spending/hooks/use-payees";
import type { ToolCallMessagePartProps } from "@assistant-ui/react";
import { makeAssistantToolUI } from "@assistant-ui/react";
import { Badge, Button, Card, CardContent, CardHeader, CardTitle, Spinner } from "@wealthfolio/ui";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { memo, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { useRuntimeContext } from "../../hooks/use-runtime-context";
import { unwrapSpendingResult } from "./spending-result-utils";
import type { CreateCategorizationRuleArgs, CreateCategorizationRuleOutput } from "../../types";

type CreateCategorizationRuleToolUIContentProps = Omit<
  ToolCallMessagePartProps<CreateCategorizationRuleArgs, CreateCategorizationRuleOutput>,
  "result"
> & { result?: unknown };

function formatMatchType(value?: string): string {
  return (value ?? "contains").replace(/_/g, " ");
}

function nextClientRuleId(): string | null {
  return globalThis.crypto?.randomUUID?.() ?? null;
}

function CreateCategorizationRuleLoadingState() {
  const { t } = useTranslation();
  return (
    <Card className="bg-muted/40 border-primary/10 w-full overflow-hidden">
      <CardContent className="flex items-center gap-3 py-5">
        <div className="bg-primary/10 flex h-9 w-9 shrink-0 items-center justify-center rounded-full">
          <Icons.Sparkles className="text-primary h-4 w-4 animate-pulse" />
        </div>
        <div className="min-w-0 flex-1">
          <p className="text-sm font-medium">{t("ai:createRule.drafting")}</p>
        </div>
        <Spinner className="text-muted-foreground h-4 w-4 shrink-0" />
      </CardContent>
    </Card>
  );
}

function CreateCategorizationRuleLegacyState({
  result,
}: {
  result: CreateCategorizationRuleOutput;
}) {
  const { t } = useTranslation();
  const title = result.ruleName ?? t("ai:createRule.categorizationRule");
  const message = result.message ?? t("ai:createRule.ruleCreated");

  return (
    <Card className="bg-card w-full overflow-hidden">
      <CardHeader className="pb-3">
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0">
            <CardTitle className="truncate text-sm">{title}</CardTitle>
            <p className="text-muted-foreground mt-1 text-xs">{message}</p>
          </div>
          <Badge variant="default" className="shrink-0">
            {t("ai:createRule.created")}
          </Badge>
        </div>
      </CardHeader>
      <CardContent className="grid gap-2 text-sm sm:grid-cols-2">
        {result.pattern ? (
          <div>
            <div className="text-muted-foreground text-xs">{t("ai:createRule.pattern")}</div>
            <div className="truncate font-medium">{result.pattern}</div>
          </div>
        ) : null}
        {result.matchType ? (
          <div>
            <div className="text-muted-foreground text-xs">{t("ai:createRule.match")}</div>
            <div className="truncate font-medium">{formatMatchType(result.matchType)}</div>
          </div>
        ) : null}
        {result.categoryPath ? (
          <div>
            <div className="text-muted-foreground text-xs">{t("ai:createRule.category")}</div>
            <div className="truncate font-medium">{result.categoryPath}</div>
          </div>
        ) : null}
      </CardContent>
    </Card>
  );
}

export function CreateCategorizationRuleToolUIContentImpl({
  result: rawResult,
  status,
  toolCallId,
}: CreateCategorizationRuleToolUIContentProps) {
  const result = useMemo(
    () => unwrapSpendingResult<CreateCategorizationRuleOutput>(rawResult),
    [rawResult],
  );
  const { t } = useTranslation();
  const runtime = useRuntimeContext();
  const threadId = runtime.currentThreadId;
  const { create } = useCategorizationRuleMutations();
  const createPayee = useCreatePayee();
  const [localSubmitted, setLocalSubmitted] = useState(false);
  const [persistError, setPersistError] = useState(false);
  const [createError, setCreateError] = useState(false);
  const [ruleIdOverride, setRuleIdOverride] = useState<string | null | undefined>(undefined);
  const resultRuleId = result?.rule?.id ?? null;

  useEffect(() => {
    setCreateError(false);
    setRuleIdOverride(undefined);
  }, [resultRuleId]);

  if (status?.type === "running") return <CreateCategorizationRuleLoadingState />;
  if (!result) return null;
  const rule = result.rule;
  if (!rule) return <CreateCategorizationRuleLegacyState result={result} />;

  const isSubmitted =
    localSubmitted || result.submitted === true || result.draftStatus === "created";
  const accountLabel =
    result.accountName ??
    (rule.accountId ? t("ai:createRule.scopedAccount") : t("ai:createRule.allAccounts"));
  const categoryPath = result.categoryPath ?? t("ai:createRule.selectedCategory");
  const message =
    result.message ??
    t("ai:createRule.draftedRule", { pattern: rule.pattern, category: categoryPath });

  const handleCreate = async () => {
    setPersistError(false);
    setCreateError(false);

    let created: Awaited<ReturnType<typeof create.mutateAsync>>;
    try {
      let ruleToCreate = ruleIdOverride === undefined ? rule : { ...rule, id: ruleIdOverride };
      // A payee named in the draft that didn't exist yet is created first, as
      // the rule editor does; a payee with that name by now is reused.
      if (result.newPayeeName) {
        const payee = await createPayee.mutateAsync(result.newPayeeName);
        ruleToCreate = { ...ruleToCreate, payeeId: payee.id };
      }
      created = await create.mutateAsync(ruleToCreate);
    } catch (error) {
      setCreateError(true);
      setRuleIdOverride(nextClientRuleId());
      console.error("Failed to create categorization rule:", error);
      return;
    }

    setLocalSubmitted(true);

    if (!threadId || !toolCallId) {
      setPersistError(true);
      return;
    }

    try {
      await updateToolResult({
        threadId,
        toolCallId,
        resultPatch: {
          submitted: true,
          draftStatus: "created",
          ruleId: created.id,
          submittedAt: new Date().toISOString(),
        },
      });
    } catch (error) {
      setPersistError(true);
      console.error("Failed to update categorization rule tool result:", error);
    }
  };

  return (
    <Card className="bg-card w-full overflow-hidden">
      <CardHeader className="pb-3">
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0">
            <CardTitle className="truncate text-sm">{rule.name}</CardTitle>
            <p className="text-muted-foreground mt-1 text-xs">{message}</p>
          </div>
          <Badge variant={isSubmitted ? "default" : "secondary"} className="shrink-0">
            {isSubmitted ? t("ai:createRule.created") : t("ai:createRule.draft")}
          </Badge>
        </div>
      </CardHeader>
      <CardContent className="space-y-4">
        <div className="grid gap-2 text-sm sm:grid-cols-2">
          {rule.matchType === "payee" ? (
            <div>
              <div className="text-muted-foreground text-xs">{t("ai:createRule.payee")}</div>
              <div className="truncate font-medium">{result.matchPayeeName}</div>
            </div>
          ) : (
            <>
              <div>
                <div className="text-muted-foreground text-xs">{t("ai:createRule.pattern")}</div>
                <div className="truncate font-medium">{rule.pattern}</div>
              </div>
              <div>
                <div className="text-muted-foreground text-xs">{t("ai:createRule.match")}</div>
                <div className="truncate font-medium">{formatMatchType(rule.matchType)}</div>
              </div>
            </>
          )}
          {result.payeeName ? (
            <div>
              <div className="text-muted-foreground text-xs">{t("ai:createRule.setsPayee")}</div>
              <div className="truncate font-medium">{result.payeeName}</div>
            </div>
          ) : null}
          {categoryPath ? (
            <div>
              <div className="text-muted-foreground text-xs">{t("ai:createRule.category")}</div>
              <div className="truncate font-medium">{categoryPath}</div>
            </div>
          ) : null}
          <div>
            <div className="text-muted-foreground text-xs">{t("ai:createRule.scope")}</div>
            <div className="truncate font-medium">{accountLabel}</div>
          </div>
        </div>

        <div className="flex items-center justify-end">
          <Button
            size="sm"
            onClick={handleCreate}
            disabled={isSubmitted || create.isPending || createPayee.isPending}
          >
            {create.isPending || createPayee.isPending ? (
              <Spinner className="me-2 h-4 w-4" />
            ) : isSubmitted ? (
              <Icons.Check className="me-2 h-4 w-4" />
            ) : null}
            {isSubmitted
              ? t("ai:createRule.ruleCreatedButton")
              : createError
                ? t("ai:createRule.retryCreate")
                : t("ai:createRule.createRule")}
          </Button>
        </div>
        {createError ? (
          <p className="text-destructive text-xs">{t("ai:createRule.notCreated")}</p>
        ) : null}
        {persistError ? (
          <p className="text-destructive text-xs">{t("ai:createRule.chatNotUpdated")}</p>
        ) : null}
      </CardContent>
    </Card>
  );
}

const CreateCategorizationRuleToolUIContent = memo(CreateCategorizationRuleToolUIContentImpl);

export const CreateCategorizationRuleToolUI = makeAssistantToolUI<
  CreateCategorizationRuleArgs,
  CreateCategorizationRuleOutput
>({
  toolName: "create_categorization_rule",
  render: (props) => <CreateCategorizationRuleToolUIContent {...props} />,
});
