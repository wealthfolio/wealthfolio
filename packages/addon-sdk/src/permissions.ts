/**
 * Permission system types and constants for Wealthfolio addons
 */

/**
 * Security risk levels for addon operations
 */
export type RiskLevel = 'low' | 'medium' | 'high';

/**
 * Function permission details with declaration and detection tracking
 */
export interface FunctionPermission {
  /** Function name */
  name: string;
  /** Whether this function was declared by the developer in manifest */
  isDeclared: boolean;
  /** Whether this function was detected by static analysis during installation */
  isDetected: boolean;
  /** ISO timestamp when this function was detected (if isDetected is true) */
  detectedAt?: string;
}

/**
 * Permission requirement for specific addon functionality
 */
export interface Permission {
  /** Permission category identifier */
  category: string;
  /** List of API functions this permission grants access to with their declaration/detection status */
  functions: FunctionPermission[];
  /** Human-readable explanation of why this permission is needed */
  purpose: string;
}

/**
 * Permission category definition
 */
export interface PermissionCategory {
  /** Unique category identifier */
  id: string;
  /** Display name for the category */
  name: string;
  /** Detailed description of what this category covers */
  description: string;
  /** List of API functions in this category */
  functions: string[];
  /** Security risk level for this category */
  riskLevel: RiskLevel;
}

/**
 * Predefined permission categories with their associated functions and risk levels
 */
export const PERMISSION_CATEGORIES: PermissionCategory[] = [
  {
    id: 'accounts',
    name: 'Account Management',
    description: 'Access to account information and settings',
    functions: ['getAll', 'create'],
    riskLevel: 'high',
  },
  {
    id: 'alternative-assets',
    name: 'Alternative Assets',
    description:
      'Read-only access to alternative assets and liabilities (property, vehicles, collectibles, precious metals, other) tracked outside investment accounts',
    functions: ['getAll'],
    riskLevel: 'high',
  },
  {
    id: 'allocation-targets',
    name: 'Allocation Targets',
    description:
      'Read-only access to your allocation targets and how your holdings compare to them',
    functions: ['getAll', 'getDrift'],
    riskLevel: 'high',
  },
  {
    id: 'portfolio',
    name: 'Portfolio Data',
    description: 'Access to holdings, portfolio performance, and account valuations',
    functions: [
      'getHoldings',
      'getHolding',
      'update',
      'recalculate',
      'getIncomeSummary',
      'getHistoricalValuations',
      'getLatestValuations',
    ],
    riskLevel: 'high',
  },
  {
    id: 'activities',
    name: 'Transaction History',
    description: 'Access to transaction records and activity management',
    functions: [
      'getAll',
      'search',
      'searchCashActivities',
      'assignCategory',
      'unassignCategory',
      'setEvent',
      'create',
      'update',
      'saveMany',
      'import',
      'checkImport',
      'getImportMapping',
      'saveImportMapping',
      'getTransferPair',
      'findTransferMatchCandidates',
      'saveTransferPair',
      'linkTransfer',
      'unlinkTransfer',
    ],
    riskLevel: 'high',
  },
  {
    id: 'market-data',
    name: 'Market Data',
    description: 'Access to market prices, quotes, and financial data',
    functions: ['searchTicker', 'syncHistory', 'sync', 'getProviders', 'fetchDividends'],
    riskLevel: 'low',
  },
  {
    id: 'assets',
    name: 'Asset Management',
    description: 'Access to asset profiles and data sources',
    functions: ['getProfile', 'updateProfile', 'updateQuoteMode'],
    riskLevel: 'medium',
  },
  {
    id: 'quotes',
    name: 'Quote Management',
    description: 'Access to price quotes and historical data',
    functions: ['update', 'getHistory'],
    riskLevel: 'low',
  },
  {
    id: 'performance',
    name: 'Performance Analytics',
    description: 'Access to performance calculations and metrics',
    functions: ['calculateHistory', 'calculateSummary', 'calculateAccountsSimple'],
    riskLevel: 'medium',
  },
  {
    id: 'currency',
    name: 'Exchange Rates',
    description: 'Access to currency exchange rates and conversion data',
    functions: ['getAll', 'update', 'add', 'getRatesForDates'],
    riskLevel: 'low',
  },
  {
    id: 'spending',
    name: 'Spending',
    description:
      'View aggregate spending reports and categories, and manage categorization rules that auto-tag transactions',
    functions: [
      'isEnabled',
      'getCategories',
      'getContext',
      'getBudget',
      'getEvents',
      'getEventTypes',
      'getReport',
      'getRules',
      'saveRule',
      'deleteRule',
      'rerunRules',
    ],
    riskLevel: 'medium',
  },
  {
    id: 'budgets',
    name: 'Budget Management',
    description:
      'View and change your monthly spending budgets: groups, default targets and monthly overrides',
    functions: [
      'upsertBudgetTarget',
      'getGroups',
      'getTargets',
      'setTargets',
      'deleteTargets',
    ],
    riskLevel: 'high',
  },
  {
    id: 'financial-planning',
    name: 'Financial Planning',
    description: 'Access to financial goals and allocations',
    functions: [
      'getAll',
      'create',
      'update',
      'getFunding',
      'saveFunding',
      'updateAllocations',
      'getAllocations',
    ],
    riskLevel: 'medium',
  },
  {
    id: 'contribution-limits',
    name: 'Contribution Limits',
    description: 'Access to contribution limits and deposit calculations',
    functions: ['getAll', 'create', 'update', 'calculateDeposits'],
    riskLevel: 'medium',
  },
  {
    id: 'settings',
    name: 'Application Settings',
    description: 'Access to application settings and configuration',
    functions: ['get', 'update', 'backupDatabase'],
    riskLevel: 'medium',
  },
  {
    id: 'files',
    name: 'File Operations',
    description: 'Access to file dialogs and file system operations',
    functions: ['openCsvDialog', 'openSaveDialog'],
    riskLevel: 'medium',
  },
  {
    id: 'secrets',
    name: 'Secrets Management',
    description: 'Access to secure storage for addon secrets',
    functions: ['set', 'get', 'use', 'delete'],
    riskLevel: 'high',
  },
  {
    id: 'snapshots',
    name: 'Snapshot Management',
    description: 'Access to holdings snapshots for accounts with holdings tracking mode',
    functions: [
      'getAll',
      'getByDate',
      'save',
      'checkImport',
      'importSnapshots',
      'delete',
    ],
    riskLevel: 'high',
  },
  {
    id: 'events',
    name: 'Event Listeners',
    description: 'Access to application events and notifications',
    functions: [
      'onDropHover',
      'onDrop',
      'onDropCancelled',
      'onUpdateStart',
      'onUpdateComplete',
      'onUpdateError',
      'onSyncStart',
      'onSyncComplete',
    ],
    riskLevel: 'low',
  },
  {
    id: 'network',
    name: 'Network Access',
    description:
      'Access to declared external HTTPS hosts through the host network broker',
    functions: ['request'],
    riskLevel: 'high',
  },
  {
    id: 'external-links',
    name: 'External Links',
    description:
      'Open pages in your browser and receive the result of a sign-in started there, only on approved network hosts',
    functions: ['openExternal', 'startRedirectFlow'],
    riskLevel: 'high',
  },
];

