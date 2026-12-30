use crate::addons::models::*;
use crate::addons::network::{AddonNetworkAuth, AddonNetworkRequest};
use crate::addons::service::*;
use std::io::Write;
use zip::write::SimpleFileOptions;

fn build_test_addon_zip(entries: &[(&str, &str)]) -> Vec<u8> {
    build_test_addon_zip_owned(
        entries
            .iter()
            .map(|(name, content)| (name.to_string(), content.as_bytes().to_vec()))
            .collect(),
    )
}

fn build_test_addon_zip_owned(entries: Vec<(String, Vec<u8>)>) -> Vec<u8> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default();

        for (name, content) in entries {
            zip.start_file(&name, options)
                .expect("failed to start zip file");
            zip.write_all(&content).expect("failed to write zip file");
        }

        zip.finish().expect("failed to finish zip");
    }

    cursor.into_inner()
}

#[test]
fn test_archive_path_matches_manifest_main_requires_component_boundary() {
    assert!(archive_path_matches_manifest_main("addon.js", "addon.js"));
    assert!(archive_path_matches_manifest_main(
        "package/dist/addon.js",
        "dist/addon.js"
    ));
    assert!(!archive_path_matches_manifest_main(
        "package/dist/not-addon.js",
        "addon.js"
    ));
    assert!(!archive_path_matches_manifest_main("addon.js", ""));
}

#[test]
fn test_update_permission_escalation_requires_reinstall_approval() {
    let previous = AddonManifest {
        id: "test-addon".to_string(),
        name: "Test Addon".to_string(),
        version: "1.0.0".to_string(),
        description: None,
        author: None,
        sdk_version: None,
        main: Some("addon.js".to_string()),
        enabled: Some(true),
        permissions: Some(vec![AddonPermission {
            category: "ui".to_string(),
            purpose: "User interface".to_string(),
            functions: vec![FunctionPermission {
                name: "router.add".to_string(),
                is_declared: true,
                is_detected: false,
                detected_at: None,
            }],
        }]),
        homepage: None,
        repository: None,
        license: None,
        min_wealthfolio_version: None,
        contributes: None,
        keywords: None,
        icon: None,
        network: None,
        host_dependencies: None,
        installed_at: None,
        updated_at: None,
        source: None,
        size: None,
        update_check_enabled: None,
    };
    let mut next = previous.clone();
    next.version = "1.1.0".to_string();
    next.permissions.as_mut().unwrap().push(AddonPermission {
        category: "secrets".to_string(),
        purpose: "Secrets".to_string(),
        functions: vec![FunctionPermission {
            name: "use".to_string(),
            is_declared: true,
            is_detected: false,
            detected_at: None,
        }],
    });

    let result = AddonService::ensure_update_does_not_add_permissions(Some(&previous), &next);

    assert!(result.is_err());
    assert!(result.unwrap_err().contains("secrets.use"));
}

#[test]
fn test_update_adding_baseline_ui_permission_is_not_escalation() {
    let previous = AddonManifest {
        id: "test-addon".to_string(),
        name: "Test Addon".to_string(),
        version: "1.0.0".to_string(),
        description: None,
        author: None,
        sdk_version: None,
        main: Some("addon.js".to_string()),
        enabled: Some(true),
        permissions: None,
        homepage: None,
        repository: None,
        license: None,
        min_wealthfolio_version: None,
        contributes: None,
        keywords: None,
        icon: None,
        network: None,
        host_dependencies: None,
        installed_at: None,
        updated_at: None,
        source: None,
        size: None,
        update_check_enabled: None,
    };
    let mut next = previous.clone();
    next.version = "1.1.0".to_string();
    // Legacy baseline declarations (ui/query) must never count as an escalation.
    next.permissions = Some(vec![
        AddonPermission {
            category: "ui".to_string(),
            purpose: "User interface".to_string(),
            functions: vec![
                FunctionPermission {
                    name: "sidebar.addItem".to_string(),
                    is_declared: true,
                    is_detected: false,
                    detected_at: None,
                },
                FunctionPermission {
                    name: "router.add".to_string(),
                    is_declared: true,
                    is_detected: false,
                    detected_at: None,
                },
            ],
        },
        AddonPermission {
            category: "query".to_string(),
            purpose: "Query cache".to_string(),
            functions: vec![FunctionPermission {
                name: "invalidateQueries".to_string(),
                is_declared: true,
                is_detected: false,
                detected_at: None,
            }],
        },
    ]);

    let result = AddonService::ensure_update_does_not_add_permissions(Some(&previous), &next);

    assert!(result.is_ok());
}

#[test]
fn test_detect_addon_permissions_hello_world() {
    // Test with actual hello world addon content
    let hello_world_content = r#"
import { type AddonContext } from '@wealthfolio/addon-sdk';
import React from 'react';
import { AlertsIcon } from './icons';

export default function enable(ctx: AddonContext) {
  console.log('🚀 Hello World addon is being enabled!');

  const addedItems: Array<{ remove: () => void }> = [];

  const sidebarItem = ctx.sidebar.addItem({
    id: 'hello-world',
    label: 'Hello World',
    icon: <AlertsIcon className="h-5 w-5" />,
    route: '/addon/hello-world',
    order: 100
  });
  addedItems.push(sidebarItem);

  ctx.router.add({
    path: '/addon/hello-world',
    component: React.lazy(() => Promise.resolve({ default: HelloWorldWrapper }))
  });

  ctx.onDisable(() => {
    console.log('🛑 Hello World addon is being disabled');
    addedItems.forEach(item => {
      item.remove();
    });
  });
}
        "#;

    let addon_files = vec![AddonFile {
        name: "addon.tsx".to_string(),
        content: hello_world_content.to_string(),
        is_main: true,
    }];

    let detected_permissions = detect_addon_permissions(&addon_files);

    println!(
        "Hello World detected permissions: {:#?}",
        detected_permissions
    );

    // Should detect UI functions
    let ui_permission = detected_permissions.iter().find(|p| p.category == "ui");
    assert!(
        ui_permission.is_some(),
        "UI permissions should be detected in hello world addon"
    );

    let ui_permission = ui_permission.unwrap();
    let ui_functions: Vec<&str> = ui_permission
        .functions
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    println!("UI functions detected: {:?}", ui_functions);
    assert!(
        ui_functions.contains(&"sidebar.addItem"),
        "sidebar.addItem should be detected in hello world"
    );
    assert!(
        ui_functions.contains(&"router.add"),
        "router.add should be detected in hello world"
    );
    assert!(
        ui_functions.contains(&"onDisable"),
        "onDisable should be detected in hello world"
    );

    // Should NOT detect portfolio or market-data functions
    let portfolio_permission = detected_permissions
        .iter()
        .find(|p| p.category == "portfolio");
    assert!(
        portfolio_permission.is_none(),
        "Portfolio permissions should NOT be detected in hello world addon"
    );

    let market_permission = detected_permissions
        .iter()
        .find(|p| p.category == "market-data");
    assert!(
        market_permission.is_none(),
        "Market-data permissions should NOT be detected in hello world addon"
    );
}

#[test]
fn test_detect_addon_permissions() {
    // Create test addon files that use various functions
    let addon_files = vec![
        AddonFile {
            name: "addon.js".to_string(),
            content: r#"
                ctx.sidebar.addItem({ id: 'test' });
                ctx.router.add({ path: '/test' });
                ctx.onDisable(() => { console.log('disabled'); });
                ctx.api.portfolio.getHoldings();
                ctx.api.portfolio.getHolding();
            "#
            .to_string(),
            is_main: true,
        },
        AddonFile {
            name: "helper.js".to_string(),
            content: r#"
                function helper() {
                    return ctx.api.market.searchTicker('AAPL');
                }
            "#
            .to_string(),
            is_main: false,
        },
    ];

    let detected_permissions = detect_addon_permissions(&addon_files);

    println!("Detected permissions: {:#?}", detected_permissions);

    // Should detect UI functions
    let ui_permission = detected_permissions.iter().find(|p| p.category == "ui");
    assert!(ui_permission.is_some(), "UI permissions should be detected");

    let ui_permission = ui_permission.unwrap();
    let ui_functions: Vec<&str> = ui_permission
        .functions
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    assert!(
        ui_functions.contains(&"sidebar.addItem"),
        "sidebar.addItem should be detected"
    );
    assert!(
        ui_functions.contains(&"router.add"),
        "router.add should be detected"
    );
    assert!(
        ui_functions.contains(&"onDisable"),
        "onDisable should be detected"
    );

    // Should detect portfolio functions
    let portfolio_permission = detected_permissions
        .iter()
        .find(|p| p.category == "portfolio");
    assert!(
        portfolio_permission.is_some(),
        "Portfolio permissions should be detected"
    );

    let portfolio_permission = portfolio_permission.unwrap();
    let portfolio_functions: Vec<&str> = portfolio_permission
        .functions
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    assert!(
        portfolio_functions.contains(&"getHoldings"),
        "getHoldings should be detected"
    );
    assert!(
        portfolio_functions.contains(&"getHolding"),
        "getHolding should be detected"
    );

    // Should detect market-data functions
    let market_permission = detected_permissions
        .iter()
        .find(|p| p.category == "market-data");
    assert!(
        market_permission.is_some(),
        "Market data permissions should be detected"
    );

    let market_permission = market_permission.unwrap();
    let market_functions: Vec<&str> = market_permission
        .functions
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    assert!(
        market_functions.contains(&"searchTicker"),
        "searchTicker should be detected"
    );
}

#[test]
fn test_detect_addon_permissions_assets_and_market_data_sdk_categories() {
    let addon_files = vec![AddonFile {
        name: "addon.js".to_string(),
        content: r#"
            export default function enable(ctx) {
                ctx.api.assets.getProfile('asset-1');
                ctx.api.market.fetchDividends('AAPL');
            }
        "#
        .to_string(),
        is_main: true,
    }];

    let detected_permissions = detect_addon_permissions(&addon_files);

    let assets_permission = detected_permissions
        .iter()
        .find(|p| p.category == "assets")
        .expect("assets permissions should be detected");
    let assets_functions: Vec<&str> = assets_permission
        .functions
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    assert!(
        assets_functions.contains(&"getProfile"),
        "getProfile should be detected under assets"
    );

    let market_permission = detected_permissions
        .iter()
        .find(|p| p.category == "market-data")
        .expect("market-data permissions should be detected");
    let market_functions: Vec<&str> = market_permission
        .functions
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    assert!(
        market_functions.contains(&"fetchDividends"),
        "fetchDividends should be detected under market-data"
    );
    assert!(
        !market_functions.contains(&"getProfile"),
        "getProfile should not be detected under market-data"
    );
}

#[test]
fn test_detect_addon_permissions_alternative_assets() {
    let addon_files = vec![AddonFile {
        name: "addon.js".to_string(),
        content: r#"
            export default async function enable(ctx) {
                const holdings = await ctx.api.alternativeAssets.getAll();
            }
        "#
        .to_string(),
        is_main: true,
    }];

    let detected_permissions = detect_addon_permissions(&addon_files);
    let alternative_assets_permission = detected_permissions
        .iter()
        .find(|permission| permission.category == "alternative-assets")
        .expect("alternative-assets permissions should be detected");

    assert!(
        alternative_assets_permission
            .functions
            .iter()
            .any(|function| function.name == "getAll"),
        "getAll should be detected under alternative-assets"
    );
    assert!(
        detected_permissions
            .iter()
            .all(|permission| permission.category != "accounts"),
        "alternativeAssets.getAll should not be detected under accounts"
    );
}

#[test]
fn test_detect_addon_permissions_historical_exchange_rates() {
    let addon_files = vec![AddonFile {
        name: "addon.js".to_string(),
        content: r#"
            export default function enable(ctx) {
                ctx.api.exchangeRates.getRatesForDates([
                    { fromCurrency: "USD", toCurrency: "EUR", date: "2026-05-18" }
                ]);
            }
        "#
        .to_string(),
        is_main: true,
    }];

    let detected_permissions = detect_addon_permissions(&addon_files);
    let currency_permission = detected_permissions
        .iter()
        .find(|permission| permission.category == "currency")
        .expect("currency permissions should be detected");

    assert!(
        currency_permission
            .functions
            .iter()
            .any(|function| function.name == "getRatesForDates"),
        "getRatesForDates should be detected under currency"
    );
}

#[test]
fn test_detect_addon_permissions_activities_transfer_functions() {
    let addon_files = vec![AddonFile {
        name: "addon.js".to_string(),
        content: r#"
            export default function enable(ctx) {
                ctx.api.activities.getTransferPair('activity-1');
                ctx.api.activities.findTransferMatchCandidates({ activityId: 'activity-1' });
                ctx.api.activities.saveTransferPair({ fromAccountId: 'a', toAccountId: 'b' });
                ctx.api.activities.linkTransfer('activity-a', 'activity-b');
                ctx.api.activities.unlinkTransfer('activity-a', 'activity-b');
            }
        "#
        .to_string(),
        is_main: true,
    }];

    let detected_permissions = detect_addon_permissions(&addon_files);

    let activities_permission = detected_permissions
        .iter()
        .find(|p| p.category == "activities")
        .expect("activities permissions should be detected");
    let activities_functions: Vec<&str> = activities_permission
        .functions
        .iter()
        .map(|f| f.name.as_str())
        .collect();

    for function in [
        "getTransferPair",
        "findTransferMatchCandidates",
        "saveTransferPair",
        "linkTransfer",
        "unlinkTransfer",
    ] {
        assert!(
            activities_functions.contains(&function),
            "{} should be detected under activities",
            function
        );
    }
}

