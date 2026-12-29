import { Link, useNavigate } from "react-router-dom";
import { useTranslation } from "react-i18next";
import { motion } from "motion/react";
import { Button } from "@wealthfolio/ui/components/ui/button";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { useQuery } from "@tanstack/react-query";
import { getAccounts } from "@/adapters";
import { useShowConnectAccountLink } from "@/features/wealthfolio-connect/hooks/use-show-connect-account-link";
import { connectPagePath } from "@/features/wealthfolio-connect/lib/connect-url";
import { AccountType, isLiabilityAccountType } from "@/lib/constants";
import { QueryKeys } from "@/lib/query-keys";
import type { Account } from "@/lib/types";
import { useImportContext, reset, setStep } from "../context";
import { ImportAlert } from "../components/import-alert";
import { PhoneStepBar } from "../components/phone-step-bar";
import { PhoneSummaryGroup, PhoneSummaryRow } from "../components/phone-summary-rows";
import { useIsMobileViewport } from "@/hooks/use-platform";
import { Spinner } from "@wealthfolio/ui";

// ─────────────────────────────────────────────────────────────────────────────
// Animation Variants
// ─────────────────────────────────────────────────────────────────────────────

const containerVariants = {
  hidden: { opacity: 0 },
  visible: {
    opacity: 1,
    transition: {
      when: "beforeChildren",
      staggerChildren: 0.15,
    },
  },
} as const;

const itemVariants = {
  hidden: { opacity: 0, y: 20 },
  visible: {
    opacity: 1,
    y: 0,
    transition: {
      duration: 0.5,
      ease: [0.22, 1, 0.36, 1] as [number, number, number, number],
    },
  },
} as const;

const checkmarkVariants = {
  hidden: { scale: 0, opacity: 0 },
  visible: {
    scale: 1,
    opacity: 1,
    transition: {
      type: "spring",
      stiffness: 200,
      damping: 15,
      delay: 0.2,
    },
  },
} as const;

const checkIconVariants = {
  hidden: { pathLength: 0, opacity: 0 },
  visible: {
    pathLength: 1,
    opacity: 1,
    transition: {
      delay: 0.4,
      duration: 0.4,
      ease: "easeOut",
    },
  },
} as const;

// ─────────────────────────────────────────────────────────────────────────────
// Sub-components
// ─────────────────────────────────────────────────────────────────────────────

interface StatItemProps {
  label: string;
  value: number;
  variant?: "default" | "success" | "muted";
}

function StatItem({ label, value, variant = "default" }: StatItemProps) {
  const colorClasses = {
    default: "text-foreground",
    success: "text-success",
    muted: "text-muted-foreground",
  };

  return (
    <div className="text-center">
      <div className={`text-3xl font-semibold tabular-nums ${colorClasses[variant]}`}>{value}</div>
      <div className="text-muted-foreground mt-1 text-sm">{label}</div>
    </div>
  );
}

// ─────────────────────────────────────────────────────────────────────────────
// Main Component
// ─────────────────────────────────────────────────────────────────────────────

