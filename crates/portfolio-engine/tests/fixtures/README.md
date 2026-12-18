# Portfolio engine fixtures

One scenario = one YAML file of **facts** under `scenarios/<family>/<ID>.yaml`.
Outputs are goldens: `goldens/kernel/<ID>.snap`, reviewed insta snapshots of
the engine. The legacy oracle goldens, the parity harness and the divergence
ledger that proved the kernel against the previous pipeline were retired after
sign-off (architecture §4.5); this repository's history keeps them.

A fixture that pins a rule of `docs/architecture/portfolio-engine-rules.md`
works its expected values out by hand from that rule in `expected_notes`, and
the rule names the fixture.

## Running

```bash
# kernel goldens (regenerate with INSTA_UPDATE=always after reviewing the diff)
cargo test -p wealthfolio-portfolio-engine --test goldens
# property laws, over the fixtures and generated scenarios (GEN-*)
cargo test -p wealthfolio-portfolio-engine --test properties
# impact soundness (P-IMPACT) and revaluability (P-REVALUE)
cargo test -p wealthfolio-portfolio-engine --test impact
# freshness detection, and the lifecycle (LIFE) runner
cargo test -p wealthfolio-core coordinator
# one family or id-prefix list only (engine harnesses)
SCENARIO_FILTER=NOM-,EDGE-CCY cargo test -p wealthfolio-portfolio-engine
# the app against one kernel run, over the fixtures and generated scenarios
# (tests/support/generate.rs; GENERATED_SCENARIOS sets how many, 100 by default)
GENERATED_SCENARIOS=500 cargo test -p wealthfolio-core the_app_matches
```

## Transfer attribution (#2785)

[EDGE-TXF-25](scenarios/edge/EDGE-TXF-25.yaml) pins a linked, priced transfer.
The transfer is internal when both accounts are measured. Each account on its
own has an external flow worth 10 × 126. The purchase cost stays with the lot.

| Measured from inception | In | Out | End | Gain |
| --- | ---: | ---: | ---: | ---: |
| Sender | 1000 | 1260 | 0 | 260 |
| Receiver | 1260 | 0 | 1320 | 60 |
| Both | 1000 | 0 | 1320 | 320 |

For these fully valued transaction accounts, check each row independently.
Moving all 320 to the receiver would still pass an addition check.

1. Check `end − start − in + out` against Dashboard, Summary, Full and the
   return breakdown for the same window. A later window opens at its own
   starting value and excludes earlier transfers.
2. Reconcile Full attribution independently. The sender's price movement
   stays in `unrealized_pnl_change` because a transfer out realizes nothing
   (R3.5). A sale at 132 with a fee of 5 realizes 60 for the receiver and
   320 for both together, before the fee. Require the correct components
   and no `AttributionIncomplete` warning. A zero residual alone proves little.
3. Keep lot costs, disposal rows and the combined result under the existing
   golden. Preserve separate coverage rules for unknown flows, missing
   valuations and holdings accounts.

### Related golden checks

| Fixture | Independent check in base currency |
| --- | --- |
| EDGE-CB-08 | A gains 2100 − 1000 = 1100. B sells its newer lot for a gain of 250 and has 650 unrealized, totaling 900. |
| EDGE-CB-09 | A gains 2850 − 2250 = 600. B covers five at 190 after selling at 180, losing 50. Its other ten arrive at the ending price. |
| EDGE-POS-05 | A gains 4 on the sale and 2 on the delivered unit. B has no price change. |
| EDGE-TXF-02 and EDGE-TXF-04 | B and the combined portfolio show the delivery fee separately. Net gains stay 200 − 25 = 175 and 0 − 5 = −5. |
| EDGE-TXF-11 and EDGE-TXF-15 | The cost fallback includes the 5 purchase fee. A ends with 995 and sends 1005 against 2000 deposited, for zero gain. |
| EDGE-TXF-16 | The same 995 cash doubles in base currency. The gain is 1990 + 1005 − 2000 = 995. |
| LIFE-CHK-01 and LIFE-CHK-02 | Ten of 40 post-split shares carry 1.25 of the 5 purchase fee. Gross realized gain is 10 × (55 − 50) = 50. A gains 4420 + 800 − 5000 = 220 and B gains 40. |
| NOM-TXF-02 | A gains 1100 − 1005 = 95. B gains 1150 − 1100 = 50. |
| NOM-TXF-04 | A gains 1050 − 1005 = 45. B loses 20 on the cover and gains 18 on the remaining six, totaling −2. |
| REG-1229 | Reinvested income of 100 plus 20 of appreciation earned before delivery gives 120. |

