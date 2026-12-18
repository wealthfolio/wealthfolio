//! Importing a taxonomy file into an existing taxonomy merges it by key: matched
//! categories take the file's name, colour and description and keep their place,
//! unmatched ones are added under their parent in the file, and nothing is deleted.
#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
mod common;

use std::sync::Arc;
use wealthfolio_core::taxonomies::{
    Category, CategoryJson, NewCategory, TaxonomyJson, TaxonomyRepositoryTrait, TaxonomyService,
    TaxonomyServiceTrait,
};
use wealthfolio_storage_sqlite::{db, taxonomies::TaxonomyRepository};

struct Fixture {
    service: TaxonomyService,
    repo: Arc<TaxonomyRepository>,
    _dir: common::TestDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = common::TestDir::new();
        let access = db::DbAccess::plaintext(dir.path().join("app.db").to_str().unwrap());
        access.prepare().unwrap();
        access.run_migrations().unwrap();
        let pool = access.create_pool().unwrap();
        let writer = db::write_actor::spawn_writer((*pool).clone()).unwrap();
        let repo = Arc::new(TaxonomyRepository::new(pool, writer));
        Self {
            service: TaxonomyService::new(repo.clone()),
            repo,
            _dir: dir,
        }
    }

    fn categories(&self, taxonomy_id: &str) -> Vec<Category> {
        let mut categories = self
            .service
            .get_taxonomy(taxonomy_id)
            .unwrap()
            .unwrap()
            .categories;
        categories.sort_by(|a, b| a.id.cmp(&b.id));
        categories
    }

    fn export(&self, taxonomy_id: &str) -> TaxonomyJson {
        serde_json::from_str(&self.service.export_taxonomy_json(taxonomy_id).unwrap()).unwrap()
    }
}

fn find<'a>(categories: &'a mut [CategoryJson], key: &str) -> Option<&'a mut CategoryJson> {
    for category in categories {
        if category.key == key {
            return Some(category);
        }
        if let Some(found) = find(&mut category.children, key) {
            return Some(found);
        }
    }
    None
}

fn file_category(key: &str, children: Vec<CategoryJson>) -> CategoryJson {
    CategoryJson {
        name: key.to_string(),
        key: key.to_string(),
        color: "#808080".to_string(),
        description: None,
        children,
    }
}

