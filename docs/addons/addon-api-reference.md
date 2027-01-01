# API Reference

Complete reference for Wealthfolio addon APIs. Data APIs require an appropriate
permission entry in `manifest.json`. The baseline capabilities — `query`,
`storage`, `toast`, `logger`, `navigation.navigate`, UI integration, and
packaged assets — are available to every addon and need no declaration.
`navigation.openExternal` and `navigation.startRedirectFlow` require the
`external-links` permission.

## Context Overview

The `AddonContext` is provided to your addon's `enable` function:

```typescript
export interface AddonContext {
  api: HostAPI;
  sidebar: SidebarManager;
  router: RouterManager;
  ui: { root: HTMLElement };
  assets: AddonAssets;
  onDisable(callback: () => void): void;
}
```

Basic usage:

```typescript
export default async function enable(ctx: AddonContext) {
  const accounts = await ctx.api.accounts.getAll();
  const logoUrl = await ctx.assets.getUrl("assets/logo.png");
  ctx.api.logger.info(`Loaded ${accounts.length} accounts and ${logoUrl}`);
}
```

`ctx.assets` refers to files private to the addon package. The similarly named
`ctx.api.assets` API manages financial instrument records.

## Import Events

#### `onDropHover(callback: EventCallback): Promise<UnlistenFn>`

Fires when files are hovered over for import.

```typescript
const unlistenHover = await ctx.api.events.import.onDropHover(() => {
  showDropZone();
});
```

#### `onDrop(callback: EventCallback): Promise<UnlistenFn>`

Fires when files are dropped for import.

```typescript
const unlistenImport = await ctx.api.events.import.onDrop((event) => {
  console.log("File dropped:", event.payload);
  // Trigger import workflow
  handleFileImport(event.payload.files);
});
```

#### `onDropCancelled(callback: EventCallback): Promise<UnlistenFn>`

Fires when file drop is cancelled.

```typescript
const unlistenCancel = await ctx.api.events.import.onDropCancelled(() => {
  console.log("File drop cancelled");
  hideDropZone();
});
```

---

## Packaged Assets API

Access static files indexed from `assets/**` and `dist/assets/**`. No manifest
field or permission is required. Addons using this v3.7 API must set
`minWealthfolioVersion` to `3.7.0` or newer.

### Methods

#### `list(): readonly AddonAsset[]`

Returns public metadata (`path`, `mimeType`, and `size`). Host paths and opaque
asset identifiers are never exposed.

#### `has(path: string): boolean`

Checks a logical package path. Invalid and traversing paths return `false`.

#### `getBlob(path: string): Promise<Blob>`

Loads and verifies asset bytes lazily. Concurrent requests for the same asset
share a load; a failed load can be retried.

#### `getUrl(path: string): Promise<string>`

Returns a cached, sandbox-local Blob URL. The URL is revoked automatically when
the addon reloads or stops and must not be persisted.

```typescript
const [logoUrl, wasm] = await Promise.all([
  ctx.assets.getUrl("assets/logo.png"),
  ctx.assets.getBlob("dist/assets/module.wasm"),
]);

await WebAssembly.instantiate(await wasm.arrayBuffer());
```

Local CSS `url(...)` references are rewritten automatically relative to the CSS
file. `data:` and `blob:` URLs are preserved. Remote CSS URLs and `@import` are
rejected; JavaScript/JSX asset strings are not rewritten, so use `getUrl()`. See
the [v3.6 to v3.7 migration guide](./addon-migration-guide-v3.6-to-v3.7.md) for
package limits and compatibility details.

Blob URLs may be used by images, fonts, media elements, and WebAssembly. Worker
and service-worker entry points, popups, direct network access, and remote CSS
imports are intentionally unavailable inside the addon sandbox.

---

## Navigation API

Navigate programmatically within the Wealthfolio application, open an external
page in the user's browser, or sign the user in at a provider and receive the
result.

### Methods

#### `navigate(route: string): Promise<void>`

Navigate to a specific route in the application.

```typescript
// Navigate to a specific account
await ctx.api.navigation.navigate("/accounts/account-123");

// Navigate to portfolio overview
await ctx.api.navigation.navigate("/portfolio");

// Navigate to activities page
await ctx.api.navigation.navigate("/activities");

// Navigate to settings
await ctx.api.navigation.navigate("/settings");
```

> **Info** **Navigation Routes**: The navigation API uses the same route
> structure as the main application. Common routes include `/accounts`,
> `/portfolio`, `/activities`, `/goals`, and `/settings`.

#### `openExternal(url: string): Promise<void>`

Open an HTTPS page in the user's default browser, such as a provider sign-in
page or your documentation. The sandbox blocks `window.open` and
`target="_blank"` links, so use this method instead.

It requires the `external-links` permission, and the host checks the URL before
opening it:

- it must be an absolute `https:` URL without credentials, of at most 4096
  characters;
- its host must be one of the addon's `network` hosts the user approved, exact
  hosts only; wildcard entries such as `*.example.com` are ignored, unlike for
  `ctx.api.network.request()`;
- local hosts (`localhost`, `*.local`, `*.localhost`) and IP addresses are
  refused.

A host you list for links is also reachable through `ctx.api.network.request()`
if your addon declares the `network` permission, so the user approves both uses
at once.

Opening a page on a host can send data to it in the URL, just as a network
request can, which is why only approved hosts are accepted. Wildcards are
ignored because an opened page runs in the browser: on a domain where anyone can
publish a page, such as `*.github.io`, it could forward its URL anywhere.
Redirects that the opened page performs afterwards happen in the browser and are
not checked.

Each call then asks the user to confirm in a Wealthfolio dialog that shows your
addon's name and the host, with its port when it is not 443, never the full URL.
The page opens only from the user's click on Open, which on the web build is
also the user gesture the browser's popup blocker expects. Only one request can
wait for confirmation at a time: a second call made while the dialog is open is
refused. Calls made while Wealthfolio cannot show the dialog, such as while the
user is on the profile screens, are refused rather than queued.

Call it once your addon has loaded, typically from a click handler in your UI.
Calls made while the addon is still loading, such as from `enable()`, or once it
is stopping are refused, so an addon cannot open a page on its own at launch.

```json
{
  "permissions": [
    {
      "category": "external-links",
      "functions": ["openExternal"],
      "purpose": "Open the provider sign-in page"
    }
  ],
  "network": {
    "allowedHosts": ["api.example.com", "auth.example.com"]
  }
}
```

```typescript
await ctx.api.navigation.openExternal(
  "https://auth.example.com/start?state=abc",
);
```

The promise rejects when the permission is missing, the URL is refused, the
addon is loading or stopping, the dialog cannot be shown, the user declines, or
another request is already waiting. Older hosts without this method reject the
call as an unknown method.

A resolved promise does not prove the page opened. On desktop, it means
Wealthfolio handed the URL to the system launcher. On the web build, it only
means the browser was asked to open a new tab: a popup blocker or browser
setting can still stop it, and the host cannot tell. Keep a fallback such as
showing the link with a copy button, and leave it available after the call
resolves.

#### `getRedirectUri(): Promise<string>`

Returns the address a sign-in provider must send the user back to for
`startRedirectFlow`, with your manifest `id`. It needs no permission.

- Desktop app: `wealthfolio://addon/<addon-id>/callback`.
- Web build: `<instance-origin>/addon-callback/<addon-id>`, on the origin the
  user opened Wealthfolio from, such as
  `https://wealthfolio.example.com/addon-callback/<addon-id>`. An instance
  served over plain HTTP gives an `http://` address. Each instance has its own
  address.

#### `startRedirectFlow(options: { url: string; state: string }): Promise<RedirectFlowResult>`

Open a provider sign-in page and wait for the provider's redirect back to your
addon, so the user no longer copies the return address by hand. This works in
the desktop app and on the web build. The mobile app refuses the call with
"Sign-in redirects are not available in the mobile app".

It requires `startRedirectFlow` in the `external-links` permission. Declaring
`openExternal` alone does not allow it.

- `url` goes through the same checks as `openExternal`: absolute `https:` URL,
  exact approved `network` host, no credentials, no local host or IP address.