Run these checks before accepting any snapshot changes.

```bash
INSTA_UPDATE=no SCENARIO_FILTER=EDGE-TXF-25 cargo test --locked -p wealthfolio-portfolio-engine --test goldens
cargo test --locked -p wealthfolio-portfolio-engine --test performance_windows transfer_attribution
```

Portfolio Performance also tests [which accounts are included](https://github.com/portfolio-performance/portfolio/blob/2cfaed56fae8a11e3dcf765421acf4174dfc50d2/name.abuchen.portfolio.tests/src/name/abuchen/portfolio/snapshot/filter/PortfolioClientFilterTest.java#L205-L273),
[the receiving account's gain](https://github.com/portfolio-performance/portfolio/blob/2cfaed56fae8a11e3dcf765421acf4174dfc50d2/name.abuchen.portfolio.tests/src/issues/Issue672CapitalGainsIfSecurityIsTransferredTest.java#L42-L72)
and [reconciliation to final value](https://github.com/portfolio-performance/portfolio/blob/2cfaed56fae8a11e3dcf765421acf4174dfc50d2/name.abuchen.portfolio.tests/src/name/abuchen/portfolio/snapshot/ClientPerformanceSnapshotTest.java#L776-L789).
The expected amounts above come from Wealthfolio's fixture.

## Schema

```yaml
id: NOM-TRADE-01            # stable catalog id
title: one line
intent: >                   # what the scenario proves
markers: [L]                # optional: L differed from the previous engine (architecture §4.5), K kernel-only, S shell-level
policy:
  base_currency: USD
  timezone: UTC             # IANA name; default UTC
  as_of: 2025-03-05         # "today": clock is frozen here, valuations end here
accounts:
  - id: acc-1
    name: Brokerage         # default: id
    currency: USD
    account_type: SECURITIES   # SECURITIES | CASH | CREDIT_CARD | CRYPTOCURRENCY
    tracking_mode: TRANSACTIONS # TRANSACTIONS | HOLDINGS | NOT_SET
    is_archived: false
    cost_basis_method: FIFO # default FIFO; a code the engine computes (rules R7.2)
assets:
  - id: aapl
    symbol: AAPL            # default: id
    quote_ccy: USD
    kind: INVESTMENT        # INVESTMENT | PROPERTY | VEHICLE | COLLECTIBLE | PRECIOUS_METAL | OTHER | FX
    instrument_type: EQUITY # EQUITY | CRYPTO | OPTION | BOND | METAL | FX | NONE (untyped)
    contract_multiplier: 100 # optional; stored as asset metadata
    alternative: false      # host fact (stays out of account values); must be core's rule for `kind`
    quote_mode: MARKET      # MARKET | MANUAL
activities:
  - id: buy-1
    account: acc-1
    type: BUY               # one of the 14 canonical types
    date: 2025-01-02T10:00:00Z  # RFC 3339; bare YYYY-MM-DD means 12:00 UTC.
    created_at: 2025-01-02T10:00:00Z  # optional row-creation instant (default: date).
                                # Same-instant rows fold by created_at, then id (legacy
                                # folded them in insertion order); parity scenarios keep
                                # timestamps unique because the oracle had no tiebreaker.
    asset: aapl             # optional
    quantity: 10
    unit_price: 100
    amount: 1005            # stored FINAL cash (writer output). Runtime never derives it.
    fee: 5
    tax: 0
    currency: USD           # default: account currency; may be "" for EDGE-CUR scenarios
    fx_rate: 1.35           # optional activity→account rate
    subtype: DRIP           # optional (DRIP, STAKING_REWARD, DIVIDEND_IN_KIND, BONUS, ...)
    status: POSTED          # POSTED | PENDING | DRAFT | VOID
    override: DIVIDEND      # activity_type_override
    source_group_id: g1     # transfer pairing key
    metadata: { flow: { is_external: true } }
                            # or { flow: { is_external: false } } for a leg of an
                            # internal pair, such as a same-account FX conversion
    source_system: MANUAL
    is_user_modified: false
    updated_at: 2025-01-02T10:00:00Z  # default: date
quotes:
  - { asset: aapl, day: 2025-01-02, close: 100, currency: USD, source: MANUAL }
                            # same day, several sources: MANUAL wins, then providers, then BROKER
fx_rates:
  - { from: USD, to: CAD, day: 2025-01-02, rate: 1.35, source: MANUAL }
                            # source optional (default MANUAL); ranks same-day rows like quotes
observed_snapshots:         # holdings-mode facts (never rebuilt)
  - account: acc-h
    date: 2025-01-31
    source: MANUAL_ENTRY    # MANUAL_ENTRY | CSV_IMPORT | BROKER_IMPORTED
    positions: [{ asset: aapl, quantity: 10, average_cost: 90 }]
    cash: { USD: 500 }
performance_windows:        # optional dated windows; all_time is implicit
  - { label: q1, accounts: [acc-1], start: 2025-01-01, end: 2025-03-31 }
lifecycle:                  # LIFE family: mutate facts, rerun legacy recalc modes,
  - label: backdated_edit   # each step is compared with a full rebuild of the same facts
    as_of: 2025-02-01       # optional new "today"
    add_activities: []      # ActivitySpec list
    update_activities: []   # ActivitySpec list, replaces by id
    remove_activities: []   # ids
    add_quotes: []
    add_fx_rates: []
    recalc: { snapshots: SINCE_DATE, valuations: SINCE_DATE, since: 2025-01-15 }
                            # legacy recalculation modes, kept as documentation of the
                            # oracle's run; the coordinator runner applies the step's
                            # facts and runs the portfolio update (every run rebuilds
                            # from genesis), then compares with a fresh full run.
expected_notes: >
  Human-readable economics the golden must show. Reviewed, not machine-checked.
```

Numbers may be written as YAML numbers or strings; they are parsed as exact
decimals, never through `f64`.

## Golden format

Per account: keyframes (sparse), lots (open + closed), disposals, dense daily
valuations, stamped external flows, and performance per window. Portfolio:
performance per window and stamped flows. `diagnostics` (prose warnings,
not-applicable reasons, failures) is never parity-gated. Decimals are strings at
8 places, trailing zeros trimmed.

## Harnesses over these fixtures

| Harness | Where | What it checks |
| --- | --- | --- |
| Kernel goldens | `cargo test -p wealthfolio-portfolio-engine --test goldens` | Kernel output for every non-shell scenario, under `goldens/kernel/`. |
| Properties | `cargo test -p wealthfolio-portfolio-engine --test properties` | Determinism, chunk/replay equivalence, cash and lot conservation, split neutrality, transfer cancellation, an independent re-derivation of complete days from keyframes and surfaces, exact scope aggregation with ledger-classified transfer days, degradation reporting, override transparency, no panics under mutation, and no figure changed by an account that has not started (P-IDLE: without activity, with only scheduled activity, or holdings without a snapshot), and no missing history of a started account left out of a scope (P-STRICT). |
| Book cost | `cargo test -p wealthfolio-portfolio-engine --test book_cost` | P-BOOK: every keyframe's cost basis equals its day's valuation cost basis; a minor-unit lot without a stored rate converts through its major unit. |
| Policies | `cargo test -p wealthfolio-portfolio-engine --test policies` | The rules for ambiguous data, each with the diagnostic that names it: disagreeing FX directions (and the 1% tolerance), a sale beyond the position, a posted row without an amount. |
| Impact | `cargo test -p wealthfolio-portfolio-engine --test impact` | P-IMPACT: for single-fact changes of every scenario and generated scenario (a close, the closes around a split, an FX rate, an activity changed, moved, removed or rescheduled after `as_of`, a deposit added to each account inside the range and after it, an observed snapshot, an asset's quote currency) and a day moving on, recorded as the store's triggers record them, a full run differs from the one before only where `impact` says. P-REVALUE: an account `impact` only revalues, valued again from what the run before stored (its keyframes, lots, disposals and rejections), yields the full run's rows from its stale day. |
| Coordinator | `cargo test -p wealthfolio-core coordinator` | Every parity scenario through the real fact loading, row mapping and persistence, compared field by field with the kernel golden; freshness (facts, market data by content, partner legs, a new day); per-account failures (invalid snapshot dates, unsupported cost basis); the LIFE lifecycle runner (each step's incremental projection, taken through the resume and revalue paths with a two-day checkpoint cadence, equals a fresh rebuild); the plan chosen for quote changes, new days, backdated edits, deletions, split edits, scheduled activities coming due, forced rebuilds and retried failures. |
| SCALE-01 | `cargo bench -p wealthfolio-portfolio-engine --bench scale` | The six stages over a generated 20k-activity portfolio. |

## Verifying a fixture independently

`expected_notes` states the economics in prose; the kernel golden must show
them. For a complete day, `p_recon_complete_days_rederive_from_keyframes_and_surfaces`
recomputes the account's investment and cash values from the keyframe
positions, the latest quotes and the FX surface, so a wrong valuation cannot
hide behind the valuer's own identities. Same-instant activities fold by
`created_at`, then id; `EDGE-ORD-04` pins it.

## Generated regression coverage

`GENERATED_SCENARIOS=1000 INSTA_UPDATE=no cargo test --locked -p wealthfolio-portfolio-engine --no-fail-fast`
runs the nightly engine checks. Each ten random seeds also produce one
`GEN-CHAIN` history. A position crosses two account boundaries, sells in part
at the broker's rate, then splits on the sale date. The forwarded account
subset has a different performance basis from the whole portfolio. The tests
calculate realized and unrealized movement separately and check that all
generated chains were exercised. Use `SCENARIO_FILTER=GEN-CHAIN-0000` to
isolate one chain in the property suite.

## Independent numerical references

Run `cargo test --locked -p wealthfolio-portfolio-engine --test external_references`.
RELAY runs in `performance_windows.rs` with reordered storage rows. These tests use the same scenario reader as the goldens. The expected amounts
come from public examples and independent calculations. No downloads or
external runtimes are needed. Recheck the original inputs before changing an
expectation. The transfer and sale cases check each profile using its own
measurement inputs. Money comparisons round to cents.

### Original portfolios

These scenarios use synthetic trades and prices. The expected amounts below
are in EUR. Check the arithmetic first. For a second opinion, run the same
events through a local copy of Portfolio Performance with matching FX rates,
cash accounts, valuation dates and cost methods. Compare account subsets as
well as the entire portfolio. The Rust tests run offline.

| Scenario | Calculation |
| --- | --- |
| LOCAL-INVENTORY | An independent account sells five shares at 38 with cost 39. The 35 remaining shares are worth 945. Combined gain is 945 + 190 − 1,120 = 15. The receiver's 12 shares enter at a close of 30 and finish at 27, even when the imported amount says 336. |
| RECOVERY | The sender keeps nine shares at 35. The receiver sells 15 at 37 and pays 5 in charges. Gain is 315 + 550 − 772 = 93. |
| RESIZE | Sell 15 of 60 at 26. Unit cost is 18 FIFO or 24 weighted average. Gain is 390 + 1,080 − 1,440 = 30 with no split, a three-for-one split or a one-for-four reverse split. |
| TOP-UP | Three deliveries total 1,366.80. Ten shares leave for 408 before the final delivery. Gain is 25 × 51 × 0.90 + 408 − 1,366.80 = 188.70. The FX observations before both top-ups pin the previous closing values. |
| RELAY | Two unequal lots enter the hub at 50 and 58. It forwards 16 shares and the recipient sells 11 at 63. For these two accounts the sold units entered at 350 + 232 = 582. The nine unsold units entered at 522. Their closing value is 468. The original portfolio instead sold units costing 422. |

A transfer out preserves book cost under
[R3.5](../../../../docs/architecture/portfolio-engine-rules.md).
An external comparison may treat the transfer as a realization or use
the entered amount instead of the closing price. Check these assumptions
before comparing components or changing an expectation.

### Other public examples

- [CRA identical properties](https://www.canada.ca/en/revenue-agency/services/tax/individuals/topics/about-your-tax-return/tax-return/completing-a-tax-return/personal-income/line-12700-capital-gains/special-rules-other-transactions.html) supplies the STU trades. Keep the order, compress dates and check the unrounded average of 20.625.
- [CRA stock splits](https://www.canada.ca/en/revenue-agency/services/tax/individuals/topics/about-your-tax-return/tax-return/completing-a-tax-return/personal-income/line-12700-capital-gains/completing-schedule-3.html) supplies separate value and cost examples. Combine them and test both raw and adjusted prices.
- [IBKR FX worksheet](https://www.interactivebrokers.com/en/support/tax-fxpl.php) supplies the first two currency trades. Fund them with USD 10,000 and check USD 2,000 FX gain.
- [TD Wealth](https://www.td.com/content/dam/wealth/document/pdf/wealth/webbroker/wb-td-whitepaper.pdf) supplies dated balances and flows. Synthetic holdings reproduce those balances. Allow 0.10 percentage points for published rounded returns and independently compound the deposit periods to eight decimal places.