#[tokio::test]
async fn an_exported_taxonomy_imports_back_into_itself_unchanged() {
    let fixture = Fixture::new();
    fixture
        .service
        .create_category(NewCategory {
            taxonomy_id: "regions".into(),
            parent_id: Some("R4010".into()),
            name: "Maghreb".into(),
            key: "maghreb".into(),
            color: "#808080".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let before = fixture.categories("regions");
    let file = serde_json::to_string(&fixture.export("regions")).unwrap();

    fixture
        .service
        .merge_taxonomy_json("regions", &file)
        .await
        .unwrap();

    let after = fixture.categories("regions");
    let ids_names = |categories: &[Category]| {
        categories
            .iter()
            .map(|c| (c.id.clone(), c.parent_id.clone(), c.name.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(ids_names(&after), ids_names(&before));
}

#[tokio::test]
async fn a_merge_adds_new_categories_and_updates_matched_ones_in_place() {
    let fixture = Fixture::new();
    let mut file = fixture.export("regions");
    // A new sub-category under a seeded region, with a child of its own.
    find(&mut file.categories, "R40")
        .unwrap()
        .children
        .push(file_category(
            "sahel",
            vec![file_category("sahel_west", vec![])],
        ));
    // A matched seeded country, renamed and recoloured in the file, and listed
    // under another parent there: it keeps its own place.
    let algeria = find(&mut file.categories, "country_DZ").unwrap();
    algeria.name = "Algérie".to_string();
    algeria.color = "#123456".to_string();

    fixture
        .service
        .merge_taxonomy_json("regions", &serde_json::to_string(&file).unwrap())
        .await
        .unwrap();

    let categories = fixture.categories("regions");
    let by_key = |key: &str| categories.iter().find(|c| c.key == key).unwrap();
    let sahel = by_key("sahel");
    assert_eq!(sahel.parent_id.as_deref(), Some("R40"));
    assert!(wealthfolio_core::taxonomies::is_user_category_id(&sahel.id));
    assert_eq!(
        by_key("sahel_west").parent_id.as_deref(),
        Some(sahel.id.as_str())
    );
    let algeria = by_key("country_DZ");
    assert_eq!(algeria.id, "country_DZ");
    assert_eq!(algeria.name, "Algérie");
    assert_eq!(algeria.color, "#123456");
    assert_eq!(algeria.parent_id.as_deref(), Some("R4010"));
}

#[tokio::test]
async fn a_merge_never_deletes_and_never_moves_a_matched_category() {
    let fixture = Fixture::new();
    let before = fixture.categories("regions");
    // A file holding one seeded region, with a seeded country moved under it.
    let file = TaxonomyJson {
        name: "Regions".to_string(),
        color: "#000000".to_string(),
        categories: vec![file_category(
            "R40",
            vec![file_category("country_FR", vec![])],
        )],
        instruments: Vec::new(),
    };

    fixture
        .service
        .merge_taxonomy_json("regions", &serde_json::to_string(&file).unwrap())
        .await
        .unwrap();

    let after = fixture.categories("regions");
    assert_eq!(after.len(), before.len());
    let france = after.iter().find(|c| c.id == "country_FR").unwrap();
    let france_before = before.iter().find(|c| c.id == "country_FR").unwrap();
    assert_eq!(france.parent_id, france_before.parent_id);
}

#[tokio::test]
async fn a_repeated_key_refuses_the_whole_import() {
    let fixture = Fixture::new();
    let before = fixture.categories("custom_groups");
    let file = TaxonomyJson {
        name: "Groups".to_string(),
        color: "#000000".to_string(),
        categories: vec![
            file_category("metals", vec![file_category("gold", vec![])]),
            file_category("miners", vec![file_category("gold", vec![])]),
        ],
        instruments: Vec::new(),
    };

    let error = fixture
        .service
        .merge_taxonomy_json("custom_groups", &serde_json::to_string(&file).unwrap())
        .await
        .unwrap_err();

    assert!(error.to_string().contains("gold"), "{error}");
    assert_eq!(fixture.categories("custom_groups").len(), before.len());
}

#[tokio::test]
async fn a_merge_builds_a_nested_tree_in_custom_groups() {
    let fixture = Fixture::new();
    let file = TaxonomyJson {
        name: "Groups".to_string(),
        color: "#000000".to_string(),
        categories: vec![file_category(
            "commodities",
            vec![file_category("metals", vec![file_category("gold", vec![])])],
        )],
        instruments: Vec::new(),
    };

    fixture
        .service
        .merge_taxonomy_json("custom_groups", &serde_json::to_string(&file).unwrap())
        .await
        .unwrap();

    let categories = fixture.categories("custom_groups");
    let by_key = |key: &str| categories.iter().find(|c| c.key == key).unwrap();
    assert_eq!(by_key("commodities").parent_id, None);
    assert_eq!(
        by_key("metals").parent_id.as_deref(),
        Some(by_key("commodities").id.as_str())
    );
    assert_eq!(
        by_key("gold").parent_id.as_deref(),
        Some(by_key("metals").id.as_str())
    );
}

#[tokio::test]
async fn a_spending_taxonomy_does_not_take_an_import() {
    let fixture = Fixture::new();
    let file = TaxonomyJson {
        name: "Spending".to_string(),
        color: "#000000".to_string(),
        categories: vec![file_category("new_spending", vec![])],
        instruments: Vec::new(),
    };

    assert!(fixture
        .service
        .merge_taxonomy_json(
            "spending_categories",
            &serde_json::to_string(&file).unwrap()
        )
        .await
        .is_err());
}

#[tokio::test]
async fn a_key_added_after_the_merge_was_planned_refuses_it() {
    let dir = common::TestDir::new();
    let access = db::DbAccess::plaintext(dir.path().join("app.db").to_str().unwrap());
    access.prepare().unwrap();
    access.run_migrations().unwrap();
    let pool = access.create_pool().unwrap();
    let writer = db::write_actor::spawn_writer((*pool).clone()).unwrap();
    let repo = TaxonomyRepository::new(pool, writer);
    let new_gold = || NewCategory {
        id: Some(uuid::Uuid::new_v4().to_string()),
        taxonomy_id: "custom_groups".into(),
        name: "Gold".into(),
        key: "gold".into(),
        color: "#808080".into(),
        ..Default::default()
    };
    // Another import added the key between planning and applying this one.
    repo.merge_categories("custom_groups", Vec::new(), vec![new_gold()])
        .await
        .unwrap();

    let error = repo
        .merge_categories("custom_groups", Vec::new(), vec![new_gold()])
        .await
        .unwrap_err();

    assert!(error.to_string().contains("changed"), "{error}");
}

#[tokio::test]
async fn a_category_with_an_empty_name_key_or_colour_refuses_the_import() {
    let fixture = Fixture::new();
    for blank in [
        CategoryJson {
            name: " ".into(),
            ..file_category("metals", vec![])
        },
        CategoryJson {
            key: "".into(),
            ..file_category("metals", vec![])
        },
        CategoryJson {
            color: "".into(),
            ..file_category("metals", vec![])
        },
    ] {
        let file = TaxonomyJson {
            name: "Groups".to_string(),
            color: "#000000".to_string(),
            categories: vec![blank],
            instruments: Vec::new(),
        };
        let json = serde_json::to_string(&file).unwrap();

        assert!(fixture
            .service
            .merge_taxonomy_json("custom_groups", &json)
            .await
            .is_err());
        assert!(fixture.service.import_taxonomy_json(&json).await.is_err());
    }
    assert!(fixture.categories("custom_groups").is_empty());
}

#[tokio::test]
async fn a_repeated_key_refuses_an_import_as_a_new_classification_too() {
    let fixture = Fixture::new();
    let taxonomies_before = fixture.service.get_taxonomies().unwrap().len();
    let file = TaxonomyJson {
        name: "Groups".to_string(),
        color: "#000000".to_string(),
        categories: vec![file_category("gold", vec![file_category("gold", vec![])])],
        instruments: Vec::new(),
    };

    let error = fixture
        .service
        .import_taxonomy_json(&serde_json::to_string(&file).unwrap())
        .await
        .unwrap_err();

    assert!(error.to_string().contains("gold"), "{error}");
    assert_eq!(
        fixture.service.get_taxonomies().unwrap().len(),
        taxonomies_before
    );
}

#[tokio::test]
async fn a_matched_category_rekeyed_after_planning_refuses_the_merge() {
    let fixture = Fixture::new();
    let algeria = fixture
        .categories("regions")
        .into_iter()
        .find(|c| c.id == "country_DZ")
        .unwrap();
    // The plan matched the row under a key it no longer has.
    let planned = Category {
        key: "algeria_old".to_string(),
        ..algeria
    };
    let renamed = Category {
        name: "Algérie".to_string(),
        ..planned.clone()
    };

    let error = fixture
        .repo
        .merge_categories("regions", vec![(planned, renamed)], Vec::new())
        .await
        .unwrap_err();

    assert!(
        error.to_string().to_lowercase().contains("changed"),
        "{error}"
    );
    let algeria = fixture
        .categories("regions")
        .into_iter()
        .find(|c| c.id == "country_DZ")
        .unwrap();
    assert_eq!(algeria.name, "Algeria");
}

fn new_group(id: &str, key: &str, parent_id: Option<&str>) -> NewCategory {
    NewCategory {
        id: Some(id.to_string()),
        taxonomy_id: "custom_groups".into(),
        parent_id: parent_id.map(str::to_string),
        name: key.into(),
        key: key.into(),
        color: "#808080".into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn an_unchanged_parent_rekeyed_after_planning_refuses_the_merge() {
    let fixture = Fixture::new();
    let metals_id = uuid::Uuid::new_v4().to_string();
    let metals = fixture
        .repo
        .create_category(new_group(&metals_id, "metals", None))
        .await
        .unwrap();
    // The plan matched `metals` unchanged and put a new `gold` beneath it; then
    // another edit re-keyed it before the merge applied.
    fixture
        .repo
        .update_category(Category {
            key: "miners".to_string(),
            ..metals.clone()
        })
        .await
        .unwrap();
    let gold = new_group(&uuid::Uuid::new_v4().to_string(), "gold", Some(&metals_id));

    let error = fixture
        .repo
        .merge_categories("custom_groups", vec![(metals.clone(), metals)], vec![gold])
        .await
        .unwrap_err();

    assert!(error.to_string().contains("changed"), "{error}");
    assert_eq!(fixture.categories("custom_groups").len(), 1);
}

#[tokio::test]
async fn a_matched_key_another_category_took_after_planning_refuses_the_merge() {
    let fixture = Fixture::new();
    let metals = fixture
        .repo
        .create_category(new_group(&uuid::Uuid::new_v4().to_string(), "metals", None))
        .await
        .unwrap();
    // Custom Groups does not refuse a repeated key, so a second `metals` can
    // arrive between planning the merge and applying it.
    fixture
        .repo
        .create_category(new_group(&uuid::Uuid::new_v4().to_string(), "metals", None))
        .await
        .unwrap();

    let error = fixture
        .repo
        .merge_categories(
            "custom_groups",
            vec![(
                metals.clone(),
                Category {
                    name: "Precious metals".to_string(),
                    ..metals
                },
            )],
            Vec::new(),
        )
        .await
        .unwrap_err();

    assert!(error.to_string().contains("changed"), "{error}");
    assert!(fixture
        .categories("custom_groups")
        .iter()
        .all(|c| c.name == "metals"));
}

#[tokio::test]
async fn a_rename_made_after_planning_is_kept_and_refuses_the_merge() {
    let fixture = Fixture::new();
    let metals = fixture
        .repo
        .create_category(new_group(&uuid::Uuid::new_v4().to_string(), "metals", None))
        .await
        .unwrap();
    // The file leaves `metals` as it was; another tab renames it before the
    // merge applies.
    fixture
        .repo
        .update_category(Category {
            name: "Precious metals".to_string(),
            ..metals.clone()
        })
        .await
        .unwrap();

    let error = fixture
        .repo
        .merge_categories("custom_groups", vec![(metals.clone(), metals)], Vec::new())
        .await
        .unwrap_err();

    assert!(error.to_string().contains("changed"), "{error}");
    assert_eq!(
        fixture.categories("custom_groups")[0].name,
        "Precious metals"
    );
}
