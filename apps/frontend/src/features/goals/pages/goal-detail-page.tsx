import { useBackNavigation } from "@/pages/layouts/mobile-stack/use-mobile-stack";
import { formatZonedDateKey } from "@/features/spending/lib/timezone";
import { parseLocalDate } from "@/lib/utils";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  Button,
  AnimatedToggleGroup,
  Page,
  PageContent,
  PageHeader,
  Skeleton,
  Tabs,
  TabsContent,
  Spinner,
} from "@wealthfolio/ui";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Badge } from "@wealthfolio/ui/components/ui/badge";
import { useState, useMemo, useCallback, useEffectEvent } from "react";
import { useEffectOnChange } from "@/hooks/use-effect-on-change";
import { useTranslation } from "react-i18next";
import { Link, useNavigate, useParams } from "react-router-dom";
import { ActionPalette, type ActionPaletteGroup } from "@/components/action-palette";
import {
  useGoalDetail,
  useGoalPlanMutations,
  useRetirementOverview,
  useSaveUpOverview,
} from "../hooks/use-goal-detail";
import { useGoalProjectionExport, type GoalProjection } from "../hooks/use-goal-projection-export";
import { useGoalMutations, useGoals } from "../hooks/use-goals";
import { useSettingsContext } from "@/lib/settings-provider";
import type { PlannerMode, RetirementOverview } from "@/lib/types";
import type { RetirementPlan } from "@/features/goals/retirement-planner/types";
import {
  parseSettingsJson,
  normalizeRetirementPlan,
  createDefaultRetirementPlan,
  inferBirthYearMonthFromAge,
  planCalendar,
} from "@/features/goals/retirement-planner/lib/plan-adapter";
import { buildGoalMilestones } from "@/features/goals/retirement-planner/lib/goal-milestones";
import { usePortfolioData } from "@/features/goals/retirement-planner/hooks/use-portfolio";
import DashboardPage from "@/features/goals/retirement-planner/pages/dashboard-page";
import RiskLabPage from "@/features/goals/retirement-planner/pages/risk-lab-page";
import SaveUpDetailPage from "../save-up/components/save-up-detail";
import { EntityImageDialog } from "@/components/entity-image/entity-image-dialog";
import { GoalCoverImage } from "../components/goal-card";
import { GoalEditDialog } from "../components/goal-edit-dialog";
import { GoalFundingEditor } from "../components/goal-funding-editor";

const GOAL_TYPE_KEYS: Record<string, string> = {
  retirement: "type.retirement",
  education: "type.education",
  home: "type.home",
  car: "type.car",
  wedding: "type.wedding",
  custom_save_up: "type.custom_save_up",
};