#[test]
fn test_detect_addon_permissions_spending() {
    let addon_files = vec![AddonFile {
        name: "addon.js".to_string(),
        content: r#"
            export default async function enable(ctx) {
                await ctx.api.spending.isEnabled();
                await ctx.api.spending.searchCashActivities({});
                await ctx.api.spending.getReport({});
                await ctx.api.spending.getCategories();
                await ctx.api.spending.getRules();
                await ctx.api.spending.saveRule({});
                await ctx.api.spending.deleteRule("rule-1");
                await ctx.api.spending.rerunRules();
            }
        "#
        .to_string(),
        is_main: true,
    }];

    let detected_permissions = detect_addon_permissions(&addon_files);
    let spending_permission = detected_permissions
        .iter()
        .find(|permission| permission.category == "spending")
        .expect("spending permissions should be detected");
    let detected_functions: std::collections::HashSet<&str> = spending_permission
        .functions
        .iter()
        .map(|function| function.name.as_str())
        .collect();

    assert_eq!(
        detected_functions,
        std::collections::HashSet::from([
            "isEnabled",
            "getCategories",
            "getReport",
            "getRules",
            "saveRule",
            "deleteRule",
            "rerunRules",
        ])
    );

    let activities_permission = detected_permissions
        .iter()
        .find(|permission| permission.category == "activities")
        .expect("cash activity search should require activities permission");
    assert!(activities_permission
        .functions
        .iter()
        .any(|function| function.name == "searchCashActivities"));
}

#[test]
fn test_detect_addon_permissions_allocation_targets() {
    let addon_files = vec![AddonFile {
        name: "addon.js".to_string(),
        content: r#"
            export default async function enable(ctx) {
                const targets = await ctx.api.allocationTargets.getAll();
                await ctx.api.allocationTargets.getDrift(targets[0].id);
            }
        "#
        .to_string(),
        is_main: true,
    }];

    let detected_permissions = detect_addon_permissions(&addon_files);
    let allocation_permission = detected_permissions
        .iter()
        .find(|permission| permission.category == "allocation-targets")
        .expect("allocation-targets permissions should be detected");
    let detected_functions: std::collections::HashSet<&str> = allocation_permission
        .functions
        .iter()
        .map(|function| function.name.as_str())
        .collect();

    assert_eq!(
        detected_functions,
        std::collections::HashSet::from(["getAll", "getDrift"])
    );
    assert!(
        !detected_permissions
            .iter()
            .any(|permission| permission.category == "alternative-assets"),
        "allocationTargets.getAll must not be read as alternativeAssets.getAll"
    );
}

#[test]
fn test_detect_addon_permissions_external_links() {
    let addon_files = vec![AddonFile {
        name: "addon.js".to_string(),
        content: r#"
            export default async function enable(ctx) {
                await ctx.api.navigation.navigate("/settings");
                await ctx.api.navigation.openExternal("https://example.com/help");
                await ctx.api.navigation.startRedirectFlow({ url: "https://example.com/auth", state });
            }
        "#
        .to_string(),
        is_main: true,
    }];

    let detected_permissions = detect_addon_permissions(&addon_files);
    let external_links = detected_permissions
        .iter()
        .find(|permission| permission.category == "external-links")
        .expect("external-links permission should be detected");
    let detected_functions: Vec<&str> = external_links
        .functions
        .iter()
        .map(|function| function.name.as_str())
        .collect();

    assert_eq!(
        detected_functions,
        vec!["openExternal", "startRedirectFlow"]
    );
    assert!(external_links.functions.iter().all(|f| !f.is_declared));
}

