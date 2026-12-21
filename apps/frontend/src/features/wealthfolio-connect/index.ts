// Wealthfolio Connect Feature
// ============================

// Provider and hook
export {
  WealthfolioConnectProvider,
  useWealthfolioConnect,
  useOptionalWealthfolioConnect,
} from "./providers/wealthfolio-connect-provider";

// Components
export { ConnectedView } from "./components/connected-view";
export { LoginForm } from "./components/login-form";
export { SubscriptionPlans } from "./components/subscription-plans";
export { ProviderButton } from "./components/provider-button";

// Plan capabilities
export { hasBrokerSync } from "./lib/plan-capabilities";

// Services
export {
  syncBrokerData,
  getSyncedAccounts,
  getInstitutions,
  listBrokerConnections,
  getSubscriptionPlans,
  getSubscriptionPlansPublic,
  getUserInfo,
} from "./services/broker-service";

export { storeSyncSession, clearSyncSession } from "./services/auth-service";

// Types
export type {
  SyncConnectionsResponse,
  SyncAccountsResponse,
  SyncActivitiesResponse,
  SyncResult,
  BrokerConnectionBrokerage,
  BrokerConnection,
  PlanId,
  BillingPeriod,
  PlanPricing,
  PlanLimits,
  SubscriptionPlan,
  PlansResponse,
  UserTeam,
  DateFormat,
  UserInfo,
} from "./types";