export function ContextResultStep() {
  const { state, dispatch } = useImportContext();
  const navigate = useNavigate();
  const { t } = useTranslation();
  const isPhone = useIsMobileViewport();

  const { importResult, accountId } = state;

  const { data: accounts } = useQuery<Account[], Error>({
    queryKey: [QueryKeys.ACCOUNTS, false],
    queryFn: () => getAccounts(),
  });

  const account = accounts?.find((a) => a.id === accountId);
  const isHoldingsMode = account?.trackingMode === "HOLDINGS";

  // Broker sync is pitched for investment accounts and creates its own, so bank,
  // credit-card and already-synced imports get no link.
  const canShowConnectAccountLink = useShowConnectAccountLink();
  const showConnectAccountLink =
    canShowConnectAccountLink &&
    !!account &&
    !account.providerAccountId &&
    account.accountType !== AccountType.CASH &&
    !isLiabilityAccountType(account.accountType);

  const handleViewResult = () => {
    if (isHoldingsMode) {
      navigate(accountId ? `/holdings?account=${accountId}` : "/holdings");
    } else {
      navigate(accountId ? `/activities?account=${accountId}` : "/activities");
    }
  };

  const handleImportAnother = () => {
    dispatch(reset());
  };

  // Handle case where there's no import result
  if (!importResult) {
    return (
      <div className="flex flex-col items-center justify-center py-12">
        <Spinner className="text-primary h-8 w-8" />
        <p className="text-muted-foreground mt-4">{t("activity:import.result.loading")}</p>
      </div>
    );
  }

  const { success, stats, errorMessage } = importResult;
  const viewResultLabel = isHoldingsMode
    ? t("activity:import.result.viewHoldings")
    : t("activity:import.result.viewActivities");
  const connectAccountLink = showConnectAccountLink && (
    <motion.p className="text-muted-foreground mt-6 text-sm" variants={itemVariants}>
      {t("activity:import.result.syncAutomatically")}{" "}
      <Link
        to={connectPagePath("import_result")}
        className="text-primary font-medium underline-offset-4 hover:underline"
      >
        {t("settings:accounts_connect_account")}
      </Link>
    </motion.p>
  );

  // Phones: the counts as stacked rows, and the actions in the sticky bar.
  if (isPhone) {
    if (!success) {
      return (
        <div className="flex flex-col gap-5">
          <ImportAlert
            variant="destructive"
            title={t("activity:import.result.failedTitle")}
            description={errorMessage ?? t("activity:import.result.failedDescription")}
          />
          <PhoneStepBar
            primaryLabel={t("activity:import.result.tryAgain")}
            onPrimary={() => dispatch(setStep("confirm"))}
          />
        </div>
      );
    }

    return (
      <motion.div
        className="flex flex-col gap-6 pt-4"
        variants={containerVariants}
        initial="hidden"
        animate="visible"
      >
        <motion.div className="flex flex-col items-center text-center" variants={itemVariants}>
          <div className="from-success/80 to-success shadow-success/25 mb-4 flex h-16 w-16 items-center justify-center rounded-full bg-gradient-to-br shadow-lg">
            <Icons.Check className="h-8 w-8 text-white" aria-hidden="true" />
          </div>
          <h2 className="text-xl font-semibold tracking-tight">
            {t("activity:import.result.completeTitle")}
          </h2>
          <p className="text-muted-foreground mt-1">
            {isHoldingsMode
              ? t("activity:import.result.holdingsSuccess")
              : t("activity:import.result.activitiesSuccess")}
          </p>
        </motion.div>

        <motion.div variants={itemVariants}>
          <PhoneSummaryGroup>
            <PhoneSummaryRow
              label={t("activity:import.result.imported")}
              value={stats.imported}
              valueClassName="text-success font-semibold"
            />
            {stats.duplicates > 0 && (
              <PhoneSummaryRow
                label={t("activity:import.result.duplicates")}
                value={stats.duplicates}
              />
            )}
            <PhoneSummaryRow label={t("activity:import.result.skipped")} value={stats.skipped} />
            <PhoneSummaryRow
              label={t("activity:import.result.total")}
              value={stats.total}
              valueClassName="text-foreground"
            />
          </PhoneSummaryGroup>
          {connectAccountLink && <div className="px-4 text-center">{connectAccountLink}</div>}
        </motion.div>

        <PhoneStepBar
          primaryLabel={viewResultLabel}
          onPrimary={handleViewResult}
          secondary={
            <Button variant="outline" className="shrink-0" onClick={handleImportAnother}>
              {t("activity:import.result.importAnother")}
            </Button>
          }
        />
      </motion.div>
    );
  }

  if (!success) {
    return (
      <motion.div
        className="space-y-6"
        variants={containerVariants}
        initial="hidden"
        animate="visible"
      >
        <ImportAlert
          variant="destructive"
          title={t("activity:import.result.failedTitle")}
          description={errorMessage ?? t("activity:import.result.failedDescription")}
        />

        <motion.div className="flex justify-center gap-3" variants={itemVariants}>
          <Button variant="outline" onClick={() => dispatch(setStep("confirm"))}>
            <Icons.ArrowLeft className="me-2 h-4 w-4 rtl:rotate-180" />
            {t("activity:import.result.tryAgain")}
          </Button>
        </motion.div>
      </motion.div>
    );
  }

  return (
    <motion.div
      className="flex flex-col items-center py-8"
      variants={containerVariants}
      initial="hidden"
      animate="visible"
    >
      {/* Success icon with animated checkmark */}
      <motion.div className="relative mb-8" variants={checkmarkVariants}>
        {/* Outer glow ring */}
        <div className="bg-success-subtle absolute inset-0 rounded-full blur-xl" />

        {/* Background circle */}
        <div className="from-success/80 to-success shadow-success/25 relative flex h-24 w-24 items-center justify-center rounded-full bg-gradient-to-br shadow-lg">
          <motion.svg
            className="h-12 w-12 text-white"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="3"
            strokeLinecap="round"
            strokeLinejoin="round"
          >
            <motion.path d="M5 13l4 4L19 7" variants={checkIconVariants} />
          </motion.svg>
        </div>
      </motion.div>

      {/* Title and description */}
      <motion.div className="mb-10 text-center" variants={itemVariants}>
        <h2 className="text-2xl font-semibold tracking-tight">
          {t("activity:import.result.completeTitle")}
        </h2>
        <p className="text-muted-foreground mt-2 max-w-sm">
          {isHoldingsMode
            ? t("activity:import.result.holdingsSuccess")
            : t("activity:import.result.activitiesSuccess")}
        </p>
      </motion.div>

      {/* Stats row */}
      <motion.div className="mb-10 flex items-center justify-center gap-12" variants={itemVariants}>
        <StatItem
          label={t("activity:import.result.imported")}
          value={stats.imported}
          variant="success"
        />

        {stats.duplicates > 0 && (
          <>
            <div className="bg-border h-12 w-px" />
            <StatItem
              label={t("activity:import.result.duplicates")}
              value={stats.duplicates}
              variant="muted"
            />
          </>
        )}

        <div className="bg-border h-12 w-px" />

        <StatItem
          label={t("activity:import.result.skipped")}
          value={stats.skipped}
          variant="muted"
        />

        <div className="bg-border h-12 w-px" />

        <StatItem label={t("activity:import.result.total")} value={stats.total} />
      </motion.div>

      {/* Action buttons */}
      <motion.div className="flex gap-3" variants={itemVariants}>
        <Button variant="outline" size="lg" onClick={handleImportAnother}>
          <Icons.Import className="me-2 h-4 w-4" />
          {t("activity:import.result.importAnother")}
        </Button>

        <Button size="lg" onClick={handleViewResult}>
          {viewResultLabel}
          <Icons.ArrowRight className="ms-2 h-4 w-4 rtl:rotate-180" />
        </Button>
      </motion.div>

      {connectAccountLink}
    </motion.div>
  );
}

export default ContextResultStep;