- `state` is the OAuth `state` you send to the provider: 16 to 512 characters
  among `A-Z a-z 0-9 . _ ~ -`. Generate a new random value for each call, for
  example with `crypto.randomUUID()`.

The user confirms in the same dialog as `openExternal`, which also says that the
result comes back to your addon. Before the page opens, Wealthfolio remembers
your addon, the profile session that started the flow and the expected `state`.
On the web build, the instance registers the flow while the dialog is shown, and
its confirm button becomes available once that is done. The provider, or a relay
page you host, must then open `getRedirectUri()` with the `state` and either
`code` or `error` in the query string:

```text
<redirect-uri>?code=…&state=…
<redirect-uri>?error=access_denied&error_description=…&state=…
```

Wealthfolio delivers the callback to your addon only if its route is exactly the
one `getRedirectUri()` returns, with a query string, the query string or address
is at most 4096 characters long, no delivered parameter is repeated, and its
`state` matches. Each flow is delivered once. A callback that does not match is
dropped silently, and the flow keeps waiting. Callback addresses and codes are
never logged, never shown in errors, and never broadcast to other addons.

**Desktop app.** Many providers accept only HTTPS redirect addresses. Register a
page you host as the provider's redirect, and have it forward its query string
unchanged to the `wealthfolio://` address, without a fragment.

**Web build.** The provider sends the user back to the instance in a new browser
tab. That page removes the query string from the address bar, hands the callback
to the tab where your addon waits, and tells the user to go back to it.
Wealthfolio checks that the callback comes from the same signed-in browser, that
the profile session is still the one that started the flow, and that the `state`
matches. The provider must answer in the query string: a `form_post` response is
not supported. The address must be reachable from the user's browser, and each
user must register their own instance's address with the provider, or with your
relay page if it forwards there. A provider that requires HTTPS cannot redirect
to an instance served over plain HTTP.

The promise resolves with the parsed callback:

```typescript
interface RedirectFlowResult {
  code?: string; // authorization code, when the sign-in succeeded
  state: string; // the state of the flow
  error?: string; // error code, when the provider reports a failure
  errorDescription?: string; // `error_description`
}
```

Check `error` before using `code`. Other query parameters are not delivered.

An addon cannot keep a client secret: anyone can read its code. If your provider
treats it as an OAuth public client, use PKCE with the `S256` method: send a
`code_challenge` with the sign-in request and the matching `code_verifier` when
you exchange the code. This happens between your addon and the provider, and
Wealthfolio takes no part in it.

Only one flow waits per addon. A new call replaces the previous one once the
user confirms it: the previous promise rejects, and its callback is no longer
accepted. On the web build, the instance holds one flow per addon for each
signed-in browser: the previous flow already stops waiting when the new call
shows its dialog, even if the user then declines, and a flow your addon starts
in another tab of the same browser replaces it too. A flow also ends, and its
promise rejects, when no callback arrives within 10 minutes, when your addon
stops or reloads, and when the profile locks, signs out or the user opens the
profile screens. A callback that arrives after a protected profile expired from
inactivity also ends the flow instead of reaching your addon, even if the window
stayed open. As for `openExternal`, calls made while your addon is loading or
stopping are refused.

```json
{
  "permissions": [
    {
      "category": "external-links",
      "functions": ["startRedirectFlow"],
      "purpose": "Sign in at your bank"
    }
  ],
  "network": {
    "allowedHosts": ["api.example.com", "auth.example.com"]
  }
}
```

```typescript
const state = crypto.randomUUID();
const redirectUri = await ctx.api.navigation.getRedirectUri();
// Ask the provider for its sign-in page with your relay page as redirect,
// passing `state` and, for a public client, a PKCE S256 challenge. Then open it:
const result = await ctx.api.navigation.startRedirectFlow({
  url: signInUrl,
  state,
});
if (result.error) {
  throw new Error(result.errorDescription ?? result.error);
}
if (!result.code) {
  throw new Error("The provider returned no authorization code");
}
await exchangeCode(result.code);
```

Keep a fallback such as pasting the return address by hand: the promise rejects
when the permission is missing, the URL or state is refused, the user declines,
the dialog cannot be shown, or the flow ends as described above. Older hosts
without this method reject the call as an unknown method.

##### Moving a web addon to `startRedirectFlow`

Some addons already receive the provider on their own route of a web instance,
such as `https://<your-instance>/addons/<addon-id>?code=…&state=…`, and read the
query string from their route location. That keeps working unchanged.

On the web build, call `startRedirectFlow` only when the address registered with
the provider, or the one your relay page forwards to, is `getRedirectUri()`.
Otherwise the provider still sends the user to your own route in the new tab,
which finishes the sign-in there, while the tab that called `startRedirectFlow`
waits 10 minutes for a callback that never comes. Until the user registers the
new address, keep your own route and its copy-and-paste fallback.

---

## Query API

Access the QueryClient scoped to this addon and coordinate invalidation with the
host.

### Methods

#### `getClient(): unknown`

Gets the sandbox's addon-local QueryClient as an opaque bridge value. Cast it to
the exported `QueryClient` type before using TanStack Query methods or passing
it to `QueryClientProvider`. It is reused across this addon's routes, but its
cache is not shared with the host or other addons. Calls to the client's
`invalidateQueries()` and `refetchQueries()` are mirrored to the host.

```typescript
import type { QueryClient } from "@wealthfolio/addon-sdk";

const queryClient = ctx.api.query.getClient() as QueryClient;

// Use standard React Query methods
const accounts = await queryClient.fetchQuery({
  queryKey: ["accounts"],
  queryFn: () => ctx.api.accounts.getAll(),
});
```

#### `invalidateQueries(queryKey: string | string[]): void`

Invalidates queries to trigger refetch.

```typescript
// Invalidate specific query
ctx.api.query.invalidateQueries(["accounts"]);

// Invalidate multiple related queries
ctx.api.query.invalidateQueries(["portfolio", "holdings"]);

// Invalidate all account-related queries
ctx.api.query.invalidateQueries(["accounts"]);
```

#### `refetchQueries(queryKey: string | string[]): void`

Triggers immediate refetch of queries.

```typescript
// Refetch portfolio data
ctx.api.query.refetchQueries(["portfolio"]);

// Refetch multiple queries
ctx.api.query.refetchQueries(["accounts", "holdings"]);
```

### Integration with Events

Combine Query API with event listeners for reactive data updates:

```typescript
export default function enable(ctx: AddonContext) {
  // Invalidate relevant queries when portfolio updates
  const unlistenPortfolio = await ctx.api.events.portfolio.onUpdateComplete(
    () => {
      ctx.api.query.invalidateQueries(["portfolio", "holdings", "performance"]);
    },
  );

  // Invalidate market data queries when sync completes
  const unlistenMarket = await ctx.api.events.market.onSyncComplete(() => {
    ctx.api.query.invalidateQueries(["quotes", "assets"]);
  });

  ctx.onDisable(() => {
    unlistenPortfolio();
    unlistenMarket();
  });
}
```

---

## UI Integration APIs

### Declarative Navigation (preferred)

Static navigation belongs in `manifest.json`, not in code. The host reads it
into a registry and renders your sidebar entry **without booting the addon**,
which is what enables lazy activation. Two primitives:

```jsonc
"contributes": {
  "routes": [{ "id": "my-addon" }],
  "links": {
    "sidebar": [
      { "id": "my-addon", "route": "my-addon", "label": "My Addon", "icon": "wallet", "order": 100 }
    ]
  }
}
```

- A **route** is a durable addon page — host-renderable before the addon boots,
  and the surface that triggers lazy activation. A route with no link is a legal
  deep-link-only page.
- The host owns its URL namespace: a route with no `path` mounts at
  `/addons/<manifest.id>`. An optional `path` is a relative suffix such as
  `reports/:year`; absolute paths, traversal, queries, and fragments are
  rejected.
- A **link** places a route into a host slot and references a declared route by
  `id`. Only `"sidebar"` is consumed today; unknown slot names are reserved for
  future surfaces.
- **Contract:** the runtime `router.add({ id })` MUST equal the declared
  `contributes.routes[].id`. A mismatch renders a blank "route is not available"
  page.