/**
 * Baseline capabilities that every addon may use without declaring a permission
 * or obtaining user consent. These are treated as an ignore-filter: legacy manifests
 * that still declare them keep parsing, but they are never surfaced in consent UI,
 * never guarded at runtime, and never count as a permission escalation on update.
 */
export const BASELINE_PERMISSION_CATEGORIES = [
  'ui',
  'query',
  'toast',
  'logger',
  'storage',
] as const;

/**
 * Check whether a permission category is an implicit baseline capability.
 */
export function isBaselineCategory(id: string): boolean {
  return (BASELINE_PERMISSION_CATEGORIES as readonly string[]).includes(id);
}

/**
 * Helper functions for permission management
 */

/**
 * Create a FunctionPermission object
 */
export function createFunctionPermission(
  name: string,
  isDeclared = false,
  isDetected = false,
  detectedAt?: string,
): FunctionPermission {
  return {
    name,
    isDeclared,
    isDetected,
    detectedAt: isDetected ? detectedAt || new Date().toISOString() : undefined,
  };
}

/**
 * Get permission category by ID
 */
export function getPermissionCategory(id: string): PermissionCategory | undefined {
  return PERMISSION_CATEGORIES.find((category) => category.id === id);
}

/**
 * Get permission categories by risk level
 */
export function getPermissionCategoriesByRisk(
  riskLevel: RiskLevel,
): PermissionCategory[] {
  return PERMISSION_CATEGORIES.filter((category) => category.riskLevel === riskLevel);
}

/**
 * Get the risk level for a specific function
 */
export function getFunctionRiskLevel(functionName: string): RiskLevel | undefined {
  const category = PERMISSION_CATEGORIES.find((cat) =>
    cat.functions.includes(functionName),
  );
  return category?.riskLevel;
}

/**
 * Check if a function requires a specific permission category
 */
export function isPermissionRequired(functionName: string, categoryId: string): boolean {
  const category = getPermissionCategory(categoryId);
  return category ? category.functions.includes(functionName) : false;
}

/**
 * Get all declared functions from a permission
 */
export function getDeclaredFunctions(permission: Permission): string[] {
  return permission.functions.filter((func) => func.isDeclared).map((func) => func.name);
}

/**
 * Get all detected functions from a permission
 */
export function getDetectedFunctions(permission: Permission): string[] {
  return permission.functions.filter((func) => func.isDetected).map((func) => func.name);
}

/**
 * Get functions that were detected but not declared (potential security concern)
 */
export function getUndeclaredDetectedFunctions(permission: Permission): string[] {
  return permission.functions
    .filter((func) => func.isDetected && !func.isDeclared)
    .map((func) => func.name);
}

/**
 * Check if a permission has any undeclared detected functions
 */
export function hasUndeclaredDetectedFunctions(permission: Permission): boolean {
  return permission.functions.some((func) => func.isDetected && !func.isDeclared);
}

/**
 * Add a detected function to a permission
 */
export function addDetectedFunction(
  permission: Permission,
  functionName: string,
  detectedAt?: string,
): Permission {
  const existingFunc = permission.functions.find((f) => f.name === functionName);

  if (existingFunc) {
    // Update existing function to mark as detected
    existingFunc.isDetected = true;
    existingFunc.detectedAt = detectedAt || new Date().toISOString();
  } else {
    // Add new detected function
    permission.functions.push(
      createFunctionPermission(functionName, false, true, detectedAt),
    );
  }

  return permission;
}

/**
 * Mark a function as declared in a permission
 */
export function markFunctionAsDeclared(
  permission: Permission,
  functionName: string,
): Permission {
  const existingFunc = permission.functions.find((f) => f.name === functionName);

  if (existingFunc) {
    existingFunc.isDeclared = true;
  } else {
    // Add new declared function
    permission.functions.push(createFunctionPermission(functionName, true, false));
  }

  return permission;
}