#[test]
fn spending_metadata_writes_and_budgets_are_detected_under_explicit_high_risk_categories() {
    let files=vec![AddonFile{name:"addon.js".into(),content:r#"
        ctx.api.spending.getContext(); ctx.api.spending.getBudget(); ctx.api.spending.getEvents(); ctx.api.spending.getEventTypes();
        ctx.api.spending.assignCategory('a','expense','c'); ctx.api.spending.unassignCategory('a','expense'); ctx.api.spending.setEvent('a',null);
        ctx.api.spending.upsertBudgetTarget({});
    "#.into(),is_main:true}];
    let permissions = detect_addon_permissions(&files);
    let functions = |category: &str| {
        permissions
            .iter()
            .find(|p| p.category == category)
            .unwrap()
            .functions
            .iter()
            .map(|f| f.name.as_str())
            .collect::<std::collections::HashSet<_>>()
    };
    assert_eq!(
        functions("spending"),
        std::collections::HashSet::from(["getContext", "getBudget", "getEvents", "getEventTypes"])
    );
    assert_eq!(
        functions("activities"),
        std::collections::HashSet::from(["assignCategory", "unassignCategory", "setEvent"])
    );
    assert_eq!(
        functions("budgets"),
        std::collections::HashSet::from(["upsertBudgetTarget"])
    );
}

#[test]
fn test_addon_manifest_to_installed() {
    let manifest = AddonManifest {
        id: "test-addon".to_string(),
        name: "Test Addon".to_string(),
        version: "1.0.0".to_string(),
        description: Some("A test addon".to_string()),
        author: Some("Test Author".to_string()),
        sdk_version: Some("1.0.0".to_string()),
        main: Some("addon.js".to_string()),
        enabled: None,
        permissions: None,
        homepage: None,
        repository: None,
        license: None,
        min_wealthfolio_version: None,
        contributes: None,
        keywords: None,
        icon: None,
        network: None,
        host_dependencies: None,
        installed_at: None,
        updated_at: None,
        source: None,
        size: None,
        update_check_enabled: None,
    };

    let installed = manifest.to_installed(true).unwrap();
    assert!(installed.is_enabled());
    assert!(installed.installed_at.is_some());
    assert_eq!(installed.source, Some("local".to_string()));
}

#[test]
fn test_addon_manifest_get_main() {
    let manifest = AddonManifest {
        id: "test-addon".to_string(),
        name: "Test Addon".to_string(),
        version: "1.0.0".to_string(),
        description: None,
        author: None,
        sdk_version: None,
        main: Some("addon.js".to_string()),
        enabled: None,
        permissions: None,
        homepage: None,
        repository: None,
        license: None,
        min_wealthfolio_version: None,
        contributes: None,
        keywords: None,
        icon: None,
        network: None,
        host_dependencies: None,
        installed_at: None,
        updated_at: None,
        source: None,
        size: None,
        update_check_enabled: None,
    };

    assert_eq!(manifest.get_main().unwrap(), "addon.js");

    let manifest_no_main = AddonManifest {
        id: "test-addon".to_string(),
        name: "Test Addon".to_string(),
        version: "1.0.0".to_string(),
        description: None,
        author: None,
        sdk_version: None,
        main: None,
        enabled: None,
        permissions: None,
        homepage: None,
        repository: None,
        license: None,
        min_wealthfolio_version: None,
        contributes: None,
        keywords: None,
        icon: None,
        network: None,
        host_dependencies: None,
        installed_at: None,
        updated_at: None,
        source: None,
        size: None,
        update_check_enabled: None,
    };

    assert!(manifest_no_main.get_main().is_err());
}

#[test]
fn test_function_permission_helpers() {
    let permission = AddonPermission {
        category: "ui".to_string(),
        purpose: "User interface access".to_string(),
        functions: vec![
            FunctionPermission {
                name: "sidebar.addItem".to_string(),
                is_declared: true,
                is_detected: true,
                detected_at: Some("2023-01-01T00:00:00Z".to_string()),
            },
            FunctionPermission {
                name: "router.add".to_string(),
                is_declared: false,
                is_detected: true,
                detected_at: Some("2023-01-01T00:00:00Z".to_string()),
            },
            FunctionPermission {
                name: "showNotification".to_string(),
                is_declared: true,
                is_detected: false,
                detected_at: None,
            },
        ],
    };

    let declared = get_declared_functions(&permission);
    assert_eq!(declared.len(), 2);
    assert!(declared.contains(&"sidebar.addItem".to_string()));
    assert!(declared.contains(&"showNotification".to_string()));

    let detected = get_detected_functions(&permission);
    assert_eq!(detected.len(), 2);
    assert!(detected.contains(&"sidebar.addItem".to_string()));
    assert!(detected.contains(&"router.add".to_string()));

    let undeclared_detected = get_undeclared_detected_functions(&permission);
    assert_eq!(undeclared_detected.len(), 1);
    assert!(undeclared_detected.contains(&"router.add".to_string()));

    assert!(has_undeclared_detected_functions(&permission));
}

#[test]
fn test_permission_merging_during_installation() {
    // Create a mock addon with declared permissions
    let declared_permissions = vec![
        AddonPermission {
            category: "ui".to_string(),
            purpose: "User interface access".to_string(),
            functions: vec![
                FunctionPermission {
                    name: "showNotification".to_string(),
                    is_declared: true,
                    is_detected: false,
                    detected_at: None,
                },
                FunctionPermission {
                    name: "sidebar.addItem".to_string(),
                    is_declared: true,
                    is_detected: false,
                    detected_at: None,
                },
            ],
        },
        AddonPermission {
            category: "portfolio".to_string(),
            purpose: "Portfolio data access".to_string(),
            functions: vec![FunctionPermission {
                name: "getHoldings".to_string(),
                is_declared: true,
                is_detected: false,
                detected_at: None,
            }],
        },
    ];

    // Create addon files that use some declared and some undeclared functions
    let addon_files = vec![AddonFile {
        name: "addon.tsx".to_string(),
        content: r#"
                // Use declared functions
                ctx.sidebar.addItem({ id: 'test' });
                ctx.api.portfolio.getHoldings();

                // Use undeclared function
                ctx.router.add({ path: '/test' });
                ctx.onDisable(() => {});
            "#
        .to_string(),
        is_main: true,
    }];

    // Detect permissions
    let detected_permissions = detect_addon_permissions(&addon_files);

    // Simulate the merging logic from install_addon_zip
    let mut merged_permissions = Vec::new();

    // First, add all declared permissions with their original flags preserved
    for perm in &declared_permissions {
        let mut cloned_functions = Vec::new();
        for func in &perm.functions {
            cloned_functions.push(FunctionPermission {
                name: func.name.clone(),
                is_declared: func.is_declared,
                is_detected: func.is_detected,
                detected_at: func.detected_at.clone(),
            });
        }

        merged_permissions.push(AddonPermission {
            category: perm.category.clone(),
            functions: cloned_functions,
            purpose: perm.purpose.clone(),
        });
    }

    // Then, add detected permissions and merge with declared ones
    for detected_perm in detected_permissions {
        if let Some(existing) = merged_permissions
            .iter_mut()
            .find(|p| p.category == detected_perm.category)
        {
            for detected_func in &detected_perm.functions {
                if let Some(existing_func) = existing
                    .functions
                    .iter_mut()
                    .find(|f| f.name == detected_func.name)
                {
                    // Mark existing declared function as also detected
                    existing_func.is_detected = true;
                    existing_func.detected_at = detected_func.detected_at.clone();
                } else {
                    // Add new detected function (not declared)
                    existing.functions.push(detected_func.clone());
                }
            }
        } else {
            // Add as detected-only permission category
            merged_permissions.push(detected_perm);
        }
    }

    // Verify the merging results
    let ui_permission = merged_permissions
        .iter()
        .find(|p| p.category == "ui")
        .unwrap();

    // Check declared function that was also detected
    let sidebar_func = ui_permission
        .functions
        .iter()
        .find(|f| f.name == "sidebar.addItem")
        .unwrap();
    assert!(
        sidebar_func.is_declared,
        "sidebar.addItem should be marked as declared"
    );
    assert!(
        sidebar_func.is_detected,
        "sidebar.addItem should be marked as detected"
    );
    assert!(
        sidebar_func.detected_at.is_some(),
        "sidebar.addItem should have detected_at timestamp"
    );

    // Check declared function that was NOT detected
    let notification_func = ui_permission
        .functions
        .iter()
        .find(|f| f.name == "showNotification")
        .unwrap();
    assert!(
        notification_func.is_declared,
        "showNotification should be marked as declared"
    );
    assert!(
        !notification_func.is_detected,
        "showNotification should NOT be marked as detected"
    );
    assert!(
        notification_func.detected_at.is_none(),
        "showNotification should not have detected_at timestamp"
    );

    // Check undeclared function that was detected
    let router_func = ui_permission
        .functions
        .iter()
        .find(|f| f.name == "router.add");
    assert!(
        router_func.is_some(),
        "router.add should be present as detected function"
    );
    let router_func = router_func.unwrap();
    assert!(
        !router_func.is_declared,
        "router.add should NOT be marked as declared"
    );
    assert!(
        router_func.is_detected,
        "router.add should be marked as detected"
    );
    assert!(
        router_func.detected_at.is_some(),
        "router.add should have detected_at timestamp"
    );

    // Check portfolio permission
    let portfolio_permission = merged_permissions
        .iter()
        .find(|p| p.category == "portfolio")
        .unwrap();
    let holdings_func = portfolio_permission
        .functions
        .iter()
        .find(|f| f.name == "getHoldings")
        .unwrap();
    assert!(
        holdings_func.is_declared,
        "getHoldings should be marked as declared"
    );
    assert!(
        holdings_func.is_detected,
        "getHoldings should be marked as detected"
    );
    assert!(
        holdings_func.detected_at.is_some(),
        "getHoldings should have detected_at timestamp"
    );
}

#[test]
fn test_function_permission_serialization() {
    // Test that FunctionPermission serializes correctly to camelCase
    let permission = FunctionPermission {
        name: "testFunction".to_string(),
        is_declared: true,
        is_detected: true,
        detected_at: Some("2023-01-01T00:00:00Z".to_string()),
    };

    let serialized = serde_json::to_string(&permission).unwrap();
    println!("Serialized FunctionPermission: {}", serialized);

    // Should contain camelCase fields
    assert!(serialized.contains("isDeclared"));
    assert!(serialized.contains("isDetected"));
    assert!(serialized.contains("detectedAt"));
    assert!(!serialized.contains("is_declared"));
    assert!(!serialized.contains("is_detected"));
    assert!(!serialized.contains("detected_at"));

    // Test deserialization
    let deserialized: FunctionPermission = serde_json::from_str(&serialized).unwrap();
    assert_eq!(deserialized.name, "testFunction");
    assert!(deserialized.is_declared);
    assert!(deserialized.is_detected);
    assert_eq!(
        deserialized.detected_at,
        Some("2023-01-01T00:00:00Z".to_string())
    );
}

#[test]
fn test_parse_manifest_json_metadata_service() {
    // Test the service function parse_manifest_json_metadata
    let manifest_json = r#"
    {
        "id": "test-addon",
        "name": "Test Addon",
        "version": "1.0.0",
        "description": "A test addon for testing",
        "author": "Test Author",
        "main": "addon.js",
        "permissions": [
            {
                "category": "ui",
                "purpose": "User interface access",
                "functions": ["showNotification", "openModal"]
            }
        ]
    }
    "#;

    let result = parse_manifest_json_metadata(manifest_json);
    assert!(result.is_ok(), "Failed to parse valid manifest JSON");

    let manifest = result.unwrap();
    assert_eq!(manifest.id, "test-addon");
    assert_eq!(manifest.name, "Test Addon");
    assert_eq!(manifest.version, "1.0.0");
    assert_eq!(
        manifest.description,
        Some("A test addon for testing".to_string())
    );
    assert_eq!(manifest.author, Some("Test Author".to_string()));
    assert_eq!(manifest.main, Some("addon.js".to_string()));

    // Check permissions were parsed correctly
    assert!(manifest.permissions.is_some());
    let permissions = manifest.permissions.unwrap();
    assert_eq!(permissions.len(), 1);
    assert_eq!(permissions[0].category, "ui");
    assert_eq!(permissions[0].purpose, "User interface access");
    assert_eq!(permissions[0].functions.len(), 2);
    assert_eq!(permissions[0].functions[0].name, "showNotification");
    assert!(permissions[0].functions[0].is_declared);
    assert!(!permissions[0].functions[0].is_detected);
}

#[test]
fn test_parse_manifest_json_metadata_service_preserves_host_dependencies() {
    let manifest_json = r#"
    {
        "id": "host-deps-addon",
        "name": "Host Deps Addon",
        "version": "1.0.0",
        "main": "dist/addon.js",
        "hostDependencies": {
            "react": "^19.2.0",
            "react-dom": "^19.2.0",
            "@wealthfolio/ui": "^3.6.0"
        }
    }
    "#;

    let manifest = parse_manifest_json_metadata(manifest_json).unwrap();
    let host_dependencies = manifest.host_dependencies.unwrap();

    assert_eq!(
        host_dependencies.get("react").map(String::as_str),
        Some("^19.2.0")
    );
    assert_eq!(
        host_dependencies.get("react-dom").map(String::as_str),
        Some("^19.2.0")
    );
    assert_eq!(
        host_dependencies.get("@wealthfolio/ui").map(String::as_str),
        Some("^3.6.0")
    );
}

#[test]
fn test_parse_manifest_contributes_routes_and_links_round_trip() {
    let manifest_json = r#"
    {
        "id": "routes-addon",
        "name": "Routes Addon",
        "version": "1.0.0",
        "main": "dist/addon.js",
        "contributes": {
            "routes": [
                { "id": "main" },
                { "id": "report", "path": "reports/:year" }
            ],
            "links": {
                "sidebar": [
                    {
                        "id": "main-nav",
                        "route": "main",
                        "label": "Routes Addon",
                        "icon": "wallet",
                        "order": 150
                    },
                    { "route": "report", "label": "Report" }
                ],
                "asset/actions": [
                    { "route": "report", "label": "Open Report" }
                ]
            }
        }
    }
    "#;

    let parsed = parse_manifest_json_metadata(manifest_json).expect("manifest should parse");

    // Simulate the install rewrite path (`write_manifest` serializes the parsed
    // manifest), then re-parse to prove the field survives round-trip.
    let serialized = serde_json::to_string(&parsed).expect("manifest should serialize");
    let reparsed = parse_manifest_json_metadata(&serialized).expect("manifest should re-parse");

    let contributes = reparsed
        .contributes
        .expect("contributes should survive round-trip");
    assert_eq!(contributes.routes.len(), 2);

    let main_route = &contributes.routes[0];
    assert_eq!(main_route.id, "main");
    assert_eq!(main_route.path, None);

    let report_route = &contributes.routes[1];
    assert_eq!(report_route.id, "report");
    assert_eq!(report_route.path.as_deref(), Some("reports/:year"));

    let sidebar = contributes
        .links
        .get("sidebar")
        .expect("sidebar links should survive round-trip");
    assert_eq!(sidebar.len(), 2);
    assert_eq!(sidebar[0].id.as_deref(), Some("main-nav"));
    assert_eq!(sidebar[0].route, "main");
    assert_eq!(sidebar[0].label, "Routes Addon");
    assert_eq!(sidebar[0].icon.as_deref(), Some("wallet"));
    assert_eq!(sidebar[0].order, Some(150));
    assert_eq!(sidebar[1].id, None);
    assert_eq!(sidebar[1].route, "report");
    assert_eq!(sidebar[1].label, "Report");
    assert_eq!(sidebar[1].icon, None);
    assert_eq!(sidebar[1].order, None);

    // Unknown slot keys are future host surfaces: they must parse fine and
    // survive the install rewrite untouched.
    let asset_actions = contributes
        .links
        .get("asset/actions")
        .expect("unknown slot should survive round-trip");
    assert_eq!(asset_actions.len(), 1);
    assert_eq!(asset_actions[0].route, "report");
    assert_eq!(asset_actions[0].label, "Open Report");

    // A manifest with no `contributes` stays None (and does not emit the key).
    let without =
        parse_manifest_json_metadata(r#"{"id":"a","name":"A","version":"1.0.0","main":"a.js"}"#)
            .expect("manifest should parse");
    assert!(without.contributes.is_none());
    let serialized_without = serde_json::to_string(&without).expect("should serialize");
    assert!(!serialized_without.contains("contributes"));
}

#[test]
fn test_parse_manifest_contributes_rejects_missing_required_fields() {
    // Route missing `id`.
    let manifest_json = r#"
    {
        "id": "routes-addon",
        "name": "Routes Addon",
        "version": "1.0.0",
        "main": "dist/addon.js",
        "contributes": { "routes": [ { "path": "reports" } ] }
    }
    "#;
    let err = parse_manifest_json_metadata(manifest_json)
        .expect_err("route missing 'id' should be rejected");
    assert!(
        err.contains("contributes"),
        "error should mention contributes, got: {err}"
    );

    // Link missing `label`.
    let manifest_json = r#"
    {
        "id": "routes-addon",
        "name": "Routes Addon",
        "version": "1.0.0",
        "main": "dist/addon.js",
        "contributes": {
            "routes": [ { "id": "main" } ],
            "links": { "sidebar": [ { "route": "main" } ] }
        }
    }
    "#;
    let err = parse_manifest_json_metadata(manifest_json)
        .expect_err("link missing 'label' should be rejected");
    assert!(
        err.contains("contributes"),
        "error should mention contributes, got: {err}"
    );
}

#[test]
fn test_parse_manifest_contributes_rejects_bad_route_ref() {
    let manifest_json = r#"
    {
        "id": "routes-addon",
        "name": "Routes Addon",
        "version": "1.0.0",
        "main": "dist/addon.js",
        "contributes": {
            "routes": [ { "id": "main" } ],
            "links": { "sidebar": [ { "route": "missing", "label": "Ghost" } ] }
        }
    }
    "#;

    let err = parse_manifest_json_metadata(manifest_json)
        .expect_err("link referencing an undeclared route should be rejected");
    assert!(
        err.contains("missing"),
        "error should name the bad route ref, got: {err}"
    );
}

#[test]
fn test_parse_manifest_contributes_rejects_duplicate_route_ids() {
    let manifest_json = r#"
    {
        "id": "routes-addon",
        "name": "Routes Addon",
        "version": "1.0.0",
        "main": "dist/addon.js",
        "contributes": {
            "routes": [
                { "id": "main" },
                { "id": "main", "path": "other" }
            ]
        }
    }
    "#;

    let err = parse_manifest_json_metadata(manifest_json)
        .expect_err("duplicate route ids should be rejected");
    assert!(
        err.contains("duplicate route id 'main'"),
        "error should name the duplicate route id, got: {err}"
    );
}

#[test]
fn test_parse_manifest_contributes_rejects_unsafe_route_paths() {
    for path in [
        "/absolute",
        "../settings",
        "reports//monthly",
        "reports?view=all",
        "reports#summary",
        "%2e%2e/settings",
        "reports\\monthly",
        " reports",
    ] {
        let manifest = serde_json::json!({
            "id": "routes-addon",
            "name": "Routes Addon",
            "version": "1.0.0",
            "main": "dist/addon.js",
            "contributes": { "routes": [{ "id": "main", "path": path }] }
        });

        let err = parse_manifest_json_metadata(&manifest.to_string())
            .expect_err("unsafe contributed route path should be rejected");
        assert!(
            err.contains("contributes.routes path"),
            "error should identify the unsafe route path '{path}', got: {err}"
        );
    }
}

#[test]
fn test_parse_manifest_contributes_rejects_duplicate_effective_route_paths() {
    let manifest_json = r#"
    {
        "id": "routes-addon",
        "name": "Routes Addon",
        "version": "1.0.0",
        "main": "dist/addon.js",
        "contributes": {
            "routes": [
                { "id": "main" },
                { "id": "alternate-main", "path": "" }
            ]
        }
    }
    "#;

    let err = parse_manifest_json_metadata(manifest_json)
        .expect_err("duplicate effective route paths should be rejected");
    assert!(
        err.contains("duplicate route path"),
        "error should identify the duplicate route path, got: {err}"
    );
}

#[test]
fn test_version_meets_minimum_semantics() {
    assert!(version_meets_minimum("3.6.1", "3.6.0"));
    assert!(version_meets_minimum("3.6.1", "3.6.1"));
    assert!(version_meets_minimum("3.7.0", "3.6.9"));
    assert!(version_meets_minimum("4.0.0", "3.9.9"));
    assert!(!version_meets_minimum("3.6.0", "3.6.1"));
    assert!(!version_meets_minimum("3.5.9", "3.6.0"));
    assert!(!version_meets_minimum("2.0.0", "3.0.0"));
    // Pre-release / build suffixes are ignored for comparison.
    assert!(version_meets_minimum("3.6.1-beta.1", "3.6.1"));
    // Missing patch component defaults to 0.
    assert!(version_meets_minimum("3.6", "3.6.0"));
    // Multi-digit components compare numerically, not lexically.
    assert!(!version_meets_minimum("3.6.1", "3.6.10"));
    assert!(version_meets_minimum("3.6.10", "3.6.9"));
    // Malformed versions fail closed — they never satisfy the check. Anything
    // else would silently compare against 0.0.0 and disable the gate.
    assert!(!version_meets_minimum("3.6.1", "v4.0.0"));
    assert!(!version_meets_minimum("3.6.1", "4.0.x"));
    assert!(!version_meets_minimum("3.6.1", "4,0,0"));
    assert!(!version_meets_minimum("3.6.1", ""));
    assert!(!version_meets_minimum("garbage", "3.6.0"));
}

#[test]
fn test_extract_addon_zip_rejects_parent_traversal_path() {
    let zip_data = build_test_addon_zip(&[
        (
            "manifest.json",
            r#"{"id":"test-addon","name":"Test Addon","version":"1.0.0","main":"dist/addon.js"}"#,
        ),
        ("dist/addon.js", "console.log('ok');"),
        ("../evil.js", "console.log('bad');"),
    ]);

    let err = match extract_addon_zip_internal(zip_data) {
        Ok(_) => panic!("zip should be rejected"),
        Err(err) => err,
    };
    assert!(err.contains("Unsafe addon archive path"));
}

#[test]
fn test_extract_addon_zip_rejects_nested_parent_traversal_path() {
    let zip_data = build_test_addon_zip(&[
        (
            "manifest.json",
            r#"{"id":"test-addon","name":"Test Addon","version":"1.0.0","main":"dist/addon.js"}"#,
        ),
        ("dist/addon.js", "console.log('ok');"),
        ("dist/../../evil.js", "console.log('bad');"),
    ]);

    let err = match extract_addon_zip_internal(zip_data) {
        Ok(_) => panic!("zip should be rejected"),
        Err(err) => err,
    };
    assert!(err.contains("Unsafe addon archive path"));
}

#[test]
fn test_extract_addon_zip_rejects_absolute_path() {
    let zip_data = build_test_addon_zip(&[
        (
            "manifest.json",
            r#"{"id":"test-addon","name":"Test Addon","version":"1.0.0","main":"dist/addon.js"}"#,
        ),
        ("dist/addon.js", "console.log('ok');"),
        ("/tmp/evil.js", "console.log('bad');"),
    ]);

    let err = match extract_addon_zip_internal(zip_data) {
        Ok(_) => panic!("zip should be rejected"),
        Err(err) => err,
    };
    assert!(err.contains("Unsafe addon archive path"));
}

#[test]
fn test_extract_addon_zip_rejects_windows_drive_path() {
    let zip_data = build_test_addon_zip(&[
        (
            "manifest.json",
            r#"{"id":"test-addon","name":"Test Addon","version":"1.0.0","main":"dist/addon.js"}"#,
        ),
        ("dist/addon.js", "console.log('ok');"),
        ("C:/evil.js", "console.log('bad');"),
    ]);

    let err = match extract_addon_zip_internal(zip_data) {
        Ok(_) => panic!("zip should be rejected"),
        Err(err) => err,
    };
    assert!(err.contains("Unsafe addon archive path"));
}

#[test]
fn test_extract_addon_zip_accepts_valid_nested_paths() {
    let zip_data = build_test_addon_zip(&[
        (
            "manifest.json",
            r#"{"id":"test-addon","name":"Test Addon","version":"1.0.0","main":"dist/addon.js"}"#,
        ),
        ("dist/addon.js", "console.log('ok');"),
        ("dist/helpers/util.js", "export const value = 1;"),
    ]);

    let extracted = extract_addon_zip_internal(zip_data).expect("zip should extract");
    assert_eq!(extracted.metadata.id, "test-addon");
    assert!(
        extracted
            .files
            .iter()
            .any(|file| file.name == "dist/addon.js" && file.is_main),
        "main file should be preserved"
    );
    assert!(
        extracted
            .files
            .iter()
            .any(|file| file.name == "dist/helpers/util.js"),
        "nested helper file should be preserved"
    );
}

#[test]
fn test_extract_addon_zip_accepts_windows_separators() {
    let zip_data = build_test_addon_zip(&[
        (
            "my-addon\\manifest.json",
            r#"{"id":"test-addon","name":"Test Addon","version":"1.0.0","main":"addon.js"}"#,
        ),
        ("my-addon\\addon.js", "console.log('ok');"),
    ]);

    let extracted = extract_addon_zip_internal(zip_data).expect("zip should extract");
    assert_eq!(extracted.metadata.id, "test-addon");
    assert!(
        extracted
            .files
            .iter()
            .any(|file| file.name == "addon.js" && file.is_main),
        "main file should be found under the normalized package root"
    );
}

#[test]
fn test_extract_addon_zip_rejects_windows_parent_traversal_path() {
    let zip_data = build_test_addon_zip(&[
        (
            "manifest.json",
            r#"{"id":"test-addon","name":"Test Addon","version":"1.0.0","main":"dist/addon.js"}"#,
        ),
        ("dist/addon.js", "console.log('ok');"),
        ("..\\evil.js", "console.log('bad');"),
    ]);

    let err = match extract_addon_zip_internal(zip_data) {
        Ok(_) => panic!("zip should be rejected"),
        Err(err) => err,
    };
    assert!(err.contains("parent traversal"));
}

#[test]
fn test_extract_addon_zip_normalizes_wrapped_package_assets() {
    let zip_data = build_test_addon_zip_owned(vec![
        (
            "wrapped/manifest.json".to_string(),
            br#"{"id":"wrapped-addon","name":"Wrapped","version":"1.0.0","main":"dist/addon.js"}"#
                .to_vec(),
        ),
        (
            "wrapped/dist/addon.js".to_string(),
            b"export default function enable() {}".to_vec(),
        ),
        ("wrapped/dist/assets/logo.png".to_string(), vec![1, 2, 3]),
    ]);

    let extracted = extract_addon_zip_internal(zip_data).expect("wrapped zip should extract");
    assert!(extracted
        .files
        .iter()
        .any(|file| file.name == "dist/addon.js" && file.is_main));
    assert!(extracted
        .assets
        .iter()
        .any(|asset| asset.path == "dist/assets/logo.png" && asset.size == 3));
}

#[test]
fn test_extract_addon_zip_rejects_ambiguous_wrapped_package_roots() {
    let zip_data = build_test_addon_zip_owned(vec![
        (
            "first/manifest.json".to_string(),
            br#"{"id":"ambiguous-addon","name":"Ambiguous","version":"1.0.0","main":"dist/addon.js"}"#
                .to_vec(),
        ),
        (
            "first/dist/addon.js".to_string(),
            b"export default function enable() {}".to_vec(),
        ),
        (
            "second/dist/addon.js".to_string(),
            b"export default function enable() {}".to_vec(),
        ),
    ]);

    let error = match extract_addon_zip_internal(zip_data) {
        Ok(_) => panic!("multiple wrapped roots must be rejected"),
        Err(error) => error,
    };

    assert!(error.contains("Multiple addon files match the declared main file"));
}

#[test]
fn test_validate_addon_id_rejects_traversal_and_reserved_names() {
    for addon_id in [
        "",
        ".",
        "..",
        "...",
        "../evil",
        "evil/path",
        "evil\\path",
        "Staging",
        "staging",
        "-starts-with-dash",
    ] {
        assert!(
            validate_addon_id(addon_id).is_err(),
            "addon id '{addon_id}' should be rejected"
        );
    }

    for addon_id in ["a", "test-addon", "addon_1", "addon.name"] {
        assert!(
            validate_addon_id(addon_id).is_ok(),
            "addon id '{addon_id}' should be accepted"
        );
    }
}

#[test]
fn test_parse_manifest_rejects_invalid_addon_id() {
    let err = parse_manifest_json_metadata(
        r#"{"id":"../../evil","name":"Evil","version":"1.0.0","main":"addon.js"}"#,
    )
    .expect_err("manifest id traversal should be rejected");

    assert!(err.contains("Invalid addon id"));
}

#[test]
fn test_extract_addon_zip_rejects_too_many_entries() {
    let mut entries = vec![
        (
            "manifest.json".to_string(),
            br#"{"id":"test-addon","name":"Test Addon","version":"1.0.0","main":"addon.js"}"#
                .to_vec(),
        ),
        ("addon.js".to_string(), b"console.log('ok');".to_vec()),
    ];
    for i in 0..256 {
        entries.push((format!("helpers/{i}.js"), b"export {};".to_vec()));
    }

    let err = match extract_addon_zip_internal(build_test_addon_zip_owned(entries)) {
        Ok(_) => panic!("zip with too many entries should be rejected"),
        Err(err) => err,
    };

    assert!(err.contains("too many entries"));
}

#[test]
fn test_extract_addon_zip_rejects_large_file() {
    let large_content = vec![b'a'; 5 * 1024 * 1024 + 1];
    let zip_data = build_test_addon_zip_owned(vec![
        (
            "manifest.json".to_string(),
            br#"{"id":"test-addon","name":"Test Addon","version":"1.0.0","main":"addon.js"}"#
                .to_vec(),
        ),
        ("addon.js".to_string(), large_content),
    ]);

    let err = match extract_addon_zip_internal(zip_data) {
        Ok(_) => panic!("zip with an oversized file should be rejected"),
        Err(err) => err,
    };

    assert!(err.contains("too large"));
}

#[test]
fn test_extract_addon_zip_skips_large_source_map() {
    let large_source_map = vec![b'a'; 5 * 1024 * 1024 + 1];
    let zip_data = build_test_addon_zip_owned(vec![
        (
            "manifest.json".to_string(),
            br#"{"id":"test-addon","name":"Test Addon","version":"1.0.0","main":"dist/addon.js"}"#
                .to_vec(),
        ),
        (
            "dist/addon.js".to_string(),
            b"export default function enable() {}".to_vec(),
        ),
        ("dist/addon.js.map".to_string(), large_source_map),
    ]);

    let extracted = extract_addon_zip_internal(zip_data)
        .expect("zip with an oversized source map should still extract");

    assert!(
        extracted
            .files
            .iter()
            .any(|file| file.name == "dist/addon.js"),
        "runtime JS should be preserved"
    );
    assert!(
        extracted
            .files
            .iter()
            .all(|file| !file.name.ends_with(".map")),
        "source maps should not be installed as runtime files"
    );
}

#[cfg(test)]
mod service_tests {
    use super::*;
    use crate::addons::addon_traits::AddonServiceTrait;
    use crate::addons::storage_repository::InMemoryAddonStorageRepository;
    use std::env;
    use std::sync::Arc;

    /// Build an `AddonService` for tests with a test-only in-memory storage
    /// repository (no DB required).
    fn test_addon_service(addons_root: impl Into<std::path::PathBuf>) -> AddonService {
        AddonService::new(
            addons_root,
            "test-instance",
            Arc::new(InMemoryAddonStorageRepository::default()),
        )
    }

    #[test]
    fn test_ensure_addons_directory_service() {
        // Test the service function ensure_addons_directory
        let temp_dir = env::temp_dir().join("wealthfolio_test_addons");
        let app_data_path = temp_dir.to_str().unwrap();

        // Clean up any existing test directory
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let result = ensure_addons_directory(app_data_path);
        assert!(result.is_ok(), "Failed to ensure addons directory");

        let addons_dir = result.unwrap();
        assert!(addons_dir.exists(), "Addons directory should exist");
        assert!(addons_dir.is_dir(), "Addons path should be a directory");
        assert_eq!(addons_dir.file_name().unwrap(), "addons");

        // Clean up
        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[test]
    fn test_get_addon_path_service() {
        // Test the service function get_addon_path
        let temp_dir = env::temp_dir().join("wealthfolio_test_addon_path");
        let app_data_path = temp_dir.to_str().unwrap();

        // Clean up any existing test directory
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let result = get_addon_path(app_data_path, "test-addon");
        assert!(result.is_ok(), "Failed to get addon path");

        let addon_path = result.unwrap();
        assert_eq!(addon_path.file_name().unwrap(), "test-addon");

        // Verify the parent directory is the addons directory
        let parent = addon_path.parent().unwrap();
        assert_eq!(parent.file_name().unwrap(), "addons");

        // Clean up
        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[test]
    fn test_addon_service_load_manifest() {
        // Test that AddonService can load an installed addo
        let temp_dir = env::temp_dir().join("wealthfolio_test_manifest_service");
        let app_data_path = temp_dir.to_str().unwrap();

        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let service = test_addon_service(app_data_path);

        // Create addon directory structure manually
        let addon_dir = temp_dir.join("addons").join("addon");
        std::fs::create_dir_all(&addon_dir).expect("Failed to create addon dir");

        let manifest_json = r#"{
            "id": "addon",
            "name": "Addon",
            "version": "1.0.0",
            "main": "addon.js",
            "permissions": [
                {
                    "category": "api",
                    "purpose": "Network calls",
                    "functions": ["fetch"]
                }
            ]
        }"#;

        std::fs::write(addon_dir.join("manifest.json"), manifest_json)
            .expect("Failed to write manifest");
        std::fs::write(addon_dir.join("addon.js"), "console.log('test')")
            .expect("Failed to write js");

        let installed = service
            .list_installed_addons()
            .expect("Failed to list installed addons");
        assert_eq!(installed.len(), 1, "AddonService should load the manifest");

        let permissions = installed[0].metadata.permissions.as_ref().unwrap();
        assert_eq!(permissions.len(), 1);
        assert_eq!(permissions[0].functions[0].name, "fetch");
        assert!(permissions[0].functions[0].is_declared);

        // Clean up
        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[test]
    fn test_list_installed_addons_skips_and_cleans_replacement_artifacts() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_artifact_skip");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let service = test_addon_service(&temp_dir);
        let addons_dir = temp_dir.join("addons");
        let addon_dir = addons_dir.join("artifact-addon");
        let backup_dir = addons_dir.join(".artifact-addon.backup-test");
        let temp_install_dir = addons_dir.join(".artifact-addon.tmp-test");
        std::fs::create_dir_all(&addon_dir).expect("addon dir should be created");
        std::fs::create_dir_all(&backup_dir).expect("backup dir should be created");
        std::fs::create_dir_all(&temp_install_dir).expect("tmp dir should be created");

        let manifest_json = r#"{
            "id": "artifact-addon",
            "name": "Artifact Addon",
            "version": "1.0.0",
            "main": "addon.js",
            "enabled": true
        }"#;
        for dir in [&addon_dir, &backup_dir, &temp_install_dir] {
            std::fs::write(dir.join("manifest.json"), manifest_json)
                .expect("manifest should be written");
            std::fs::write(dir.join("addon.js"), "console.log('ok');")
                .expect("addon should be written");
        }

        let installed = service
            .list_installed_addons()
            .expect("installed addons should list");

        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].metadata.id, "artifact-addon");
        assert!(
            !backup_dir.exists(),
            "stale backup should be cleaned when canonical addon exists"
        );
        assert!(
            !temp_install_dir.exists(),
            "stale temp install dir should be cleaned when canonical addon exists"
        );

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[test]
    fn test_list_installed_addons_restores_backup_after_interrupted_replacement() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_artifact_restore");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let service = test_addon_service(&temp_dir);
        let addons_dir = temp_dir.join("addons");
        let addon_dir = addons_dir.join("recover-addon");
        let backup_dir = addons_dir.join(".recover-addon.backup-test");
        let temp_install_dir = addons_dir.join(".recover-addon.tmp-test");
        std::fs::create_dir_all(&backup_dir).expect("backup dir should be created");
        std::fs::create_dir_all(&temp_install_dir).expect("tmp dir should be created");

        let manifest_json = r#"{
            "id": "recover-addon",
            "name": "Recover Addon",
            "version": "1.0.0",
            "main": "addon.js",
            "enabled": true
        }"#;
        for dir in [&backup_dir, &temp_install_dir] {
            std::fs::write(dir.join("manifest.json"), manifest_json)
                .expect("manifest should be written");
            std::fs::write(dir.join("addon.js"), "console.log('ok');")
                .expect("addon should be written");
        }

        let installed = service
            .list_installed_addons()
            .expect("installed addons should recover backup");

        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].metadata.id, "recover-addon");
        assert!(
            addon_dir.exists(),
            "backup should be restored to canonical path"
        );
        assert!(!backup_dir.exists(), "restored backup dir should be gone");
        assert!(
            !temp_install_dir.exists(),
            "stale temp install dir should be cleaned after restore"
        );

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_legacy_manifest_id_addon_can_load_toggle_and_uninstall() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_legacy_addon_id");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let service = test_addon_service(&temp_dir);
        let addon_dir = temp_dir.join("addons").join("LegacyAddon");
        std::fs::create_dir_all(&addon_dir).expect("addon dir should be created");
        std::fs::write(
            addon_dir.join("manifest.json"),
            r#"{
                "id": "LegacyAddon",
                "name": "Legacy Addon",
                "version": "1.0.0",
                "main": "addon.js",
                "enabled": true
            }"#,
        )
        .expect("manifest should be written");
        std::fs::write(
            addon_dir.join("addon.js"),
            "export default function enable() {}",
        )
        .expect("addon should be written");

        let loaded = service
            .load_addon_for_runtime("LegacyAddon")
            .expect("legacy installed addon should load by manifest id");
        assert_eq!(loaded.metadata.id, "LegacyAddon");

        service
            .toggle_addon("LegacyAddon", false)
            .expect("legacy installed addon should toggle");
        let manifest: AddonManifest = serde_json::from_str(
            &std::fs::read_to_string(addon_dir.join("manifest.json"))
                .expect("manifest should still be readable"),
        )
        .expect("manifest should parse");
        assert_eq!(manifest.enabled, Some(false));

        service
            .uninstall_addon("LegacyAddon")
            .await
            .expect("legacy installed addon should uninstall");
        assert!(
            !addon_dir.exists(),
            "legacy addon directory should be removed"
        );

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_v3_6_2_addon_package_remains_runtime_compatible() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_v3_6_2_addon_compatibility");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let zip_data = build_test_addon_zip(&[
            (
                "manifest.json",
                r#"{
                    "id":"v3-6-addon",
                    "name":"Version 3.6 Addon",
                    "version":"1.0.0",
                    "main":"dist/addon.js",
                    "sdkVersion":"3.6.2",
                    "minWealthfolioVersion":"3.6.2"
                }"#,
            ),
            (
                "dist/addon.js",
                "export function enable(context) { context.api.portfolio.getSummary(); }",
            ),
        ]);

        let service = test_addon_service(&temp_dir);
        service
            .install_addon_zip(zip_data, true, vec![])
            .await
            .expect("3.6.2 addon should install on Wealthfolio 3.7");
        let loaded = service
            .load_addon_for_runtime("v3-6-addon")
            .expect("3.6.2 addon should load in the 3.7 runtime");

        assert_eq!(loaded.metadata.sdk_version.as_deref(), Some("3.6.2"));
        assert!(loaded.assets.is_empty());
        assert!(loaded
            .files
            .iter()
            .any(|file| file.name == "dist/addon.js" && file.is_main));

        service
            .toggle_addon("v3-6-addon", false)
            .expect("legacy addon should still disable");
        service
            .uninstall_addon("v3-6-addon")
            .await
            .expect("legacy addon should still uninstall");
        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_install_addon_zip_rejects_unsafe_paths_without_writing_files() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_addon_zip_traversal");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let zip_data = build_test_addon_zip(&[
            (
                "manifest.json",
                r#"{"id":"test-addon","name":"Test Addon","version":"1.0.0","main":"dist/addon.js"}"#,
            ),
            ("dist/addon.js", "console.log('ok');"),
            ("../evil.js", "console.log('bad');"),
        ]);

        let service = test_addon_service(&temp_dir);
        let result = service.install_addon_zip(zip_data, true, vec![]).await;
        let addon_dir = temp_dir.join("addons").join("test-addon");

        assert!(result.is_err(), "unsafe zip install should fail");
        assert!(
            result
                .err()
                .unwrap_or_default()
                .contains("Unsafe addon archive path"),
            "install should fail with unsafe path error"
        );
        assert!(
            !addon_dir.exists(),
            "addon directory should not be populated on failed install"
        );

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_install_addon_zip_rejects_malicious_manifest_id() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_addon_id_traversal");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let zip_data = build_test_addon_zip(&[
            (
                "manifest.json",
                r#"{"id":"../../evil","name":"Evil","version":"1.0.0","main":"addon.js"}"#,
            ),
            ("addon.js", "console.log('bad');"),
        ]);

        let service = test_addon_service(&temp_dir);
        let result = service.install_addon_zip(zip_data, true, vec![]).await;

        assert!(result.is_err(), "malicious manifest id should fail install");
        assert!(
            !temp_dir.join("evil").exists(),
            "install must not write outside the addon root"
        );

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_install_addon_zip_rejects_too_new_min_wealthfolio_version() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_min_version_reject");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let zip_data = build_test_addon_zip(&[
            (
                "manifest.json",
                r#"{
                    "id":"future-addon",
                    "name":"Future Addon",
                    "version":"1.0.0",
                    "main":"addon.js",
                    "minWealthfolioVersion":"999.0.0"
                }"#,
            ),
            ("addon.js", "console.log('ok');"),
        ]);

        let service = test_addon_service(&temp_dir);
        let result = service.install_addon_zip(zip_data, true, vec![]).await;
        let addon_dir = temp_dir.join("addons").join("future-addon");

        assert!(
            result.is_err(),
            "install should be rejected when host is older than minWealthfolioVersion"
        );
        assert!(
            result.unwrap_err().contains("requires Wealthfolio"),
            "error should explain the version requirement"
        );
        assert!(
            !addon_dir.exists(),
            "addon directory should not be created on rejected install"
        );

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_install_addon_zip_rejects_malformed_min_wealthfolio_version() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_min_version_malformed");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        // "v4.0.0" used to parse as 0.0.0, silently disabling the version gate
        // and letting the addon install on an incompatible host.
        let zip_data = build_test_addon_zip(&[
            (
                "manifest.json",
                r#"{
                    "id":"typo-addon",
                    "name":"Typo Addon",
                    "version":"1.0.0",
                    "main":"addon.js",
                    "minWealthfolioVersion":"v999.0.0"
                }"#,
            ),
            ("addon.js", "console.log('ok');"),
        ]);

        let service = test_addon_service(&temp_dir);
        let result = service.install_addon_zip(zip_data, true, vec![]).await;

        assert!(
            result.is_err(),
            "install should be rejected when minWealthfolioVersion is malformed"
        );
        assert!(
            result
                .unwrap_err()
                .contains("Invalid 'minWealthfolioVersion'"),
            "error should point at the malformed manifest value"
        );

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_install_addon_zip_accepts_satisfied_min_wealthfolio_version() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_min_version_accept");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let zip_data = build_test_addon_zip(&[
            (
                "manifest.json",
                r#"{
                    "id":"compatible-addon",
                    "name":"Compatible Addon",
                    "version":"1.0.0",
                    "main":"addon.js",
                    "minWealthfolioVersion":"1.0.0"
                }"#,
            ),
            ("addon.js", "console.log('ok');"),
        ]);

        let service = test_addon_service(&temp_dir);
        let result = service.install_addon_zip(zip_data, true, vec![]).await;

        assert!(
            result.is_ok(),
            "install should succeed when host satisfies minWealthfolioVersion: {:?}",
            result.err()
        );
        assert!(
            temp_dir.join("addons").join("compatible-addon").exists(),
            "addon directory should be created on accepted install"
        );

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[test]
    fn test_toggle_addon_enable_rejects_too_new_min_wealthfolio_version() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_min_version_toggle");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let service = test_addon_service(&temp_dir);
        let addon_dir = temp_dir.join("addons").join("future-toggle-addon");
        std::fs::create_dir_all(&addon_dir).expect("addon dir should be created");
        std::fs::write(
            addon_dir.join("manifest.json"),
            r#"{
                "id":"future-toggle-addon",
                "name":"Future Toggle Addon",
                "version":"1.0.0",
                "main":"addon.js",
                "enabled":false,
                "minWealthfolioVersion":"999.0.0"
            }"#,
        )
        .expect("manifest should be written");
        std::fs::write(addon_dir.join("addon.js"), "console.log('ok');")
            .expect("addon should be written");

        // Enabling a too-new addon is rejected...
        let enable = service.toggle_addon("future-toggle-addon", true);
        assert!(
            enable.is_err(),
            "enabling should be rejected for too-new minWealthfolioVersion"
        );
        assert!(enable.unwrap_err().contains("requires Wealthfolio"));

        // ...but disabling is always allowed.
        assert!(
            service.toggle_addon("future-toggle-addon", false).is_ok(),
            "disabling should never be blocked by minWealthfolioVersion"
        );

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_install_addon_zip_persists_only_approved_network_hosts() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_addon_network_approvals");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let zip_data = build_test_addon_zip(&[
            (
                "manifest.json",
                r#"{
                    "id":"network-addon",
                    "name":"Network Addon",
                    "version":"1.0.0",
                    "main":"addon.js",
                    "network": {
                        "allowedHosts": ["api.example.com", "quotes.example.com"]
                    }
                }"#,
            ),
            ("addon.js", "console.log('ok');"),
        ]);

        let service = test_addon_service(&temp_dir);
        let manifest = service
            .install_addon_zip(
                zip_data,
                true,
                vec![
                    "api.example.com".to_string(),
                    "unrequested.example.com".to_string(),
                ],
            )
            .await
            .expect("network addon should install");

        let network = manifest
            .network
            .expect("network policy should be preserved");
        assert_eq!(network.allowed_hosts.len(), 2);
        assert_eq!(network.approved_hosts, vec!["api.example.com".to_string()]);

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_update_addon_network_approvals_persists_only_allowed_hosts() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_update_addon_network_approvals");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let zip_data = build_test_addon_zip(&[
            (
                "manifest.json",
                r#"{
                    "id":"network-addon",
                    "name":"Network Addon",
                    "version":"1.0.0",
                    "main":"addon.js",
                    "network": {
                        "allowedHosts": ["api.example.com", "quotes.example.com"]
                    }
                }"#,
            ),
            ("addon.js", "console.log('ok');"),
        ]);

        let service = test_addon_service(&temp_dir);
        service
            .install_addon_zip(zip_data, true, vec![])
            .await
            .expect("network addon should install");

        let manifest = service
            .update_addon_network_approvals(
                "network-addon",
                vec![
                    "QUOTES.EXAMPLE.COM.".to_string(),
                    "api.example.com".to_string(),
                    "unrequested.example.com".to_string(),
                ],
            )
            .expect("network approvals should update");

        let network = manifest
            .network
            .expect("network policy should be preserved");
        assert_eq!(
            network.approved_hosts,
            vec![
                "api.example.com".to_string(),
                "quotes.example.com".to_string(),
            ]
        );

        let installed = service
            .list_installed_addons()
            .expect("installed addons should list");
        let persisted_network = installed[0]
            .metadata
            .network
            .as_ref()
            .expect("persisted network policy should exist");
        assert_eq!(persisted_network.approved_hosts, network.approved_hosts);

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_network_auth_requires_secrets_use_permission() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_network_auth_permission");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let addon_dir = temp_dir.join("addons").join("network-addon");
        std::fs::create_dir_all(&addon_dir).expect("addon dir should be created");
        std::fs::write(
            addon_dir.join("manifest.json"),
            r#"{
                "id":"network-addon",
                "name":"Network Addon",
                "version":"1.0.0",
                "main":"addon.js",
                "enabled": true,
                "permissions": [
                    {
                        "category":"network",
                        "purpose":"Network access",
                        "functions":[{"name":"request","isDeclared":true,"isDetected":false}]
                    }
                ],
                "network": {
                    "allowedHosts": ["api.example.com"],
                    "approvedHosts": ["api.example.com"]
                }
            }"#,
        )
        .expect("manifest should be written");
        std::fs::write(addon_dir.join("addon.js"), "console.log('ok');")
            .expect("addon should be written");

        let service = test_addon_service(&temp_dir);
        let result = service
            .addon_network_request(
                "network-addon",
                AddonNetworkRequest {
                    url: "https://api.example.com/v1".to_string(),
                    method: Some("GET".to_string()),
                    headers: None,
                    body: None,
                    auth: Some(AddonNetworkAuth {
                        auth_type: "bearer".to_string(),
                        secret_key: "api-token".to_string(),
                    }),
                    timeout_secs: None,
                    injected_authorization: Some("Bearer secret-token".to_string()),
                },
            )
            .await;

        assert!(result.is_err());
        assert!(result
            .err()
            .unwrap_or_default()
            .contains("not allowed to use network auth"));

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_network_auth_rejects_detected_only_secrets_use_permission() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_detected_only_network_auth");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let addon_dir = temp_dir.join("addons").join("network-addon");
        std::fs::create_dir_all(&addon_dir).expect("addon dir should be created");
        std::fs::write(
            addon_dir.join("manifest.json"),
            r#"{
                "id":"network-addon",
                "name":"Network Addon",
                "version":"1.0.0",
                "main":"addon.js",
                "enabled": true,
                "permissions": [
                    {
                        "category":"network",
                        "purpose":"Network access",
                        "functions":[{"name":"request","isDeclared":true,"isDetected":false}]
                    },
                    {
                        "category":"secrets",
                        "purpose":"Secrets access",
                        "functions":[{"name":"use","isDeclared":false,"isDetected":true}]
                    }
                ],
                "network": {
                    "allowedHosts": ["api.example.com"],
                    "approvedHosts": ["api.example.com"]
                }
            }"#,
        )
        .expect("manifest should be written");
        std::fs::write(addon_dir.join("addon.js"), "console.log('ok');")
            .expect("addon should be written");

        let service = test_addon_service(&temp_dir);
        let result = service
            .addon_network_request(
                "network-addon",
                AddonNetworkRequest {
                    url: "https://api.example.com/v1".to_string(),
                    method: Some("GET".to_string()),
                    headers: None,
                    body: None,
                    auth: Some(AddonNetworkAuth {
                        auth_type: "bearer".to_string(),
                        secret_key: "api-token".to_string(),
                    }),
                    timeout_secs: None,
                    injected_authorization: Some("Bearer secret-token".to_string()),
                },
            )
            .await;

        assert!(result.is_err());
        assert!(result
            .err()
            .unwrap_or_default()
            .contains("not allowed to use network auth"));

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_install_indexes_and_lazily_loads_packaged_assets() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_binary_addon_asset");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let zip_data = build_test_addon_zip_owned(vec![
            (
                "manifest.json".to_string(),
                br#"{"id":"binary-addon","name":"Binary Addon","version":"1.0.0","main":"addon.js"}"#
                    .to_vec(),
            ),
            (
                "addon.js".to_string(),
                b"export default function enable() {}".to_vec(),
            ),
            ("assets/icon.bin".to_string(), vec![0, 159, 146, 150]),
            (
                "dist/assets/logo.svg".to_string(),
                br#"<svg xmlns="http://www.w3.org/2000/svg"/>"#.to_vec(),
            ),
            (
                "dist/assets/lazy-chunk.js".to_string(),
                b"export const value = 1;".to_vec(),
            ),
            (
                "dist/assets/addon.css".to_string(),
                b".addon { color: red; }".to_vec(),
            ),
            ("assets/.gitkeep".to_string(), Vec::new()),
        ]);

        let service = test_addon_service(&temp_dir);
        service
            .install_addon_zip(zip_data, true, vec![])
            .await
            .expect("binary asset addon should install");

        let loaded = service
            .load_addon_for_runtime("binary-addon")
            .expect("runtime load should index assets and keep JS");

        assert!(
            loaded
                .files
                .iter()
                .any(|file| file.name == "addon.js" && file.is_main),
            "main JS file should still be available at runtime"
        );
        assert!(
            loaded
                .files
                .iter()
                .any(|file| file.name == "dist/assets/lazy-chunk.js"),
            "JavaScript chunks in the generated asset directory should remain runtime modules"
        );
        assert!(
            loaded
                .files
                .iter()
                .any(|file| file.name == "dist/assets/addon.css"),
            "CSS in the generated asset directory should remain a runtime stylesheet"
        );
        assert!(
            loaded
                .files
                .iter()
                .all(|file| file.name != "assets/icon.bin" && file.name != "dist/assets/logo.svg"),
            "packaged binary/static assets should not be copied into the executable text bundle"
        );
        assert_eq!(loaded.assets.len(), 2);
        let binary_asset = loaded
            .assets
            .iter()
            .find(|asset| asset.path == "assets/icon.bin")
            .expect("binary asset should be indexed");
        assert_eq!(binary_asset.mime_type, "application/octet-stream");
        assert_eq!(binary_asset.size, 4);
        assert_eq!(binary_asset.id.len(), 64);

        let content = service
            .load_addon_asset("binary-addon", &binary_asset.id)
            .expect("indexed asset should load by opaque id");
        assert_eq!(content.bytes, vec![0, 159, 146, 150]);
        assert_eq!(content.mime_type, "application/octet-stream");

        std::fs::write(
            temp_dir
                .join("addons")
                .join("binary-addon")
                .join("assets")
                .join("icon.bin"),
            [9, 9, 9, 9],
        )
        .unwrap();
        let changed_asset_error = service
            .load_addon_asset("binary-addon", &binary_asset.id)
            .err()
            .expect("same-size asset mutations must not pass as the indexed generation");
        assert_eq!(
            changed_asset_error,
            "Addon asset changed after its package was indexed"
        );

        let svg_asset = loaded
            .assets
            .iter()
            .find(|asset| asset.path == "dist/assets/logo.svg")
            .expect("UTF-8 SVG should be indexed as an asset");
        assert_eq!(svg_asset.mime_type, "image/svg+xml");
        assert!(service
            .load_addon_asset("binary-addon", "../../manifest.json")
            .is_err());
        assert!(
            temp_dir
                .join("addons")
                .join("binary-addon")
                .join("assets")
                .join("icon.bin")
                .exists(),
            "binary asset should be written to disk"
        );

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_installed_wrapped_package_indexes_assets_from_its_package_root() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_wrapped_addon_asset");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let zip_data = build_test_addon_zip_owned(vec![
            (
                "wrapped/manifest.json".to_string(),
                br#"{"id":"wrapped-addon","name":"Wrapped","version":"1.0.0","main":"dist/addon.js"}"#
                    .to_vec(),
            ),
            (
                "wrapped/dist/addon.js".to_string(),
                b"export default function enable() {}".to_vec(),
            ),
            (
                "wrapped/assets/config.bin".to_string(),
                vec![4, 5, 6],
            ),
        ]);

        let service = test_addon_service(&temp_dir);
        service
            .install_addon_zip(zip_data, true, vec![])
            .await
            .expect("wrapped addon should install");

        let loaded = service
            .load_addon_for_runtime("wrapped-addon")
            .expect("wrapped addon should load from its package root");
        assert!(loaded
            .files
            .iter()
            .any(|file| file.name == "dist/addon.js" && file.is_main));
        let asset = loaded
            .assets
            .iter()
            .find(|asset| asset.path == "assets/config.bin")
            .expect("wrapped asset should be indexed without its archive prefix");

        // Asset loads must use the package root cached during runtime loading.
        // Introducing another matching main file makes a fresh package-root scan
        // ambiguous, so this catches regressions that rescan for every asset.
        let duplicate_main = temp_dir
            .join("addons")
            .join("wrapped-addon")
            .join("duplicate")
            .join("dist")
            .join("addon.js");
        std::fs::create_dir_all(duplicate_main.parent().unwrap()).unwrap();
        std::fs::write(&duplicate_main, "export default function duplicate() {}").unwrap();

        let content = service
            .load_addon_asset("wrapped-addon", &asset.id)
            .expect("wrapped asset should load from the cached package index");
        assert_eq!(content.bytes, vec![4, 5, 6]);

        let uncached_service = test_addon_service(&temp_dir);
        let invalid_id_error = uncached_service
            .load_addon_asset("wrapped-addon", "../../manifest.json")
            .err()
            .expect("invalid asset ids should be rejected before package discovery");
        assert_eq!(invalid_id_error, "Invalid addon asset id");

        let error = uncached_service
            .load_addon_asset("wrapped-addon", &asset.id)
            .err()
            .expect("a fresh service should detect the ambiguous package roots");
        assert!(error.contains("Multiple addon package roots"));

        let replacement_zip = build_test_addon_zip_owned(vec![
            (
                "replacement/manifest.json".to_string(),
                br#"{"id":"wrapped-addon","name":"Wrapped","version":"1.1.0","main":"dist/addon.js"}"#
                    .to_vec(),
            ),
            (
                "replacement/dist/addon.js".to_string(),
                b"export default function enable() {}".to_vec(),
            ),
            (
                "replacement/assets/config.bin".to_string(),
                vec![7, 8, 9],
            ),
        ]);
        service
            .install_addon_zip(replacement_zip, true, vec![])
            .await
            .expect("replacement addon should install");

        let stale_asset_error = service
            .load_addon_asset("wrapped-addon", &asset.id)
            .err()
            .expect("an asset id from the replaced package must not resolve against new bytes");
        assert_eq!(stale_asset_error, "Addon asset not found");

        let replacement = service
            .load_addon_for_runtime("wrapped-addon")
            .expect("replacement runtime should expose its own asset generation");
        let replacement_asset = replacement
            .assets
            .iter()
            .find(|candidate| candidate.path == "assets/config.bin")
            .expect("replacement asset should be indexed");
        assert_ne!(replacement_asset.id, asset.id);
        let replacement_content = service
            .load_addon_asset("wrapped-addon", &replacement_asset.id)
            .expect("replacement asset should load by its new content-addressed id");
        assert_eq!(replacement_content.bytes, vec![7, 8, 9]);

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_install_from_staging_rejects_manifest_id_mismatch() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_staging_id_mismatch");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let zip_data = build_test_addon_zip(&[
            (
                "manifest.json",
                r#"{"id":"actual-addon","name":"Actual","version":"1.0.0","main":"addon.js"}"#,
            ),
            ("addon.js", "console.log('ok');"),
        ]);

        save_addon_to_staging("requested-addon", &temp_dir, &zip_data)
            .expect("staging should save requested id");

        let service = test_addon_service(&temp_dir);
        let result = service
            .install_addon_from_staging("requested-addon", true, vec![])
            .await;

        assert!(result.is_err(), "staging id mismatch should fail");
        assert!(
            !temp_dir
                .join("addons")
                .join("staging")
                .join("requested-addon.zip")
                .exists(),
            "mismatched staged zip should be removed"
        );
        assert!(
            !temp_dir.join("addons").join("actual-addon").exists(),
            "mismatched addon should not be installed"
        );

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_addon_storage_set_get_delete_roundtrip() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_addon_storage_roundtrip");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let service = test_addon_service(&temp_dir);

        assert_eq!(
            service
                .get_addon_storage_item("storage-addon", "prefs")
                .await
                .expect("get on empty storage should succeed"),
            None
        );

        service
            .set_addon_storage_item("storage-addon", "prefs", "{\"theme\":\"dark\"}")
            .await
            .expect("set should succeed");
        assert_eq!(
            service
                .get_addon_storage_item("storage-addon", "prefs")
                .await
                .expect("get should succeed")
                .as_deref(),
            Some("{\"theme\":\"dark\"}")
        );

        service
            .set_addon_storage_item("storage-addon", "prefs", "v2")
            .await
            .expect("overwrite should succeed");
        assert_eq!(
            service
                .get_addon_storage_item("storage-addon", "prefs")
                .await
                .expect("get should succeed")
                .as_deref(),
            Some("v2")
        );

        service
            .set_addon_storage_item("storage-addon", "other", "x")
            .await
            .expect("set should succeed");
        assert_eq!(
            service
                .get_addon_storage_item("another-addon", "prefs")
                .await
                .expect("get for other addon should succeed"),
            None,
            "storage must be namespaced per addon"
        );

        service
            .delete_addon_storage_item("storage-addon", "prefs")
            .await
            .expect("delete should succeed");
        assert_eq!(
            service
                .get_addon_storage_item("storage-addon", "prefs")
                .await
                .expect("get should succeed"),
            None
        );

        service
            .clear_addon_storage("storage-addon")
            .await
            .expect("clear should succeed");
        assert_eq!(
            service
                .get_addon_storage_item("storage-addon", "other")
                .await
                .expect("get should succeed"),
            None
        );

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_addon_storage_rejects_invalid_ids_and_keys() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_addon_storage_validation");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let service = test_addon_service(&temp_dir);

        assert!(
            service
                .set_addon_storage_item("../escape", "key", "value")
                .await
                .is_err(),
            "path-traversal addon ids must be rejected"
        );
        assert!(
            service
                .set_addon_storage_item("addon", "", "value")
                .await
                .is_err(),
            "empty keys must be rejected"
        );
        assert!(
            service
                .set_addon_storage_item("addon", &"k".repeat(200), "value")
                .await
                .is_err(),
            "oversized keys must be rejected"
        );
        assert!(
            service
                .set_addon_storage_item("addon", "key", &"v".repeat(2 * 1024 * 1024))
                .await
                .is_err(),
            "oversized value must be rejected"
        );
        // Keys must stay within the sync-safe charset so they can never produce
        // an entity id the sync server rejects.
        for bad_key in ["my key", "a/b", "café", "emoji😀"] {
            assert!(
                service
                    .set_addon_storage_item("addon", bad_key, "value")
                    .await
                    .is_err(),
                "key with disallowed characters must be rejected: {bad_key:?}"
            );
        }
        // The full sync-safe charset (letters, digits, `_ . : -`) is accepted.
        assert!(
            service
                .set_addon_storage_item("addon", "swing.prefs_v2:section-1", "value")
                .await
                .is_ok(),
            "keys within the allowed charset must be accepted"
        );

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_addon_storage_value_bounded_by_serialized_sync_payload() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_addon_storage_payload_cap");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }
        let service = test_addon_service(&temp_dir);

        // A comfortably-sized value serializes well under the cap and is accepted.
        assert!(
            service
                .set_addon_storage_item("addon", "ok", &"a".repeat(240_000))
                .await
                .is_ok(),
            "a value under the sync payload cap must be accepted"
        );

        // A plain value over the cap is rejected with an actionable message.
        let err = service
            .set_addon_storage_item("addon", "big", &"a".repeat(260_000))
            .await
            .expect_err("value over the sync payload cap must be rejected");
        assert!(err.contains("too large"), "unexpected error: {err}");

        // Escaping matters: 200k raw bytes of `"` is under a naive raw-byte cap,
        // but JSON-escapes to ~400k chars in the serialized payload — the exact
        // plaintext that gets encrypted and pushed — so it must be rejected.
        assert!(
            service
                .set_addon_storage_item("addon", "escaped", &"\"".repeat(200_000))
                .await
                .is_err(),
            "a value whose JSON-escaped form exceeds the cap must be rejected"
        );

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_addon_storage_survives_reinstall_and_removed_on_uninstall() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_addon_storage_lifecycle");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let service = test_addon_service(&temp_dir);

        let manifest =
            r#"{"id":"lifecycle-addon","name":"Lifecycle","version":"1.0.0","main":"addon.js"}"#;
        let zip_data =
            build_test_addon_zip(&[("manifest.json", manifest), ("addon.js", "console.log(1);")]);

        service
            .install_addon_zip(zip_data.clone(), true, vec![])
            .await
            .expect("install should succeed");

        service
            .set_addon_storage_item("lifecycle-addon", "prefs", "keep-me")
            .await
            .expect("set should succeed");
        assert!(
            !temp_dir
                .join("addons")
                .join("lifecycle-addon")
                .join(".storage")
                .exists(),
            "storage must not live inside the addon directory"
        );

        // Reinstall (what an update does: the addon dir is replaced).
        service
            .install_addon_zip(zip_data, true, vec![])
            .await
            .expect("reinstall should succeed");
        assert_eq!(
            service
                .get_addon_storage_item("lifecycle-addon", "prefs")
                .await
                .expect("get should succeed")
                .as_deref(),
            Some("keep-me"),
            "storage must survive addon reinstall/update"
        );

        service
            .uninstall_addon("lifecycle-addon")
            .await
            .expect("uninstall should succeed");
        assert_eq!(
            service
                .get_addon_storage_item("lifecycle-addon", "prefs")
                .await
                .expect("get should succeed"),
            None,
            "uninstall must clear addon storage"
        );

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    /// A manifest as a dev server serves it: source form, with permission
    /// functions as plain strings.
    fn dev_network_manifest(id: &str, with_secrets_use: bool) -> String {
        let secrets_permission = if with_secrets_use {
            r#",{"category":"secrets","purpose":"Secrets access","functions":["use"]}"#
        } else {
            ""
        };
        format!(
            r#"{{
                "id":"{id}",
                "name":"Network Addon",
                "version":"1.0.0",
                "main":"dist/addon.js",
                "permissions": [
                    {{"category":"network","purpose":"Network access","functions":["request"]}}{secrets_permission}
                ],
                "network": {{ "allowedHosts": ["api.example.com"] }}
            }}"#
        )
    }

    fn network_request(url: &str, with_auth: bool) -> AddonNetworkRequest {
        AddonNetworkRequest {
            url: url.to_string(),
            method: Some("GET".to_string()),
            headers: None,
            body: None,
            auth: with_auth.then(|| AddonNetworkAuth {
                auth_type: "bearer".to_string(),
                secret_key: "api-token".to_string(),
            }),
            timeout_secs: None,
            injected_authorization: with_auth.then(|| "Bearer secret-token".to_string()),
        }
    }

    #[tokio::test]
    async fn test_network_request_for_unknown_addon_is_not_found() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_dev_network_unknown");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let service = test_addon_service(&temp_dir);
        let result = service
            .addon_network_request(
                "network-addon",
                network_request("https://api.example.com/v1", false),
            )
            .await;

        assert_eq!(result.err().as_deref(), Some("Addon not found"));

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_dev_manifest_enforces_declared_hosts() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_dev_network_hosts");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let service = test_addon_service(&temp_dir);
        service
            .register_dev_addon_manifest(&dev_network_manifest("network-addon", false))
            .expect("dev manifest should register");
        let result = service
            .addon_network_request(
                "network-addon",
                network_request("https://other.example.com/v1", false),
            )
            .await;

        assert!(result
            .err()
            .unwrap_or_default()
            .contains("'other.example.com' is not approved"));

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_dev_manifest_network_auth_requires_secrets_use_permission() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_dev_network_auth");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let service = test_addon_service(&temp_dir);
        service
            .register_dev_addon_manifest(&dev_network_manifest("network-addon", false))
            .expect("dev manifest should register");
        let result = service
            .addon_network_request(
                "network-addon",
                network_request("https://api.example.com/v1", true),
            )
            .await;

        assert!(result
            .err()
            .unwrap_or_default()
            .contains("not allowed to use network auth"));

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_dev_manifest_accepts_source_form_secrets_use_permission() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_dev_network_source_form");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let service = test_addon_service(&temp_dir);
        service
            .register_dev_addon_manifest(&dev_network_manifest("network-addon", true))
            .expect("dev manifest should register");
        // Passing the auth check means `"functions": ["use"]` was honored; the
        // undeclared host then stops the request before any network I/O.
        let result = service
            .addon_network_request(
                "network-addon",
                network_request("https://other.example.com/v1", true),
            )
            .await;

        assert!(result
            .err()
            .unwrap_or_default()
            .contains("'other.example.com' is not approved"));

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_dev_manifest_takes_precedence_over_installed_addon() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_dev_network_precedence");
        if temp_dir.exists() {
            std::fs::remove_dir_all(&temp_dir).ok();
        }

        let addon_dir = temp_dir.join("addons").join("network-addon");
        std::fs::create_dir_all(&addon_dir).expect("addon dir should be created");
        std::fs::write(
            addon_dir.join("manifest.json"),
            r#"{
                "id":"network-addon",
                "name":"Network Addon",
                "version":"1.0.0",
                "main":"addon.js",
                "enabled": true,
                "permissions": [
                    {
                        "category":"network",
                        "purpose":"Network access",
                        "functions":[{"name":"request","isDeclared":true,"isDetected":false}]
                    },
                    {
                        "category":"secrets",
                        "purpose":"Secrets access",
                        "functions":[{"name":"use","isDeclared":true,"isDetected":false}]
                    }
                ],
                "network": {
                    "allowedHosts": ["api.example.com"],
                    "approvedHosts": ["api.example.com"]
                }
            }"#,
        )
        .expect("manifest should be written");
        std::fs::write(addon_dir.join("addon.js"), "console.log('ok');")
            .expect("addon should be written");

        let service = test_addon_service(&temp_dir);
        service
            .register_dev_addon_manifest(&dev_network_manifest("network-addon", false))
            .expect("dev manifest should register");
        let result = service
            .addon_network_request(
                "network-addon",
                network_request("https://api.example.com/v1", true),
            )
            .await;

        assert!(result
            .err()
            .unwrap_or_default()
            .contains("not allowed to use network auth"));

        service
            .unregister_dev_addon_manifest("network-addon")
            .expect("dev manifest should unregister");
        // The installed copy permits secrets.use; its host approval now applies again.
        let result = service
            .addon_network_request(
                "network-addon",
                network_request("https://other.example.com/v1", true),
            )
            .await;
        assert!(result
            .err()
            .unwrap_or_default()
            .contains("'other.example.com' is not approved"));

        service.toggle_addon("network-addon", false).unwrap();
        let result = service
            .addon_network_request(
                "network-addon",
                network_request("https://api.example.com/v1", false),
            )
            .await;
        assert_eq!(result.err().as_deref(), Some("Addon is disabled"));

        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[tokio::test]
    async fn test_unregister_dev_manifest_restores_unknown_addon_rejection() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_dev_network_unregister");
        let service = test_addon_service(&temp_dir);
        service
            .register_dev_addon_manifest(&dev_network_manifest("network-addon", false))
            .unwrap();
        service
            .unregister_dev_addon_manifest("network-addon")
            .unwrap();
        service
            .unregister_dev_addon_manifest("network-addon")
            .unwrap();
        assert!(service.unregister_dev_addon_manifest("../escape").is_err());
        let result = service
            .addon_network_request(
                "network-addon",
                network_request("https://api.example.com/v1", false),
            )
            .await;
        assert_eq!(result.err().as_deref(), Some("Addon not found"));
        std::fs::remove_dir_all(&temp_dir).ok();
    }

    #[test]
    fn test_register_dev_addon_manifest_rejects_invalid_id() {
        let temp_dir = env::temp_dir().join("wealthfolio_test_dev_network_invalid_id");
        let service = test_addon_service(&temp_dir);

        assert!(service
            .register_dev_addon_manifest(&dev_network_manifest("../escape", false))
            .is_err());
    }
}