### Sidebar API

Runtime sidebar registration still exists for **genuinely dynamic** items;
static nav should be declared in the manifest instead.

#### `addItem(config: SidebarItemConfig): SidebarItemHandle`

```typescript
const sidebarItem = ctx.sidebar.addItem({
  id: "my-addon",
  label: "My Addon",
  route: "/addons/my-addon",
  icon: "puzzle-piece", // Optional host icon name; see the migration guide for the full list
  order: 100, // Lower numbers appear first
});

// Remove when addon is disabled
ctx.onDisable(() => {
  sidebarItem.remove();
});
```

### Router API

Register the component that renders your addon's page. The host owns a single
React root and mounts the component itself.

#### `add(route: RouteConfig): void`

```typescript
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";

// The host mounts the route component with no ctx, so capture it at enable time.
let addonCtx: AddonContext | undefined;

const MyAddonRoute = () => (
  <QueryClientProvider client={addonCtx!.api.query.getClient() as QueryClient}>
    <MyAddonComponent ctx={addonCtx!} />
  </QueryClientProvider>
);

const enable: AddonEnableFunction = (ctx) => {
  addonCtx = ctx;

  // `id` MUST match the declared `contributes.routes[].id`.
  ctx.router.add({
    id: "my-addon",
    path: "/addons/my-addon",
    component: MyAddonRoute,
  });

  ctx.onDisable(() => {
    addonCtx = undefined;
  });
};
```

- **Do not call `createRoot` yourself.** The host owns the root; a per-route
  `createRoot` orphans the React tree so re-renders never reach the DOM (the
  "buttons do nothing" bug). Provide **exactly one** of `component` or `render`;
  if both are set, `component` wins.
- The component receives a `{ location }` prop (`AddonRouteLocation` with
  `pathname/search/hash/params`). The sandbox has **no** react-router provider,
  so do not call `useLocation()` / `useParams()` — read `location` from props.
- `render` still exists as a legacy/imperative escape hatch (it receives
  `{ root, location }` and you mount into `root` yourself), but `component` is
  preferred.

---

## Accounts API

Read and create accounts. These methods require the corresponding functions in
the `accounts` permission.

### Methods

#### `getAll(includeArchived?: boolean): Promise<Account[]>`

Gets the accounts of the open profile. Archived accounts are left out unless
`includeArchived` is `true`; they then come back with `isArchived: true`. An
account missing from that full list no longer exists in the open profile.

```typescript
const accounts = await ctx.api.accounts.getAll(true);
const linked = accounts.find((account) => account.id === "account-123");

if (!linked) {
  // The account was deleted.
} else if (linked.isArchived) {
  // The account is archived.
}
```

`activities.getAll(accountId)` resolves to an empty list for an archived
account, so an empty list does not mean the account has no activities.

#### `create(account: unknown): Promise<Account>`

Creates an account and returns it. `name`, `accountType`, `currency`,
`isDefault` and `isActive` are required.

```typescript
const account = await ctx.api.accounts.create({
  name: "Savings",
  accountType: "CASH",
  currency: "EUR",
  isDefault: false,
  isActive: true,
  trackingMode: "TRANSACTIONS",
});
```

---

## Activities API

Create, update, search, and import activities. These methods require the
corresponding functions in the `activities` permission.

### Methods

#### `getAll(accountId?: string): Promise<ActivityDetails[]>`

Gets all activities, optionally filtered to one account.

```typescript
const activities = await ctx.api.activities.getAll("account-123");
```

#### `search(page: number, pageSize: number, filters: ActivitySearchFilters, searchKeyword: string, sort?: ActivitySort): Promise<ActivitySearchResponse>`

Searches activities with pagination, filters, and one optional sort.

- `page`: Zero-based page index. Use `0` for the first page.
- `filters`: Use `accountIds`, `activityTypes`, `instrumentTypes`, or
  `activityIds` with a string or array. Empty values are ignored. Use `dateFrom`
  and `dateTo` in `YYYY-MM-DD` format, and `needsReview` to filter by review
  status.
- `searchKeyword`: Free-form keyword search; pass an empty string when unused.
- `sort`: Defaults to `{ id: "date", desc: true }` when omitted.

```typescript
const { data, meta } = await ctx.api.activities.search(
  0,
  50,
  {
    accountIds: "account-1",
    activityTypes: ["BUY", "DIVIDEND"],
    symbol: "AAPL",
    dateFrom: "2026-01-01",
    dateTo: "2026-01-31",
  },
  "",
  { id: "date", desc: true },
);

console.log(meta.totalRowCount);
```

#### `create(activity: ActivityCreate): Promise<Activity>`

Creates an activity. Wealthfolio 3.8 adds the optional `status` and
`needsReview` fields to `ActivityCreate`.

```typescript
const activity = await ctx.api.activities.create({
  accountId: "account-123",
  activityType: "BUY",
  activityDate: "2026-09-04",
  asset: { symbol: "AAPL" },
  quantity: 100,
  unitPrice: 150.5,
  currency: "USD",
  status: "POSTED",
  needsReview: false,
});
```

#### `update(activity: ActivityUpdate): Promise<Activity>`

Updates an activity. Wealthfolio 3.8 adds the optional `status` and
`needsReview` fields. Omit `asset` to preserve the current asset association;
pass `asset: {}` to clear it.

Omit `comment` to preserve the stored note, pass `comment: null` to clear it, or
pass a string to replace it (including an empty string). The legacy `notes`
alias has the same behavior. These patch semantics also apply to updates in
`saveMany`. To correct a bank's statement text, send `description` with the
required activity fields and omit `comment`. An omitted description is
preserved. Passing `null` or a blank description clears it.

Wealthfolio 3.13.1 clears the note when an update omits `comment`. Add-ons that
rely on preservation should set `minWealthfolioVersion` to 3.14.0, the first
release with the fix.

```typescript
const updated = await ctx.api.activities.update({
  ...editableActivity, // ActivityUpdate
  quantity: 150,
  unitPrice: 145.75,
  needsReview: false,
});
```

Addons using the review fields or asset patch semantics must set
`minWealthfolioVersion` to `3.8.0` or newer.

#### `saveMany(request: ActivityBulkMutationRequest): Promise<ActivityBulkMutationResult>`

Creates, updates, and deletes activities in one request. Update payloads expose
only the public SDK fields, including the legacy `notes` alias for `comment`.
Native controls such as `unlinkTransferPairId` are not forwarded by `update` or
`saveMany`. Use `activities.unlinkTransfer` with its explicit function grant.

```typescript
const result = await ctx.api.activities.saveMany({
  creates: [
    {
      accountId: "account-123",
      activityType: "DIVIDEND",
      activityDate: "2026-09-04",
      amount: 25,
      currency: "USD",
    },
  ],
  updates: [],
  deleteIds: [],
});
```

#### `import(activities: ActivityImport[]): Promise<ImportActivitiesResult>`

Imports validated activities with duplicate detection and returns the import
run, imported activities, and summary.

```typescript
const result = await ctx.api.activities.import(checkedActivities);
```

Use `isExternal` to identify whether a transfer or credit crosses the tracked
Wealthfolio portfolio boundary. For example, an internal transfer can be
imported explicitly as:

```typescript
const internalTransfer: ActivityImport = {
  accountId: "account-123",
  activityType: "TRANSFER_IN",
  date: "2026-09-04",
  currency: "USD",
  amount: 100,
  symbol: "",
  isExternal: false,
  isValid: true,
  isDraft: false,
};
```

`false` means the activity stays within the tracked portfolio boundary; `true`
means it crosses that boundary. Do not set `false` for every transfer: when
omitted, `TRANSFER_IN` and `TRANSFER_OUT` default to internal at the portfolio
boundary. For `CREDIT`, omission keeps the subtype default (`BONUS` is external;
other credit subtypes are internal).

An in-kind conversion (a fund switch carried at cost, such as a Spanish
_traspaso_) is two `ADJUSTMENT` rows that share a `sourceGroupId`: the units
that leave (`CONVERSION_OUT`) and the units that arrive (`CONVERSION_IN`), in
one account on one day, without price, amount or fee. Import both rows together;
a conversion row without its other row fails the import. Other rows ignore
`sourceGroupId`.