export default function GoalDetailPage() {
  const { t } = useTranslation();
  const { goalId } = useParams<{ goalId: string }>();
  const navigate = useNavigate();
  const goBack = useBackNavigation("/goals");

  const { goal, plan, fundingRules, isLoading, error } = useGoalDetail(goalId);
  const { savePlanMutation } = useGoalPlanMutations(goalId ?? "");
  const { mutateAsync: savePlan } = savePlanMutation;
  const { deleteMutation } = useGoalMutations();
  // Back to the list once the goal is deleted, from the result rather than the
  // delete's own callback: React Query skips that callback while a phone screen
  // is out of sight, which left the deleted goal's page open. Only a change of
  // the result steps back, so a screen still on its way out can't step twice.
  const leaveDeletedGoal = useEffectEvent(() => goBack());
  const goalDeleted = deleteMutation.isSuccess;
  useEffectOnChange(() => {
    if (goalDeleted) leaveDeletedGoal();
  }, [goalDeleted]);
  const { settings } = useSettingsContext();
  const todayISO = formatZonedDateKey(new Date(), settings?.timezone);
  const today = useMemo(() => parseLocalDate(todayISO), [todayISO]);

  const isRetirement = goal?.goalType === "retirement";
  const isSaveUp = goal && !isRetirement;
  const baseCurrency = settings?.baseCurrency ?? goal?.currency ?? "USD";

  // Fetch backend-computed retirement overview when a retirement plan exists
  const retirementOverviewQuery = useRetirementOverview(isRetirement && plan ? goalId : undefined);
  const valuationIncomplete = goal?.summaryCurrentValue == null;
  // A failed refresh can leave a previous projection in the query cache.
  const projectionUnavailable = valuationIncomplete || Boolean(retirementOverviewQuery.error);
  const retirementOverview = projectionUnavailable ? undefined : retirementOverviewQuery.data;

  // Fetch backend-computed save-up overview when this is a save-up goal
  const { data: saveUpOverview } = useSaveUpOverview(isSaveUp ? goalId : undefined);

  const eligibleAccountIds = useMemo(() => fundingRules.map((r) => r.accountId), [fundingRules]);

  // Parse retirement plan from settings JSON
  const retirementPlan: RetirementPlan = useMemo(() => {
    if (!plan?.settingsJson || plan.planKind !== "retirement") {
      return createDefaultRetirementPlan(baseCurrency, today);
    }
    return { ...parseSettingsJson(plan.settingsJson, today), currency: baseCurrency };
  }, [baseCurrency, plan, today]);

  // DC-linked account IDs from retirement plan income streams
  const dcLinkedAccountIds = useMemo(() => {
    return retirementPlan.incomeStreams
      .filter((s) => s.streamType === "dc" && s.linkedAccountId)
      .map((s) => s.linkedAccountId!);
  }, [retirementPlan]);

  // Feed portfolio data from funding-rule-derived accounts
  const portfolioData = usePortfolioData(isRetirement ? eligibleAccountIds : undefined);

  // Retirement pages land on Overview because all primary settings live in the dashboard sidebar.
  const [activeTab, setActiveTab] = useState("overview");
  // Returning to What If on recovery would discard edits made during the outage.
  useEffectOnChange(() => {
    if (projectionUnavailable) setActiveTab("overview");
  }, [projectionUnavailable]);

  const handleSaveRetirementPlan = useCallback(
    async (updated: RetirementPlan, nextPlannerMode?: PlannerMode) => {
      if (!goalId) return;
      // Backend auto-refreshes summary after plan save
      await savePlan({
        goalId,
        planKind: "retirement",
        plannerMode: nextPlannerMode ?? plan?.plannerMode ?? "traditional",
        settingsJson: JSON.stringify(
          normalizeRetirementPlan({ ...updated, currency: baseCurrency }, today),
        ),
      });
    },
    [baseCurrency, goalId, plan?.plannerMode, savePlan, today],
  );

  const [editOpen, setEditOpen] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [actionPaletteOpen, setActionPaletteOpen] = useState(false);
  const [coverOpen, setCoverOpen] = useState(false);

  // The deterministic projection the screen shows: the year-by-year retirement
  // trajectory, or the save-up plan as saved.
  const projection: GoalProjection | null =
    goal?.summaryCurrentValue == null
      ? null
      : isRetirement && plan && retirementOverview
        ? {
            kind: "retirement",
            trajectory: retirementOverview.trajectory,
            incomeStreams: retirementPlan.incomeStreams,
          }
        : isSaveUp && saveUpOverview
          ? { kind: "save_up", trajectory: saveUpOverview.trajectory }
          : null;
  const exportProjection = useGoalProjectionExport(projection, {
    goalName: goal?.title ?? "",
    currency: baseCurrency,
    exportedOn: todayISO,
  });

  const handleDelete = () => {
    if (!goalId) return;
    deleteMutation.mutate(goalId);
  };

  if (isLoading) {
    return (
      <Page>
        <PageHeader heading={t("common:loading")} />
        <PageContent>
          <Skeleton className="h-64 w-full" />
        </PageContent>
      </Page>
    );
  }

  if (error || !goal) {
    return (
      <Page>
        <PageHeader heading={t("goals:detail.not_found_title")} />
        <PageContent>
          <div className="flex flex-col items-center gap-4 py-24">
            <p className="text-muted-foreground">{t("goals:detail.not_found_body")}</p>
            <Button onClick={goBack}>{t("goals:detail.back_to_goals")}</Button>
          </div>
        </PageContent>
      </Page>
    );
  }

  const typeKey = GOAL_TYPE_KEYS[goal.goalType];
  const typeLabel = typeKey ? t(`goals:${typeKey}`) : t("goals:detail.goal_fallback");
  const actionGroups = [
    {
      items: [
        {
          icon: Icons.Settings2,
          label: t("goals:detail.edit_goal"),
          onClick: () => setEditOpen(true),
        },
        {
          icon: Icons.ImageUp,
          label: t("common:image.change_cover"),
          onClick: () => setCoverOpen(true),
        },
        ...(exportProjection
          ? [
              {
                icon: Icons.Download,
                label: t("goals:export.action"),
                onClick: () => void exportProjection(),
              },
            ]
          : []),
        {
          icon: Icons.Trash,
          label: t("goals:detail.delete_goal"),
          onClick: () => setDeleteOpen(true),
          variant: "destructive",
        },
      ],
    },
  ] satisfies ActionPaletteGroup[];
  const hasRetirementTabs = isRetirement && Boolean(plan);
  const valuationNotice = valuationIncomplete ? (
    <div className="flex flex-col items-center gap-3 py-12 text-center">
      <p className="text-2xl font-semibold">N/A</p>
      <p className="text-muted-foreground text-sm">{t("common:valuation_incomplete")}</p>
      <Link to="/health" className="text-sm underline underline-offset-4">
        {t("common:notifications.review_the_details_in_the_health_center")}
      </Link>
    </div>
  ) : null;
  const showRetirementTabs = hasRetirementTabs && !projectionUnavailable;
  const retirementTabItems = [
    {
      value: "overview",
      label: (
        <span className="flex items-center gap-2">
          <Icons.CircleGauge className="size-3.5" />
          {t("goals:detail.tab_overview")}
        </span>
      ),
    },
    {
      value: "risk-lab",
      label: (
        <span className="flex items-center gap-2">
          <Icons.ShieldAlert className="size-3.5" />
          {t("goals:detail.tab_what_if")}
        </span>
      ),
    },
  ];
  const retirementTabs = showRetirementTabs ? (
    <div className="hidden md:block">
      <AnimatedToggleGroup
        variant="default"
        size="sm"
        rounded="full"
        className="bg-muted/60 p-1"
        items={retirementTabItems}
        value={activeTab}
        onValueChange={setActiveTab}
      />
    </div>
  ) : null;
  const retirementGuideAction =
    hasRetirementTabs && goalId ? (
      <Button
        type="button"
        variant="ghost"
        size="icon"
        className="h-9 w-9 rounded-full"
        aria-label={t("goals:detail.open_retirement_guide")}
        onClick={() => navigate(`/goals/${goalId}/guide`)}
      >
        <Icons.HelpCircle className="size-4" />
      </Button>
    ) : null;
  const mobileRetirementTabs = showRetirementTabs ? (
    <div className="mb-4 flex overflow-x-auto pb-1 md:hidden">
      <AnimatedToggleGroup
        variant="default"
        size="sm"
        rounded="full"
        className="bg-muted/60 mx-auto shrink-0 p-1"
        items={retirementTabItems}
        value={activeTab}
        onValueChange={setActiveTab}
      />
    </div>
  ) : null;
  const headerActions = (
    <div className="flex items-center gap-2">
      {retirementGuideAction}
      {retirementTabs}
      {goal.statusLifecycle === "achieved" && (
        <Badge variant="default">{t("goals:detail.achieved")}</Badge>
      )}
      <ActionPalette
        open={actionPaletteOpen}
        onOpenChange={setActionPaletteOpen}
        title={goal.title}
        groups={actionGroups}
      />
    </div>
  );
  const content = (
    <>
      <PageHeader
        heading={goal.title}
        text={
          goal.description
            ? t("goals:detail.header_with_description", {
                type: typeLabel,
                description: goal.description,
              })
            : t("goals:detail.header", { type: typeLabel })
        }
        onBack={goBack}
        actions={headerActions}
      />
      {goal && <GoalEditDialog goal={goal} open={editOpen} onClose={() => setEditOpen(false)} />}
      {goal && coverOpen && (
        <EntityImageDialog
          open
          onOpenChange={setCoverOpen}
          entityType="goal"
          entityId={goal.id}
          role="cover"
          description={goal.title}
          renderCurrent={(className) => (
            <GoalCoverImage goal={goal} className={`${className} object-cover`} />
          )}
          renderCandidate={(src, className) => (
            <GoalCoverImage goal={goal} src={src} className={`${className} object-cover`} />
          )}
        />
      )}
      <AlertDialog open={deleteOpen} onOpenChange={setDeleteOpen}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("goals:detail.delete_goal")}</AlertDialogTitle>
            <AlertDialogDescription>
              {t("goals:detail.delete_confirm", { title: goal.title })}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={deleteMutation.isPending}>
              {t("common:cancel")}
            </AlertDialogCancel>
            <AlertDialogAction
              onClick={handleDelete}
              disabled={deleteMutation.isPending}
              variant="destructive"
            >
              {deleteMutation.isPending ? (
                <>
                  <Spinner className="me-2 h-4 w-4" />
                  {t("goals:detail.deleting")}
                </>
              ) : (
                t("common:delete")
              )}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
      <PageContent>
        {valuationNotice && !hasRetirementTabs ? (
          <div className="space-y-6">
            {valuationNotice}
            <GoalFundingEditor
              goalId={goal.id}
              goalType={goal.goalType}
              dcLinkedAccountIds={dcLinkedAccountIds}
            />
          </div>
        ) : isRetirement ? (
          plan ? (
            <>
              {mobileRetirementTabs}
              <RetirementDetail
                onTabChange={setActiveTab}
                plan={retirementPlan}
                planVersion={plan.version}
                portfolioData={portfolioData}
                onSavePlan={handleSaveRetirementPlan}
                plannerMode={plan.plannerMode ?? "traditional"}
                goalId={goalId!}
                dcLinkedAccountIds={dcLinkedAccountIds}
                valuationNotice={valuationNotice}
                retirementOverview={retirementOverview}
                retirementOverviewError={retirementOverviewQuery.error}
                retirementOverviewIsFetching={retirementOverviewQuery.isFetching}
                onRetryOverview={() => void retirementOverviewQuery.refetch()}
                today={today}
              />
            </>
          ) : (
            <div className="space-y-3">
              <Skeleton className="h-10 w-64" />
              <Skeleton className="h-64 w-full" />
            </div>
          )
        ) : isSaveUp ? (
          <SaveUpDetailPage goal={goal} plan={plan} overview={saveUpOverview} />
        ) : (
          <div className="flex flex-col items-center gap-4 py-12">
            <p className="text-muted-foreground text-sm">{t("goals:detail.no_plan_yet")}</p>
          </div>
        )}
      </PageContent>
    </>
  );

  return (
    <Page>
      {hasRetirementTabs ? (
        <Tabs
          value={projectionUnavailable ? "overview" : activeTab}
          onValueChange={setActiveTab}
          className="contents"
        >
          {content}
        </Tabs>
      ) : (
        content
      )}
    </Page>
  );
}