/// Update checks of community add-ons, against a local server that stands in
/// for both the add-on store and GitHub.
#[cfg(test)]
mod update_check_tests {
    use super::*;
    use crate::addons::addon_traits::AddonServiceTrait;
    use crate::addons::github_releases::{ADDON_NO_RELEASE, ADDON_RELEASE_CHECK_FAILED};
    use crate::addons::storage_repository::InMemoryAddonStorageRepository;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const REPOSITORY: &str = "https://github.com/someone/my-addon";

    /// Answers each request with the first route whose path starts the request
    /// path, or 404, and records every request head.
    struct FakeServer {
        base_url: String,
        requests: Arc<Mutex<Vec<String>>>,
    }

    impl FakeServer {
        async fn start(routes: Vec<(&str, String)>) -> Self {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base_url = format!("http://{}", listener.local_addr().unwrap());
            let requests = Arc::new(Mutex::new(Vec::new()));
            let recorded = Arc::clone(&requests);
            let routes: Vec<(String, String)> = routes
                .into_iter()
                .map(|(path, response)| {
                    (path.to_string(), response.replace("{base_url}", &base_url))
                })
                .collect();
            tokio::spawn(async move {
                while let Ok((mut socket, _)) = listener.accept().await {
                    let mut head = Vec::new();
                    let mut buffer = [0; 1024];
                    while !head.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                        match socket.read(&mut buffer).await {
                            Ok(count) if count > 0 => head.extend_from_slice(&buffer[..count]),
                            _ => break,
                        }
                    }
                    let head = String::from_utf8_lossy(&head).into_owned();
                    let path = head.split(' ').nth(1).unwrap_or_default().to_string();
                    recorded.lock().unwrap().push(head);
                    let response = routes
                        .iter()
                        .find(|(route, _)| path.starts_with(route.as_str()))
                        .map(|(_, response)| response.clone())
                        .unwrap_or_else(|| http("404 Not Found", "", "{}"));
                    let response = if path.starts_with("/store/") {
                        if path.contains("addonId=slow") {
                            tokio::time::sleep(Duration::from_millis(300)).await;
                        }
                        store_answer(&path, &response)
                    } else {
                        response
                    };
                    if response == NEVER {
                        // Keep the connection open without answering.
                        tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_secs(30)).await;
                            drop(socket);
                        });
                        continue;
                    }
                    let _ = socket.write_all(response.as_bytes()).await;
                }
            });
            Self { base_url, requests }
        }

        fn github_requests(&self) -> Vec<String> {
            let requests = self.requests.lock().unwrap();
            requests
                .iter()
                .filter(|head| head.starts_with("GET /github/"))
                .cloned()
                .collect()
        }
    }

    const NEVER: &str = "never";

    fn http(status: &str, headers: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn release(tag: &str) -> String {
        http(
            "200 OK",
            "",
            &format!(
                r#"{{"tag_name":"{tag}","draft":false,"prerelease":false,
                    "published_at":"2026-12-10T21:00:51Z",
                    "html_url":"https://evil.example/phishing",
                    "body":"<script>alert(1)</script> [click](https://evil.example)"}}"#
            ),
        )
    }

    /// The store names the add-on it was asked about.
    fn store_answer(path: &str, body: &str) -> String {
        let query = path.split_once("addonId=").unwrap().1;
        let addon_id = query.split('&').next().unwrap();
        http("200 OK", "", &body.replace("{addon_id}", addon_id))
    }

    /// The store's answer for an add-on it does not list.
    fn store_unknown() -> String {
        r#"{"addonId":"{addon_id}","updateInfo":{"currentVersion":"1.0.0","latestVersion":"1.0.0",
            "updateAvailable":false},"error":"Addon {addon_id} not found"}"#
            .to_string()
    }

    fn store_update() -> String {
        r#"{"addonId":"{addon_id}","updateInfo":{"currentVersion":"1.0.0","latestVersion":"3.8.0",
            "updateAvailable":true,"downloadUrl":"https://addons.wealthfolio.app/official.zip",
            "releaseUrl":"https://evil.example/from-the-store"}}"#
            .to_string()
    }

    fn package(id: &str, version: &str, repository: Option<&str>, extra: &str) -> Vec<u8> {
        let repository = repository
            .map(|repository| format!(r#""repository":"{repository}","#))
            .unwrap_or_default();
        let manifest = format!(
            r#"{{{repository}{extra}"id":"{id}","name":"{id}","version":"{version}","main":"addon.js"}}"#
        );
        build_test_addon_zip(&[("manifest.json", &manifest), ("addon.js", "void 0;")])
    }

    struct Fixture {
        service: AddonService,
        server: FakeServer,
        _root: tempfile::TempDir,
    }

    impl Fixture {
        async fn new(routes: Vec<(&str, String)>) -> Self {
            let mut routes = routes;
            routes.push(("/store/", store_unknown()));
            let server = FakeServer::start(routes).await;
            let github = format!("{}/github", server.base_url);
            Self::with_github(server, &github)
        }

        fn with_github(server: FakeServer, github: &str) -> Self {
            let root = tempfile::tempdir().unwrap();
            let service = AddonService::new(
                root.path(),
                "test-instance",
                Arc::new(InMemoryAddonStorageRepository::default()),
            )
            .with_update_sources(
                &format!("{}/store", server.base_url),
                github,
                Duration::from_millis(300),
            );
            Self {
                service,
                server,
                _root: root,
            }
        }

        async fn install(&self, zip: Vec<u8>) -> AddonManifest {
            self.service
                .install_addon_zip(zip, true, vec![])
                .await
                .unwrap()
        }

        /// Installs version 1.1.0 of an add-on and turns its update check on.
        async fn install_checked(&self, id: &str, repository: &str) {
            self.install(package(id, "1.1.0", Some(repository), ""))
                .await;
            self.service.set_addon_update_check(id, true).unwrap();
        }

        async fn check(&self, id: &str) -> AddonUpdateCheckResult {
            let results = self.service.check_all_addon_updates().await.unwrap();
            results
                .into_iter()
                .find(|result| result.addon_id == id)
                .unwrap()
        }

        fn is_checked(&self, id: &str) -> bool {
            self.service
                .list_installed_addons()
                .unwrap()
                .into_iter()
                .find(|addon| addon.metadata.id == id)
                .unwrap()
                .metadata
                .update_check_enabled
                == Some(true)
        }
    }

    async fn check_against(response: String) -> (AddonUpdateCheckResult, usize) {
        let fixture = Fixture::new(vec![("/github/", response)]).await;
        fixture.install_checked("my-addon", REPOSITORY).await;
        let result = fixture.check("my-addon").await;
        (result, fixture.server.github_requests().len())
    }

    #[tokio::test]
    async fn github_is_never_called_while_the_switch_is_off() {
        let fixture = Fixture::new(vec![("/github/", release("v9.0.0"))]).await;
        fixture
            .install(package("my-addon", "1.1.0", Some(REPOSITORY), ""))
            .await;

        let result = fixture.check("my-addon").await;
        assert!(!result.update_info.update_available);
        assert_eq!(result.error.as_deref(), Some("Addon my-addon not found"));
        fixture
            .service
            .check_addon_update("my-addon")
            .await
            .unwrap();

        // Turning it off again stops the calls too.
        fixture
            .service
            .set_addon_update_check("my-addon", true)
            .unwrap();
        fixture
            .service
            .set_addon_update_check("my-addon", false)
            .unwrap();
        fixture.check("my-addon").await;

        assert_eq!(fixture.server.github_requests(), Vec::<String>::new());
    }

    #[tokio::test]
    async fn turning_the_switch_off_during_a_check_stops_the_github_call() {
        let fixture = Fixture::new(vec![("/github/", release("v9.0.0"))]).await;
        fixture.install_checked("slow", REPOSITORY).await;
        let turn_off = async {
            while fixture.server.requests.lock().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            fixture
                .service
                .set_addon_update_check("slow", false)
                .unwrap();
        };
        let (result, ()) = tokio::join!(fixture.check("slow"), turn_off);
        assert!(!result.update_info.update_available);
        assert_eq!(fixture.server.github_requests(), Vec::<String>::new());
    }

    #[tokio::test]
    async fn a_newer_release_is_announced_with_a_link_to_its_page() {
        for tag in ["v1.2.0", "1.2.0"] {
            let (result, requests) = check_against(release(tag)).await;
            assert_eq!(requests, 1);
            assert_eq!(result.addon_id, "my-addon");
            assert_eq!(result.error, None);
            let info = result.update_info;
            assert!(info.update_available);
            assert_eq!(info.current_version, "1.1.0");
            assert_eq!(info.latest_version, "1.2.0");
            assert_eq!(
                info.release_url,
                Some(format!("{REPOSITORY}/releases/tag/{tag}"))
            );
            assert_eq!(
                info.release_date.as_deref(),
                Some("2026-12-10T21:00:51+00:00")
            );
            // Nothing to install from, and none of the author's text or links.
            assert_eq!(info.download_url, None);
            assert_eq!(info.release_notes, None);
            assert_eq!(info.changelog_url, None);
        }
    }

    #[tokio::test]
    async fn the_request_names_only_the_repository() {
        let fixture = Fixture::new(vec![("/github/", release("v1.2.0"))]).await;
        fixture.install_checked("my-addon", REPOSITORY).await;
        fixture
            .install(package("private-addon", "4.5.6", None, ""))
            .await;
        fixture.check("my-addon").await;

        let requests = fixture.server.github_requests();
        assert_eq!(requests.len(), 1);
        let head = requests[0].to_ascii_lowercase();
        assert!(head.starts_with("get /github/repos/someone/my-addon/releases/latest http/1.1"));
        assert!(head.contains("user-agent: wealthfolio\r\n"));
        assert!(!head.contains("private-addon"));
        assert!(!head.contains("1.1.0"));
        assert!(!head.contains("x-app-version"));
        assert!(!head.contains("cookie"));
    }

    #[tokio::test]
    async fn the_same_or_an_older_release_is_not_an_update() {
        for tag in ["v1.1.0", "1.1.0", "v1.1.0+rebuild", "v1.0.9", "0.9.0"] {
            let (result, _) = check_against(release(tag)).await;
            assert!(!result.update_info.update_available, "{tag}");
            assert_eq!(result.error, None, "{tag}");
        }
    }

    #[tokio::test]
    async fn versions_are_compared_as_numbers_and_past_a_pre_release() {
        let fixture = Fixture::new(vec![("/github/", release("v1.10.0"))]).await;
        for (id, version) in [("nine", "1.9.0"), ("beta", "1.10.0-beta.2")] {
            fixture
                .install(package(id, version, Some(REPOSITORY), ""))
                .await;
            fixture.service.set_addon_update_check(id, true).unwrap();
            let result = fixture.check(id).await;
            assert!(result.update_info.update_available, "{version}");
        }
    }

    #[tokio::test]
    async fn drafts_pre_releases_and_other_tags_are_ignored() {
        let flagged = |draft: bool, prerelease: bool| {
            http(
                "200 OK",
                "",
                &format!(r#"{{"tag_name":"v2.0.0","draft":{draft},"prerelease":{prerelease}}}"#),
            )
        };
        for response in [
            flagged(true, false),
            flagged(false, true),
            release("v2.0.0-beta.1"),
            release("nightly"),
            release("my-addon-v2.0.0"),
            release("v2"),
        ] {
            let (result, _) = check_against(response.clone()).await;
            assert!(!result.update_info.update_available, "{response}");
            assert_eq!(result.error.as_deref(), Some(ADDON_NO_RELEASE));
        }
    }

    #[tokio::test]
    async fn a_repository_without_a_release_is_reported_and_remembered() {
        let fixture = Fixture::new(vec![]).await;
        fixture.install_checked("my-addon", REPOSITORY).await;
        for _ in 0..2 {
            let result = fixture.check("my-addon").await;
            assert_eq!(result.error.as_deref(), Some(ADDON_NO_RELEASE));
        }
        assert_eq!(fixture.server.github_requests().len(), 1);
    }

    #[tokio::test]
    async fn a_moved_repository_is_not_followed() {
        let moved = http(
            "301 Moved Permanently",
            "Location: {base_url}/github/repositories/1/releases/latest\r\n",
            "{}",
        );
        let fixture = Fixture::new(vec![
            ("/github/repos/", moved),
            ("/github/repositories/", release("v9.0.0")),
        ])
        .await;
        fixture.install_checked("my-addon", REPOSITORY).await;

        let result = fixture.check("my-addon").await;
        assert!(!result.update_info.update_available);
        assert_eq!(result.error.as_deref(), Some(ADDON_NO_RELEASE));
        assert_eq!(fixture.server.github_requests().len(), 1);
    }

    #[tokio::test]
    async fn a_release_is_read_once_for_repeated_checks() {
        let fixture = Fixture::new(vec![("/github/", release("v1.2.0"))]).await;
        fixture.install_checked("my-addon", REPOSITORY).await;
        for _ in 0..3 {
            assert!(fixture.check("my-addon").await.update_info.update_available);
        }
        assert_eq!(fixture.server.github_requests().len(), 1);

        // The cache keeps the release, not the verdict: once 1.2.0 is
        // installed, the same answer is no longer an update.
        fixture
            .install(package("my-addon", "1.2.0", Some(REPOSITORY), ""))
            .await;
        assert!(!fixture.check("my-addon").await.update_info.update_available);
        assert_eq!(fixture.server.github_requests().len(), 1);
    }

    #[tokio::test]
    async fn the_rate_limit_stops_every_github_call_until_it_resets() {
        let reset = chrono::Utc::now().timestamp() + 1800;
        let limited = http(
            "403 Forbidden",
            &format!("X-RateLimit-Remaining: 0\r\nX-RateLimit-Reset: {reset}\r\n"),
            r#"{"message":"API rate limit exceeded"}"#,
        );
        let fixture = Fixture::new(vec![("/github/", limited)]).await;
        fixture.install_checked("first", REPOSITORY).await;
        let result = fixture.check("first").await;
        assert_eq!(result.error.as_deref(), Some(ADDON_RELEASE_CHECK_FAILED));

        fixture
            .install_checked("second", "https://github.com/someone/else")
            .await;
        let result = fixture.check("second").await;
        assert_eq!(result.error.as_deref(), Some(ADDON_RELEASE_CHECK_FAILED));
        assert_eq!(fixture.server.github_requests().len(), 1);
    }

    #[tokio::test]
    async fn a_failing_github_leaves_the_other_add_ons_alone() {
        // Offline (nothing listens), an answer that never comes, a server
        // error, a body that isn't a release and one that is too large.
        let closed = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}", listener.local_addr().unwrap())
        };
        let oversized = http(
            "200 OK",
            "",
            &format!(
                r#"{{"tag_name":"v9.0.0","body":"{}"}}"#,
                "x".repeat(2 * 1024 * 1024)
            ),
        );
        for (github, response) in [
            (Some(closed), String::new()),
            (None, NEVER.to_string()),
            (None, http("500 Internal Server Error", "", "oops")),
            (None, http("200 OK", "", "<html>captive portal</html>")),
            (None, oversized),
        ] {
            let server = FakeServer::start(vec![
                ("/github/", response),
                ("/store/update-check?addonId=official", store_update()),
                ("/store/", store_unknown()),
            ])
            .await;
            let github = github.unwrap_or_else(|| format!("{}/github", server.base_url));
            let fixture = Fixture::with_github(server, &github);
            fixture.install_checked("my-addon", REPOSITORY).await;
            fixture
                .install(package("official", "1.0.0", None, ""))
                .await;

            let failed = fixture.check("my-addon").await;
            assert_eq!(failed.error.as_deref(), Some(ADDON_RELEASE_CHECK_FAILED));
            assert!(!failed.update_info.update_available);
            let official = fixture.check("official").await;
            assert!(official.update_info.update_available);
            assert_eq!(official.error, None);
        }
    }

    #[tokio::test]
    async fn an_unreachable_github_costs_one_timeout_however_many_add_ons() {
        let fixture = Fixture::new(vec![("/github/", NEVER.to_string())]).await;
        for index in 0..12 {
            fixture
                .install_checked(
                    &format!("addon-{index}"),
                    &format!("https://github.com/someone/addon-{index}"),
                )
                .await;
        }
        let started = std::time::Instant::now();
        let results = fixture.service.check_all_addon_updates().await.unwrap();
        // The fixture's timeout is 300 ms: one after the other would take 3.6 s.
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(results.len(), 12);
        assert!(results
            .iter()
            .all(|result| result.error.as_deref() == Some(ADDON_RELEASE_CHECK_FAILED)));
        assert_eq!(fixture.server.github_requests().len(), 12);
    }

    #[tokio::test]
    async fn a_store_update_wins_and_never_carries_a_release_link() {
        let fixture = Fixture::new(vec![
            ("/github/", release("v9.0.0")),
            ("/store/update-check?addonId=official", store_update()),
        ])
        .await;
        fixture.install_checked("official", REPOSITORY).await;

        for result in [
            fixture.check("official").await,
            fixture
                .service
                .check_addon_update("official")
                .await
                .unwrap(),
        ] {
            assert_eq!(result.update_info.latest_version, "3.8.0");
            assert!(result.update_info.download_url.is_some());
            assert_eq!(result.update_info.release_url, None);
        }
        assert_eq!(fixture.server.github_requests().len(), 0);
    }

    #[tokio::test]
    async fn the_switch_needs_a_github_repository() {
        let fixture = Fixture::new(vec![]).await;
        for (id, repository) in [
            ("none", None),
            ("gitlab", Some("https://gitlab.com/someone/my-addon")),
            ("page", Some("https://github.com/someone")),
        ] {
            fixture.install(package(id, "1.0.0", repository, "")).await;
            assert!(fixture.service.set_addon_update_check(id, true).is_err());
            assert!(!fixture.is_checked(id));
            assert!(fixture.service.set_addon_update_check(id, false).is_ok());
        }
        fixture
            .install(package("good", "1.0.0", Some(REPOSITORY), ""))
            .await;
        let listed: Vec<_> = fixture
            .service
            .list_installed_addons()
            .unwrap()
            .into_iter()
            .filter_map(|addon| Some((addon.metadata.id, addon.update_check_repository?)))
            .collect();
        assert_eq!(
            listed,
            vec![("good".to_string(), "someone/my-addon".to_string())]
        );
    }

    #[tokio::test]
    async fn a_package_cannot_turn_the_switch_on() {
        let fixture = Fixture::new(vec![]).await;
        let zip = package(
            "my-addon",
            "1.0.0",
            Some(REPOSITORY),
            r#""updateCheckEnabled":true,"#,
        );
        let extracted = fixture.service.extract_addon_zip(zip.clone()).unwrap();
        assert_eq!(extracted.metadata.update_check_enabled, None);
        let installed = fixture.install(zip.clone()).await;
        assert_eq!(installed.update_check_enabled, None);
        assert!(!fixture.is_checked("my-addon"));

        save_addon_to_staging("my-addon", fixture._root.path(), &zip).unwrap();
        fixture
            .service
            .install_addon_from_staging("my-addon", true, vec![])
            .await
            .unwrap();
        assert!(!fixture.is_checked("my-addon"));
    }

    #[tokio::test]
    async fn the_choice_survives_a_reinstall_from_the_same_repository_only() {
        let fixture = Fixture::new(vec![]).await;
        fixture.install_checked("my-addon", REPOSITORY).await;

        // Other settings rewrite the manifest and keep it.
        fixture.service.toggle_addon("my-addon", false).unwrap();
        fixture
            .service
            .update_addon_network_approvals("my-addon", vec![])
            .unwrap();
        assert!(fixture.is_checked("my-addon"));

        // A new package keeps it, however it writes the same address, and the
        // manifest handed back to the caller says so.
        for same in [
            REPOSITORY,
            "https://github.com/Someone/My-Addon",
            "https://github.com/someone/my-addon/",
            "https://github.com/someone/my-addon.git",
        ] {
            let zip = package(
                "my-addon",
                "1.2.0",
                Some(same),
                r#""updateCheckEnabled":false,"#,
            );
            let installed = fixture.install(zip.clone()).await;
            assert_eq!(installed.update_check_enabled, Some(true), "{same}");
            save_addon_to_staging("my-addon", fixture._root.path(), &zip).unwrap();
            fixture
                .service
                .install_addon_from_staging("my-addon", true, vec![])
                .await
                .unwrap();
            assert!(fixture.is_checked("my-addon"), "{same}");
        }

        // Another repository, or none, turns it off for good.
        for other in [Some("https://github.com/another/my-addon"), None] {
            fixture.install_checked("my-addon", REPOSITORY).await;
            fixture
                .install(package("my-addon", "1.3.0", other, ""))
                .await;
            assert!(!fixture.is_checked("my-addon"), "{other:?}");
            fixture
                .install(package("my-addon", "1.4.0", Some(REPOSITORY), ""))
                .await;
            assert!(!fixture.is_checked("my-addon"), "{other:?}");
        }

        // So does removing the add-on.
        fixture.install_checked("my-addon", REPOSITORY).await;
        fixture.service.uninstall_addon("my-addon").await.unwrap();
        fixture
            .install(package("my-addon", "1.2.0", Some(REPOSITORY), ""))
            .await;
        assert!(!fixture.is_checked("my-addon"));
    }
}