```typescript
const conversion: ActivityImport[] = [
  {
    accountId: "account-123",
    activityType: "ADJUSTMENT",
    subtype: "CONVERSION_OUT",
    date: "2026-09-04",
    symbol: "FUNDA",
    quantity: 25,
    currency: "EUR",
    sourceGroupId: "switch-2026-09-04",
    isValid: true,
    isDraft: false,
  },
  {
    accountId: "account-123",
    activityType: "ADJUSTMENT",
    subtype: "CONVERSION_IN",
    date: "2026-09-04",
    symbol: "FUNDB",
    quantity: 40,
    currency: "EUR",
    sourceGroupId: "switch-2026-09-04",
    isValid: true,
    isDraft: false,
  },
];
```

Use `charges` to keep the fee and tax lines a statement lists. Each line is a
`fee` or `tax` with a free-text label and an amount in the row's currency. The
fee lines must add up to `fee` and the tax lines to `tax`, or the row is
rejected (`checkImport` reports it under `errors.charges`). Lines in a minor
unit such as GBp are converted to the major unit with the totals. The lines are
stored in the activity's `metadata.charges` and only describe the totals: every
calculation keeps using `fee` and `tax`. Editing a total later without sending
new lines drops them.

```typescript
const buy: ActivityImport = {
  accountId: "account-123",
  activityType: "BUY",
  date: "2026-09-04",
  symbol: "AZN.L",
  quantity: 10,
  unitPrice: 140.82,
  currency: "GBP",
  fee: 9.99,
  tax: 7.04,
  charges: [
    { category: "fee", label: "Commission", amount: 8 },
    { category: "fee", label: "Exchange fee", amount: 1.99 },
    { category: "tax", label: "Stamp duty", amount: 7.04 },
  ],
  isValid: true,
  isDraft: false,
};
```

Use `sourceRecordId` to give each row the ID your source has for its
transaction, such as a statement's reference. A row with an ID is a duplicate of
the activity your add-on imported with the same ID into the same account,
whatever its values or comment, and is skipped like other duplicates
(`checkImport` sets `duplicateOfId`). Without IDs, two transactions with the
same values and comment in one account are duplicates of each other; with
different IDs, both import. Keep each ID the same in every import and different
for every separate transaction. A row with an ID also matches an activity it
would match without one that was imported before you sent IDs, so sending IDs
doesn't import earlier rows again.

Use `metadata` for details to keep with the activity. Your add-on's rows are
stored with `sourceRecordId` `addon:<your add-on id>:<ID>` and the metadata
under `metadata.addons[<your add-on id>]`. Matching by ID is scoped to your
add-on; the values fallback can match any older import without an ID in the
account, including CSV or another add-on's imports. Your metadata can't change
the metadata keys Wealthfolio reads. `checkImport` and `import` return these
fields without the host namespace. IDs are trimmed; blank IDs and null or
omitted fields are omitted.

```typescript
const row: ActivityImport = {
  accountId: "account-123",
  activityType: "BUY",
  date: "2026-09-04",
  symbol: "AAPL",
  quantity: 10,
  unitPrice: 180,
  currency: "USD",
  sourceRecordId: "statement-2026-09/txn-0042",
  metadata: { statementLine: 42 },
  isValid: true,
  isDraft: false,
};
```

#### `checkImport(activities: ActivityImport[]): Promise<ActivityImport[]>`

Validates and normalizes activities without importing them.

```typescript
const validated = await ctx.api.activities.checkImport(activities);
```

#### `getImportMapping(accountId: string, contextKind?: string): Promise<ImportMappingData>`

Gets import mapping configuration for an account. `contextKind` defaults to
`"ACTIVITY"`.

```typescript
const mapping = await ctx.api.activities.getImportMapping("account-123");
```

#### `saveImportMapping(mapping: ImportMappingData): Promise<ImportMappingData>`

Saves import mapping configuration.

```typescript
const savedMapping = await ctx.api.activities.saveImportMapping(mapping);
```

#### `getTransferPair(activityId: string): Promise<InternalTransferPairResponse | null>`

Get the linked transfer pair for a given activity. Returns `null` when the
activity has no pair; rejects only on failure, such as an unknown activity id.
For a conversion row it returns the conversion: `transferOut` is the
`CONVERSION_OUT` row and `transferIn` the `CONVERSION_IN` row.

```typescript
const pair = await ctx.api.activities.getTransferPair("activity-123");

if (pair) {
  const { transferOut, transferIn } = pair;
}
```

#### `findTransferMatchCandidates(request: TransferMatchCandidateRequest): Promise<TransferMatchCandidate[]>`

Find candidate activities that could be the opposite leg of a transfer.

```typescript
const candidates = await ctx.api.activities.findTransferMatchCandidates({
  activityId: "activity-123",
  windowDays: 7,
});
```

#### `saveTransferPair(request: InternalTransferPairRequest): Promise<InternalTransferPairResponse>`

Create or update an internal transfer pair, linking two activities via a shared
source group.

Omit both leg ids to create a pair:

```typescript
const pair = await ctx.api.activities.saveTransferPair({
  fromAccountId: "account-123",
  toAccountId: "account-456",
  activityDate: "2026-01-01",
  sourceAmount: 500,
  destinationAmount: 500,
  sourceCurrency: "USD",
  destinationCurrency: "USD",
});
```

Pass both to update an existing one:

```typescript
const updated = await ctx.api.activities.saveTransferPair({
  transferOutId: pair.transferOut.id,
  transferInId: pair.transferIn.id,
  fromAccountId: "account-123",
  toAccountId: "account-456",
  activityDate: "2026-01-02",
  sourceAmount: 750,
  destinationAmount: 750,
  sourceCurrency: "USD",
  destinationCurrency: "USD",
});
```

Pass both leg ids or neither. Passing only one is a type error.

#### `linkTransfer(activityAId: string, activityBId: string): Promise<[Activity, Activity]>`

Link two existing activities together as a transfer pair.

```typescript
const [a, b] = await ctx.api.activities.linkTransfer(
  "activity-123",
  "activity-456",
);
```

#### `unlinkTransfer(activityAId: string, activityBId: string): Promise<[Activity, Activity]>`

Unlink two activities that were previously paired as a transfer.

```typescript
const [a, b] = await ctx.api.activities.unlinkTransfer(
  "activity-123",
  "activity-456",
);
```

---

## Error Handling

Host API failures reject their promise with an error. Handle failures at the
user action boundary and show a useful message without exposing financial data.

```typescript
try {
  const accounts = await ctx.api.accounts.getAll();
} catch (error) {
  const message = error instanceof Error ? error.message : String(error);
  ctx.api.logger.error(`Unable to load accounts: ${message}`);
  ctx.api.toast.error("Unable to load accounts");
}
```

---

## Advanced Usage

### Batch Operations

```typescript
// Efficient batch processing
const activities = await Promise.all([
  ctx.api.activities.getAll("account-1"),
  ctx.api.activities.getAll("account-2"),
  ctx.api.activities.getAll("account-3"),
]);

// You can also scope results to a single account by passing its ID as a string.
// The host normalizes this for both desktop (Tauri) and web modes—no need to
// wrap the value in an array.

// Activity search accepts single values or arrays for filters.
const { data, meta } = await ctx.api.activities.search(
  0,
  50,
  {
    accountIds: "account-1", // single string or string[] both work
    activityTypes: ["BUY", "DIVIDEND"],
    symbol: "AAPL", // optional exact symbol filter
  },
  "", // optional search keyword
  { id: "date", desc: true },
);

console.log(meta.totalRowCount);

// Batch create
const result = await ctx.api.activities.saveMany({
  creates: [
    {
      accountId: "account-1",
      activityType: "DEPOSIT",
      activityDate: "2026-09-04",
      amount: 1000,
      currency: "USD",
    },
  ],
});
```

### Real-time Updates