function RetirementDetail({
  onTabChange,
  plan,
  planVersion,
  portfolioData,
  onSavePlan,
  plannerMode,
  goalId,
  dcLinkedAccountIds,
  valuationNotice,
  retirementOverview,
  retirementOverviewError,
  retirementOverviewIsFetching,
  onRetryOverview,
  today,
}: {
  onTabChange: (tab: string) => void;
  plan: RetirementPlan;
  planVersion: number;
  portfolioData: ReturnType<typeof usePortfolioData>;
  onSavePlan: (p: RetirementPlan, plannerMode?: PlannerMode) => Promise<unknown>;
  plannerMode: PlannerMode;
  goalId: string;
  dcLinkedAccountIds: string[];
  valuationNotice: React.ReactNode;
  retirementOverview?: RetirementOverview;
  retirementOverviewError?: Error | null;
  retirementOverviewIsFetching?: boolean;
  onRetryOverview?: () => void;
  today: Date;
}) {
  const navigate = useNavigate();
  const { goals } = useGoals();
  const goalMilestones = useMemo(
    () =>
      buildGoalMilestones(goals, {
        birthYearMonth:
          plan.personal.birthYearMonth ??
          inferBirthYearMonthFromAge(plan.personal.currentAge, today),
        startAge: planCalendar(plan.personal, today).firstAge,
        endAge: plan.personal.planningHorizonAge,
      }),
    [goals, plan.personal, today],
  );
  return (
    <>
      <TabsContent value="overview">
        <DashboardPage
          plan={plan}
          portfolioData={portfolioData}
          isLoading={portfolioData.isLoading}
          plannerMode={plannerMode}
          onSavePlan={onSavePlan}
          onNavigateToTab={onTabChange}
          valuationNotice={valuationNotice}
          retirementOverview={retirementOverview}
          retirementOverviewError={retirementOverviewError}
          retirementOverviewIsFetching={retirementOverviewIsFetching}
          onRetryOverview={onRetryOverview}
          goalId={goalId}
          dcLinkedAccountIds={dcLinkedAccountIds}
          goalMilestones={goalMilestones}
          onOpenGoal={(id) => navigate(`/goals/${id}`)}
          today={today}
        />
      </TabsContent>

      <TabsContent value="risk-lab">
        <RiskLabPage
          plan={plan}
          planVersion={planVersion}
          totalValue={portfolioData.totalValue}
          isLoading={portfolioData.isLoading}
          retirementOverview={retirementOverview}
          plannerMode={plannerMode}
          goalId={goalId}
          today={today}
        />
      </TabsContent>
    </>
  );
}