```typescript
export default async function enable(ctx: AddonContext) {
  // Listen for multiple events
  const unsubscribers = [
    await ctx.api.events.portfolio.onUpdateComplete(() => refreshData()),
    await ctx.api.events.market.onSyncComplete(() => updatePrices()),
    await ctx.api.events.import.onDrop((event) => handleImport(event)),
  ];

  // Clean up all listeners
  ctx.onDisable(() => {
    unsubscribers.forEach((unsub) => unsub());
  });
}
```

### Caching Strategies

```typescript
// Simple in-memory cache
const cache = new Map();

async function getCachedAccounts() {
  if (cache.has("accounts")) {
    return cache.get("accounts");
  }

  const accounts = await ctx.api.accounts.getAll();
  cache.set("accounts", accounts);

  // Invalidate cache on updates
  const unlisten = await ctx.api.events.portfolio.onUpdateComplete(() => {
    cache.delete("accounts");
  });

  return accounts;
}
```

---

## TypeScript Support

Full TypeScript definitions are provided for all APIs:

```typescript
import type {
  AddonContext,
  Account,
  Activity,
  Holding,
  PerformanceResult,
  PerformanceSummary,
  // ... and many more
} from "@wealthfolio/addon-sdk";

// Type-safe API usage
const accounts: Account[] = await ctx.api.accounts.getAll();
const holdings: Holding[] = await ctx.api.portfolio.getHoldings(accounts[0].id);
```

## Performance Tips

1. **Use batch operations** when possible
2. **Implement caching** for expensive operations
3. **Listen to relevant events only**
4. **Clean up resources** in disable function
5. **Use React.memo** for expensive components
6. **Debounce user inputs** for search/filter

---

**Ready to build?** Check out the
[official addon examples](https://github.com/wealthfolio/wealthfolio-addons/tree/main/official)
to see these APIs in action.

---

## Portfolio account scopes

Import `AccountScope` from `@wealthfolio/addon-sdk` to select the accounts for a
portfolio or performance query.

If your add-on uses these scoped calls, set `minWealthfolioVersion` in its
manifest to 3.14.0, the first release that includes them. Wealthfolio 3.13.1
ignores the scope on `getIncomeSummary` and returns income across accounts.

| Scope                                | Accounts                        |
| ------------------------------------ | ------------------------------- |
| `{ type: "all" }`                    | All eligible accounts           |
| `{ type: "account", accountId }`     | One account                     |
| `{ type: "portfolio", portfolioId }` | Accounts in a saved portfolio   |
| `{ type: "accounts", accountIds }`   | An explicit list of account IDs |

An explicit account list must contain at least one ID. An empty list rejects
with error code `invalid_input` on desktop and web.

```typescript
import type { AccountScope } from "@wealthfolio/addon-sdk";

const scope: AccountScope = { type: "portfolio", portfolioId: "portfolio-123" };
const holdings = await ctx.api.portfolio.getHoldings(scope);
const income = await ctx.api.portfolio.getIncomeSummary(scope);
const valuations = await ctx.api.portfolio.getHistoricalValuations(
  scope,
  "2026-01-01",
);
```

`getHoldings` and `getHistoricalValuations` still accept a string account ID.
`getHoldings("TOTAL")` is the legacy alias for `{ type: "all" }`. Omitting the
scope in `getIncomeSummary` or `getHistoricalValuations` uses the existing
default across accounts.

## Performance API

Calculate portfolio and account performance metrics with historical analysis.
`returns` holds one view per return method, each with `period`, `annualized`,
`series` (from `calculateHistory`) and an `unavailableReason` when `period` is
missing:

- `returns.twr`: time-weighted return; deposits and withdrawals do not move it.
- `returns.moneyWeighted`: the internal rate of return on the dated deposits and
  withdrawals, for the period; `annualized` is the same rate over a year, from
  one year of history. Unavailable for a holdings account and for a scope that
  includes one.
- `returns.returnOnCost`: ROI. Gain over book cost for holdings accounts over
  their full history; for a scope that mixes holdings and transactions accounts,
  their summed gains over their summed capital. It has no yearly rate.

`Settings.defaultReturnMetric` (`'twr'` or `'irr'`) is the method the person
chose to see.

### Methods

#### `calculateHistory(itemType, itemIdOrScope, startDate?, endDate?): Promise<PerformanceResult>`

Calculates detailed performance history for charts and analysis. Pass an account
or symbol ID as the second argument. With `itemType: "account"`, you can pass an
`AccountScope` in the same position.

```typescript
const history = await ctx.api.performance.calculateHistory(
  "account",
  { type: "all" },
  "2024-01-01",
  "2024-12-31",
);
console.log(
  history.returns.twr.period,
  history.returns.moneyWeighted.period,
  history.returns.twr.series,
);
```

#### `calculateSummary(query: PerformanceQuery): Promise<PerformanceResult>`

Calculates a performance summary with key metrics. Pass `scope` with
`itemType: "account"` for an account scope, or `itemId` for a specific account
or symbol.

```typescript
const summary = await ctx.api.performance.calculateSummary({
  itemType: "account",
  itemId: "account-123",
  startDate: "2024-01-01",
  endDate: "2024-12-31",
});
console.log(
  summary.returns.twr.period ?? summary.returns.returnOnCost.period,
  summary.returns.moneyWeighted.period,
  summary.risk.maxDrawdown,
);
```

#### `calculateAccountsSimple(accountIds: string[]): Promise<SimplePerformanceResult[]>`

Calculates simple performance metrics for multiple accounts efficiently.

```typescript
const performance = await ctx.api.performance.calculateAccountsSimple([
  "account-123",
  "account-456",
]);
```

---

## Allocation Targets API

Read the user's allocation targets and how their holdings compare to them.
Read-only: targets are created and edited only in the Wealthfolio UI. Requires a
release shipping the Allocation Targets API. Both methods use the high-risk
`allocation-targets` permission; declare only the methods your addon calls.

Weights and differences are in basis points (10000 = 100%). Values are in the
base currency.

| Method               | Permission category       | Behavior                                                                                 |
| -------------------- | ------------------------- | ---------------------------------------------------------------------------------------- |
| `getAll()`           | high `allocation-targets` | Live targets with scope, range settings and weights; archived targets are left out       |
| `getDrift(targetId)` | high `allocation-targets` | Current against target by category over the target's own scope; `null` for an unknown id |

### Methods

#### `getAll(): Promise<AllocationTarget[]>`

Returns every live target. Several targets can share a scope: `scopeType` is
`'all'`, `'portfolio'` or `'account'`, and `scopeId` is the portfolio or account
id (`null` for `'all'`). Each weight carries its category's `categoryId`,
`categoryKey` and `categoryName`. Ids of user-created categories differ between
installs, so match categories by `categoryKey`.

```typescript
const targets = await ctx.api.allocationTargets.getAll();
const overall = targets.find((target) => target.scopeType === "all");
const realEstateBps =
  overall?.weights.find((weight) => weight.categoryKey === "REAL_ESTATE")
    ?.targetBps ?? 0;
```

#### `getDrift(targetId: string): Promise<AllocationDrift | null>`

Compares current holdings with the target over the target's own scope. There is
one row per weighted category, and a `not_targeted` row for each held category
without a weight. `status` is `'in_band'`, `'underweight'`, `'overweight'` or
`'not_targeted'`, judged against `effectiveBandBps`. It values holdings live, so
call it when the user opens a view rather than on a timer.

```typescript
const drift = await ctx.api.allocationTargets.getDrift(targetId);
if (drift) {
  for (const row of drift.rows) {
    console.log(row.categoryName, row.currentBps, row.targetBps, row.driftBps);
  }
}
```

---

## Exchange Rates API

Manage currency exchange rates for multi-currency portfolios.

### Methods

#### `getAll(): Promise<ExchangeRate[]>`

Gets all exchange rates.

```typescript
const rates = await ctx.api.exchangeRates.getAll();
```

#### `update(updatedRate: ExchangeRate): Promise<ExchangeRate>`

Updates an existing exchange rate.

```typescript
const updatedRate = await ctx.api.exchangeRates.update({
  id: "rate-123",
  fromCurrency: "USD",
  toCurrency: "EUR",
  rate: 0.85,
  source: "MANUAL",
  timestamp: "2024-12-01T00:00:00Z",
});
```

#### `add(newRate: Omit<ExchangeRate, 'id'>): Promise<ExchangeRate>`

Adds a new exchange rate.

```typescript
const newRate = await ctx.api.exchangeRates.add({
  fromCurrency: "USD",
  toCurrency: "GBP",
  rate: 0.75,
  source: "MANUAL",
  timestamp: "2024-12-01T00:00:00Z",
});
```

#### `getRatesForDates(pairs: ExchangeRateDateQuery[]): Promise<ExchangeRateDateResult[]>`

Gets one resolved exchange rate for each requested currency pair and date. Dates
must use `YYYY-MM-DD`. Resolution follows Wealthfolio's standard FX rules,
including currency normalization, inverse and triangulated rates, nearest-date
lookup, and latest-rate fallback. The returned rate is therefore not guaranteed
to come from an exact quote on the requested date.

Results preserve the input order. A pair that cannot be resolved returns
`rate: null` and an `error` without failing the rest of the batch.

This method requires Wealthfolio 3.8 or newer. Addons using it must set
`minWealthfolioVersion` to `3.8.0` or newer.

```typescript
const results = await ctx.api.exchangeRates.getRatesForDates([
  { fromCurrency: "USD", toCurrency: "EUR", date: "2024-01-15" },
  { fromCurrency: "CAD", toCurrency: "JPY", date: "2024-01-15" },
]);

for (const result of results) {
  if (result.rate !== null) {
    console.log(result.fromCurrency, result.toCurrency, result.rate);
  } else {
    console.error(result.error);
  }
}
```

---

## Spend Categorization API

Read aggregate spending reports and categorized cash activities, or classify
activities (e.g. `WITHDRAWAL`s) into the user's existing spend-category taxonomy
via Wealthfolio's categorization-rules engine. A rule is reusable — it keeps
applying to future matching imports, not just the activities that exist when
it's created.

The categorization methods require Wealthfolio 3.8 or newer. `getReport` and
`searchCashActivities` require Wealthfolio 3.9 or newer. Most methods use the
medium-risk `spending` permission. Transaction-level `searchCashActivities` uses
the high-risk `activities` permission because it returns transaction records.
Declare only the methods your addon calls.

`kind` selects which of Wealthfolio's three fixed activity-scope taxonomies a
category or rule belongs to: `"expense"`, `"income"`, or `"saving"`. Asset
classification taxonomies aren't reachable through this API.

### Context, budget, events and explicit metadata writes

The following methods require a release shipping the expanded Spending API.
Declare each exact function; existing addon grants are never widened.

| Method                                         | Permission category | Behavior                                                                                                |
| ---------------------------------------------- | ------------------- | ------------------------------------------------------------------------------------------------------- |
| `getContext()`                                 | medium `spending`   | Enabled state, effective opted-in account IDs and excluded category IDs                                 |
| `getBudget(periodKey?)`                        | medium `spending`   | Pure native snapshot with groups, mappings, targets, rollovers and computed actuals; no default seeding |
| `getEvents()` / `getEventTypes()`              | medium `spending`   | Existing event definitions/type metadata                                                                |
| `assignCategory(activityId, kind, categoryId)` | high `activities`   | Native manual assignment; protects split rows and validates the cashflow taxonomy                       |
| `unassignCategory(activityId, kind)`           | high `activities`   | Clear the selected single assignment; split rows require the explicit native split workflow             |
| `setEvent(activityId, eventIdOrNull)`          | high `activities`   | Tag/untag an eligible opted-in cash transaction; dates may lie outside the event                        |
| `upsertBudgetTarget(target, periodKey?)`       | high `budgets`      | Native target write and resulting snapshot; `target.periodKey` explicitly selects default or month      |

Defaults affect every month that inherits them, including historical months;
monthly overrides remain authoritative. Missing-FX conversions are omitted from
native totals; additive `calculationQuality` reports affected transaction counts
and currencies on report periods, event summaries and `budget.computed`. Budget
coverage includes historical actuals read for rollovers. A zero count only
describes conversion coverage, not source-data completeness.

### Methods

#### `isEnabled(): Promise<boolean>`

Whether the user has Spending enabled. Categories and rules still work when it's
off, but `rerunRules()` is a no-op until the user opts an account in — check
this to explain a result of `0`.

```typescript
if (!(await ctx.api.spending.isEnabled())) {
  // Nudge the user to enable Spending before offering categorization.
}
```

#### `searchCashActivities(request: CashActivitySearchRequest): Promise<CashActivitySearchResponse>`

Searches the accounts enabled for Spending and returns paginated activities with
their cash-flow bucket, category assignments, splits, and effective spending
amount. Filters supplied in `accountIds` are intersected with the configured
Spending accounts. This method requires the high-risk
`activities.searchCashActivities` permission.

Split `amount` values are exact decimal strings. Wealthfolio 3.11.0 returned
numbers; consumers should use explicit decimal arithmetic when totaling them.

`netAmount` and `visibleSpendingAmount` use the activity's own `currency`.
`netAmountBase`, when available, uses the response's `baseCurrency` with the
activity's stored exchange rate when available, otherwise a rate resolved for
the activity date.

```typescript
const page = await ctx.api.spending.searchCashActivities({
  startDate: "2026-01-01T00:00:00Z",
  endDate: "2026-12-31T23:59:59Z",
  status: "categorized",
  sortBy: "date",
  sortDir: "asc",
  offset: 0,
  limit: 250,
});

for (const activity of page.items) {
  console.log(
    activity.activityDate,
    activity.visibleSpendingAmount,
    activity.assignments,
  );
}
```

#### `getReport(request: SpendingReportRequest): Promise<SpendingReport>`

Returns aggregate spending, income, and saving totals, category breakdowns, and
daily series for a date range. This method uses the medium-risk
`spending.getReport` permission and does not expose transaction notes.

All monetary amounts use the returned `baseCurrency`, including when the report
is empty. Current-period amounts use exchange rates at the requested end date;
prior-period amounts use rates at the prior period's end. These can differ from
cash-search conversions, which use each activity's date.

```typescript
const report = await ctx.api.spending.getReport({
  startDate: "2026-01-01T00:00:00Z",
  endDate: "2026-12-31T23:59:59Z",
});

console.log(
  report.baseCurrency,
  report.current.outflow,
  report.spendingBreakdown,
);
```

#### `getCategories(kind?: SpendCategoryKind): Promise<SpendCategory[]>`

Lists selectable spend categories, flattened with a display path. Omit `kind` to
load all three taxonomies at once.

```typescript
const categories = await ctx.api.spending.getCategories("expense");
// [{ kind: "expense", taxonomyId: "spending_categories", categoryId: "cat_groceries",
//    key: "groceries", name: "Groceries", path: "Food & Dining / Groceries" }, ...]
```

#### `getRules(): Promise<CategorizationRule[]>`

Lists this addon's own categorization rules — the ones created via `saveRule`.
Use this to reconcile after a user deletes one of your rules from Wealthfolio's
own Settings → Spending → Rules UI.

```typescript
const rules = await ctx.api.spending.getRules();
```

#### `saveRule(rule: CategorizationRuleInput): Promise<CategorizationRule>`

Creates or updates a categorization rule identified by `rule.ruleKey`. Calling
this again with the same `ruleKey` (typically a stable id you already persist in
your own addon settings) updates the existing rule in place instead of creating
a duplicate — safe to call on every settings save.

```typescript
const saved = await ctx.api.spending.saveRule({
  ruleKey: "my-addon-rule-1", // a stable key you choose and reuse
  name: "Groceries via MyBank",
  pattern: "MYBANK GROCERY",
  matchType: "contains", // "contains" | "starts_with" | "exact" | "regex"
  kind: "expense",
  categoryId: "cat_groceries",
  activityType: "WITHDRAWAL", // omit to match any activity type
  accountId: "account-123", // omit for a rule that applies to all accounts
});
```

#### `deleteRule(ruleKey: string): Promise<void>`

Deletes the rule previously created with this `ruleKey`. No-op if no matching
rule exists.

```typescript
await ctx.api.spending.deleteRule("my-addon-rule-1");
```

#### `rerunRules(onlyUncategorized?: boolean): Promise<number>`

Re-runs all categorization rules and returns the number of activities matched by
a rule. Defaults to `true`, which only fills in currently uncategorized
activities. Pass `false` to also overwrite existing rule/AI/history/import-
assigned categories. Manual assignments are always preserved. Call this after an
import so newly created activities pick up matching rules, since a rule only
recategorizes existing activities at the moment it's created or updated.

```typescript
const matched = await ctx.api.spending.rerunRules();
```

---

## Budgets API

Read and write the user's native monthly spending budgets — the same groups and
targets the Budget page edits. All methods use the high-risk `budgets`
permission, like `spending.upsertBudgetTarget`.

A target belongs to a period: `"default"` applies to every month, and a
`"YYYY-MM"` target overrides it for that month.

### Methods

#### `getGroups(): Promise<BudgetGroup[]>`

Lists the budget groups (Needs, Wants, …). Empty while Spending is disabled.

#### `getTargets(periodKey: string): Promise<BudgetTarget[]>`

Lists the targets stored for one period. For a month this returns only its
overrides; the effective amount of a category without an override is its
`"default"` target. Empty while Spending is disabled.

```typescript
const defaults = await ctx.api.budgets.getTargets("default");
const october = await ctx.api.budgets.getTargets("2026-10");
```

#### `setTargets(periodKey: string, targets: (BudgetTargetInput | BudgetTarget)[]): Promise<BudgetTarget[]>`

Creates or updates targets of one period in a single transaction and returns
every target now stored for that period (none while Spending is disabled, as
with `getTargets`; only the targets the call wrote when the add-on isn't granted
`getTargets`). Each input is matched by its category (or group, for a
`group_buffer`), so repeating a call changes nothing — writing a year of targets
is twelve idempotent calls. A category may appear only once per call, and must
be a top-level category (budgets roll subcategories up into their parent). A
target carrying a field of the other type — a `groupId` on a `category` target,
or a `categoryId` or `taxonomyId` on a `group_buffer` — is invalid (`null`
counts as absent). An invalid target rejects the whole call before anything is
written. Targets returned by `getTargets` can be passed back as they are, for
example with a changed `amount`; their `id`, `periodKey` and timestamps are
ignored.

```typescript
await ctx.api.budgets.setTargets("2026-10", [
  { targetType: "category", categoryId: "cat_housing", amount: 1200 },
  { targetType: "category", categoryId: "cat_groceries", amount: "450.50" },
  { targetType: "group_buffer", groupId: groupId, amount: 50 },
]);
```

#### `deleteTargets(periodKey: string, ids: string[]): Promise<void>`

Deletes targets of one period. Every id must belong to `periodKey`; if one
doesn't, nothing is deleted and the promise rejects. Deleting a month override
makes that month fall back to the `"default"` target.

```typescript
const overrides = await ctx.api.budgets.getTargets("2026-10");
await ctx.api.budgets.deleteTargets(
  "2026-10",
  overrides.map((target) => target.id),
);
```

---

## Contribution Limits API

Manage investment contribution limits and calculations.

### Methods

#### `getAll(): Promise<ContributionLimit[]>`

Gets all contribution limits.

```typescript
const limits = await ctx.api.contributionLimits.getAll();
```

#### `create(newLimit: NewContributionLimit): Promise<ContributionLimit>`

Creates a new contribution limit.

```typescript
const limit = await ctx.api.contributionLimits.create({
  groupName: "RRSP",
  contributionYear: 2024,
  limitAmount: 30000,
});
```

#### `update(id: string, updatedLimit: NewContributionLimit): Promise<ContributionLimit>`

Updates an existing contribution limit.

```typescript
const updatedLimit = await ctx.api.contributionLimits.update("limit-123", {
  groupName: "RRSP",
  contributionYear: 2024,
  limitAmount: 31000,
});
```

#### `calculateDeposits(limitId: string): Promise<DepositsCalculation>`

Calculates deposits for a specific contribution limit.

```typescript
const deposits =
  await ctx.api.contributionLimits.calculateDeposits("limit-123");
```

---

## Goals API

Manage financial goals and allocations.

### Methods

#### `getAll(): Promise<Goal[]>`

Gets all goals.

```typescript
const goals = await ctx.api.goals.getAll();
```

#### `create(goal: unknown): Promise<Goal>`

Creates a new goal.

```typescript
const goal = await ctx.api.goals.create({
  goalType: "retirement",
  title: "Retirement Fund",
  targetAmount: 500000,
  targetDate: "2040-01-01",
});
```

#### `update(goal: Goal): Promise<Goal>`

Updates an existing goal.

```typescript
const updatedGoal = await ctx.api.goals.update({
  ...existingGoal,
  targetAmount: 600000,
});
```

#### `getFunding(goalId: string): Promise<GoalAllocation[]>`

Gets funding rules for a goal.

```typescript
const allocations = await ctx.api.goals.getFunding("goal-123");
```

#### `saveFunding(goalId: string, rules: GoalAllocation[]): Promise<GoalAllocation[]>`

Saves funding rules for a goal.

```typescript
await ctx.api.goals.saveFunding("goal-123", [
  {
    id: "allocation-123",
    goalId: "goal-123",
    accountId: "account-456",
    sharePercent: 50,
  },
]);
```

#### `updateAllocations(allocations: GoalAllocation[]): Promise<void>`

Updates goal allocations.

Deprecated: use `saveFunding(goalId, allocations)` instead.

```typescript
await ctx.api.goals.updateAllocations([
  {
    id: "allocation-123",
    goalId: "goal-123",
    accountId: "account-456",
    sharePercent: 50,
  },
  // ... other allocations
]);
```

#### `getAllocations(): Promise<GoalAllocation[]>`

Gets goal allocations.

Deprecated: use `getAll()` and `getFunding(goalId)` instead.

```typescript
const allocations = await ctx.api.goals.getAllocations();
```

---

## Settings API

Manage application settings and configuration.

### Methods

#### `get(): Promise<Settings>`

Gets application settings.

```typescript
const settings = await ctx.api.settings.get();
```

#### `update(settingsUpdate: Partial<Settings>): Promise<Settings>`

Updates application settings.

```typescript
const updatedSettings = await ctx.api.settings.update({
  baseCurrency: "EUR",
});
```

#### `backupDatabase(): Promise<{ filename: string }>`

Creates a database backup.

```typescript
const backup = await ctx.api.settings.backupDatabase();
```

---

## Files API

Handle file operations and dialogs.

### Methods

#### `openCsvDialog(): Promise<null | string | string[]>`

Opens a CSV file selection dialog.

```typescript
const files = await ctx.api.files.openCsvDialog();
if (files) {
  // Process selected files
}
```

#### `openSaveDialog(fileContent: Uint8Array | Blob | string, fileName: string): Promise<unknown>`

Opens a file save dialog.

```typescript
const result = await ctx.api.files.openSaveDialog(fileContent, "export.csv");
```

---

## Storage API

Durable, per-addon key/value storage. This is a **baseline capability** (no
permission declaration needed) and the correct replacement for `localStorage`,
which throws inside the sandbox. Values survive addon updates, are cleared on
uninstall, and replicate across paired devices.

### Methods

#### `get(key: string): Promise<string | null>`

Reads a stored value, or `null` if the key is unset.

```typescript
const raw = await ctx.api.storage.get("prefs");
const prefs = raw ? JSON.parse(raw) : defaults;
```

#### `set(key: string, value: string): Promise<void>`

Writes a value. Keys are ≤128 chars from the charset `[A-Za-z0-9_.:-]`; values
are ≤1 MiB. Serialize objects yourself (e.g. with `JSON.stringify`).

```typescript
await ctx.api.storage.set("prefs", JSON.stringify(prefs));
```

#### `delete(key: string): Promise<void>`

Removes a stored value.

```typescript
await ctx.api.storage.delete("prefs");
```

> **Info** **Storage vs. Secrets**: use `storage` for ordinary addon preferences
> and state; use `secrets` (below) for sensitive tokens and API keys, which are
> encrypted at rest.

---

## Secrets API

Securely store and retrieve sensitive data like API keys and tokens. All data is
scoped to your addon for security.

On Windows, the host transparently splits values that exceed Credential
Manager's per-entry limit and reassembles them on reads. Add-ons do not need to
split values or inspect platform error messages. Each value may contain up to 1
MiB of UTF-8 data on Windows, subject to the system credential store's available
capacity. Existing single-entry credentials remain readable, and deleting a
secret removes its chunks. A missing or invalid chunk causes `get` to reject; it
does not return a partial value or `null`.

Chunked values require a host version that supports this format. Older host
versions cannot reconstruct values written in chunks. They also cannot remove
the chunks or their metadata when replacing or deleting a secret. If you
downgrade, replace or delete that secret, and upgrade again, the old chunked
value can reappear because its metadata still takes precedence. Before
downgrading, delete affected secrets using this API in a host that supports
chunking, then configure them again in the older host.

Other platforms continue to use their existing native or file-backed secret
storage.

Rejected host calls expose a stable `code` property on the `Error` when the host
can classify the failure. `SECRET_TOO_LARGE` means the value exceeds the storage
limit; `SECRET_STORE_UNAVAILABLE` means the system credential store cannot be
accessed or has insufficient capacity. A refused chunked write preserves the
previous value. Messages are localized and must not be parsed to identify a
failure. Older host versions may omit `code`.

```typescript
try {
  await ctx.api.secrets.set("auth-token", userAuthToken);
} catch (error) {
  if (
    error instanceof Error &&
    "code" in error &&
    error.code === "SECRET_STORE_UNAVAILABLE"
  ) {
    // Ask the user to check credential store access and available capacity.
  }
  throw error;
}
```

### Methods

#### `set(key: string, value: string): Promise<void>`

Stores a secret value encrypted and scoped to your addon.

```typescript
// Store API key securely
await ctx.api.secrets.set("api-key", "your-secret-api-key");

// Store user credentials
await ctx.api.secrets.set("auth-token", userAuthToken);
```

#### `get(key: string): Promise<string | null>`

Retrieves a secret value (returns null if not found).

```typescript
const apiKey = await ctx.api.secrets.get("api-key");
if (apiKey) {
  const response = await ctx.api.network.request({
    url: "https://api.example.com/data",
    auth: { type: "bearer", secretKey: "api-key" },
  });
}
```

Prefer brokered `ctx.api.network.request()` over reading a secret into addon
JavaScript. The request host must be declared in `network.allowedHosts` and
approved by the user at install time, and its response body is text, not a
binary transport. An addon loaded from a dev server into a debug build of
Wealthfolio uses its dev `manifest.json` instead: every declared host counts as
approved while the dev runtime is active. Successfully loaded dev addons take
precedence over an installed copy of the same addon. If dev activation fails,
its authorization is removed before the installed copy can load.

#### `delete(key: string): Promise<void>`

Permanently deletes a secret.

```typescript
await ctx.api.secrets.delete("old-api-key");
```

> **Info** **Security Note**: Secrets are encrypted at rest and scoped to your
> addon. Other addons cannot access your secrets, and you cannot access theirs.

---

## Network API

Sends HTTPS requests through the host to the hosts declared in the manifest's
`network.allowedHosts`. The user approves each host when installing the addon
and can change these approvals later in the addon settings.

### Methods

#### `request(request: NetworkRequest): Promise<NetworkResponse>`

Requires the `network` permission. The host must be declared and approved. A
request to a host the user has not approved rejects before anything is sent,
with an `Error` whose `code` property is `ADDON_HOST_NOT_APPROVED`, in the
desktop app and on the web build. A host missing from `network.allowedHosts`
gets the same refusal, but the user cannot approve it: declare every host your
addon calls. Messages are localized; read the `code`. Older host versions report
this refusal without that code.

```typescript
try {
  const response = await ctx.api.network.request({
    url: "https://api.example.com/v1/accounts",
  });
} catch (error) {
  if (
    error instanceof Error &&
    "code" in error &&
    error.code === "ADDON_HOST_NOT_APPROVED"
  ) {
    // Ask the user to approve api.example.com in the addon settings.
    await ctx.api.navigation.navigate("/settings/addons");
  }
}
```

#### `getApprovedHosts(): Promise<string[]>`

Returns the entries of `network.allowedHosts` that the user approved, wildcard
entries included, in the form Wealthfolio stores them: trimmed, lowercase,
without a trailing dot, sorted and without duplicates. It needs no permission:
an addon reads only its own approvals. An addon loaded from a dev server has all
its declared hosts approved.

Wealthfolio reloads every addon after the user saves host approvals, so reading
the list once when the addon loads is enough. On the web build, approvals saved
in another browser tab reach an addon once its own tab reloads; requests always
use the saved approvals. Older host versions reject the call as an unknown
method (`Unknown addon host API method 'network.getApprovedHosts'`); treat that
as "unknown" rather than "none".

```typescript
let approvedHosts: string[] | undefined;
try {
  approvedHosts = await ctx.api.network.getApprovedHosts();
} catch {
  // Older Wealthfolio: approvals are unknown.
}

// A wildcard entry such as `*.example.com` covers subdomains, not example.com.
function isApproved(hosts: string[], host: string): boolean {
  return hosts.some((entry) =>
    entry.startsWith("*.") ? host.endsWith(entry.slice(1)) : entry === host,
  );
}

// `undefined` when the approvals are unknown.
const canReachApi =
  approvedHosts && isApproved(approvedHosts, "api.example.com");
```

---

## Logger API

Provides logging functionality with automatic addon prefix.

### Methods

#### `error(message: string): void`

Logs an error message.

```typescript
ctx.api.logger.error("Failed to fetch data from API");
```

#### `info(message: string): void`

Logs an informational message.

```typescript
ctx.api.logger.info("Data sync completed successfully");
```

#### `warn(message: string): void`

Logs a warning message.

```typescript
ctx.api.logger.warn("API rate limit approaching");
```

#### `debug(message: string): void`

Logs a debug message.

```typescript
ctx.api.logger.debug("Processing 100 activities");
```

#### `trace(message: string): void`

Logs a trace message for detailed debugging.

```typescript
ctx.api.logger.trace("Entering function processActivity");
```

---

## Event System

Listen to real-time events for responsive addon behavior.

### Portfolio Events

#### `onUpdateStart(callback: EventCallback): Promise<UnlistenFn>`

Fires when portfolio update starts. The hourly background update does not fire
it, only `onUpdateComplete` and `onUpdateError`.

```typescript
const unlistenStart = await ctx.api.events.portfolio.onUpdateStart((event) => {
  console.log("Portfolio update started");
  showLoadingIndicator();
});
```

#### `onUpdateComplete(callback: EventCallback): Promise<UnlistenFn>`

Fires when portfolio calculations are updated.

```typescript
const unlistenPortfolio = await ctx.api.events.portfolio.onUpdateComplete(
  (event) => {
    console.log("Portfolio updated:", event.payload);
    // Refresh your addon's data
    refreshPortfolioData();
  },
);

// Clean up on disable
ctx.onDisable(() => {
  unlistenPortfolio();
});
```

#### `onUpdateError(callback: EventCallback): Promise<UnlistenFn>`

Fires when portfolio update encounters an error.

```typescript
const unlistenError = await ctx.api.events.portfolio.onUpdateError((event) => {
  console.error("Portfolio update failed:", event.payload);
  showErrorMessage();
});
```

### Market Events

#### `onSyncStart(callback: EventCallback): Promise<UnlistenFn>`

Fires when market data sync starts. The hourly background sync does not fire it,
only `onSyncComplete`.

```typescript
const unlistenSyncStart = await ctx.api.events.market.onSyncStart(() => {
  console.log("Market sync started");
  showSyncIndicator();
});
```

#### `onSyncComplete(callback: EventCallback): Promise<UnlistenFn>`

Fires when market data sync is completed.

```typescript
const unlistenMarket = await ctx.api.events.market.onSyncComplete(() => {
  console.log("Market data updated!");
  // Update price displays
  updatePriceDisplays();
});
```
