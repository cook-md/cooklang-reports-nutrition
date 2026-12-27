use std::path::PathBuf;

use std::collections::HashMap;

use cooklang_reports_nutrition::plan::{
    build_plan_from_source, build_plan_from_source_with_overrides,
};

fn fixtures_dir() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("tests/fixtures");
    p
}

#[test]
fn build_plan_resolves_recipe_ref_to_ingredients_scaled() {
    let menu = "= Day 1 =\n\nBreakfast:\n\n@./pancakes{2}\n";
    let plan = build_plan_from_source(menu, &fixtures_dir(), None).unwrap();
    let recipe = &plan.days[0].meals[0].recipes[0];
    assert_eq!(recipe.name, "pancakes");
    assert_eq!(recipe.scale, 2.0);
    // Two pancakes' worth, so flour goes 100g -> 200g.
    let flour = recipe
        .ingredients
        .iter()
        .find(|i| i.name == "flour")
        .expect("flour in expanded pancakes");
    let q = flour.quantity.as_ref().expect("flour has quantity");
    assert_eq!(q.value, 200.0);
    assert_eq!(q.unit, "g");
    // plan.all_ingredients aggregates across all meals/recipes.
    let kinds: Vec<&str> = plan
        .all_ingredients
        .iter()
        .map(|i| i.name.as_str())
        .collect();
    assert!(kinds.contains(&"flour"));
    assert!(kinds.contains(&"milk"));
    assert!(kinds.contains(&"eggs"));
}

#[test]
fn build_plan_resolves_subdirectory_recipe_ref() {
    // Real recipe libraries nest recipes (`@./Salads/Caprese{3%servings}`);
    // the reference's directory components must survive into path resolution.
    let menu = "= Day 1 =\n\nDinner:\n\n@./salads/caprese{3%servings}\n";
    let plan = build_plan_from_source(menu, &fixtures_dir(), None).unwrap();
    let recipe = &plan.days[0].meals[0].recipes[0];
    assert_eq!(recipe.name, "caprese");
    assert_eq!(recipe.scale, 3.0);
    let mozzarella = recipe
        .ingredients
        .iter()
        .find(|i| i.name == "mozzarella")
        .expect("mozzarella in expanded caprese");
    let q = mozzarella.quantity.as_ref().expect("mozzarella quantity");
    assert_eq!(q.value, 375.0);
    assert_eq!(q.unit, "g");
    assert!(plan.all_ingredients.iter().any(|i| i.name == "olive oil"));
}

#[test]
fn build_plan_detects_meal_headers_with_inline_bullet_refs() {
    // `Breakfast:\n- @./ref{}` parses to ONE step whose text collapses the
    // newline ("Breakfast: - "); header detection must still split meals.
    let menu = "== Day 1 (2026-03-04) ==\n\nBreakfast:\n- @./pancakes{1}\n\nLunch (12:30):\n- @./salads/caprese{1}\n";
    let plan = build_plan_from_source(menu, &fixtures_dir(), None).unwrap();
    let meals = &plan.days[0].meals;
    assert_eq!(meals.len(), 2, "each header opens its own meal");
    assert_eq!(meals[0].meal_type, "Breakfast");
    assert_eq!(meals[0].recipes[0].name, "pancakes");
    assert_eq!(meals[1].meal_type, "Lunch");
    assert_eq!(meals[1].time.as_deref(), Some("12:30"));
    assert_eq!(meals[1].recipes[0].name, "caprese");
}

#[test]
fn build_plan_includes_loose_menu_ingredients() {
    // Menus mix recipe refs with standalone items (a Snacks section); loose
    // ingredients must land in day + plan totals or the report undercounts.
    let menu = "= Day 1 =\n\nBreakfast:\n\n@./pancakes{1}\n\n= Snacks =\n\n@apples{5}\n@kefir{1%l}\n@cucumber{}(sliced)\n";
    let plan = build_plan_from_source(menu, &fixtures_dir(), None).unwrap();
    let names: Vec<&str> = plan
        .all_ingredients
        .iter()
        .map(|i| i.name.as_str())
        .collect();
    assert!(names.contains(&"flour"), "recipe expansion still works");
    assert!(names.contains(&"apples"));
    assert!(names.contains(&"kefir"));
    let kefir = plan
        .all_ingredients
        .iter()
        .find(|i| i.name == "kefir")
        .unwrap();
    let q = kefir.quantity.as_ref().expect("kefir has quantity");
    assert_eq!(q.value, 1.0);
    assert_eq!(q.unit, "l");
    let cucumber = plan
        .all_ingredients
        .iter()
        .find(|i| i.name == "cucumber")
        .unwrap();
    assert_eq!(cucumber.note.as_deref(), Some("sliced"));
    // Loose items are day-scoped too (the Snacks section is its own day entry).
    let snacks_day = plan
        .days
        .iter()
        .find(|d| !d.ingredients.is_empty() && d.ingredients.iter().any(|i| i.name == "apples"))
        .expect("snacks day");
    assert!(snacks_day.ingredients.iter().any(|i| i.name == "kefir"));
}

#[test]
fn build_plan_records_missing_ref_and_keeps_the_rest() {
    // A dangling reference must not kill the plan — the resolvable recipe
    // still expands and the failure is surfaced in `missing_recipes`.
    let menu = "= Day 1 =\n\nBreakfast:\n\n@./missing{1}\n\nLunch:\n\n@./pancakes{1}\n";
    let plan = build_plan_from_source(menu, &fixtures_dir(), None).unwrap();
    assert_eq!(plan.missing_recipes.len(), 1);
    assert_eq!(plan.missing_recipes[0].name, "missing");
    assert!(plan.missing_recipes[0].error.contains("recipe not found"));
    // The missing recipe contributes no ingredients; pancakes still does.
    assert!(plan.all_ingredients.iter().any(|i| i.name == "flour"));
    assert!(
        plan.days[0].meals[0].recipes[0].ingredients.is_empty(),
        "missing recipe must not gain ingredients"
    );
}

#[test]
fn build_plan_records_recursive_recipe_ref_as_missing() {
    let menu = "= Day 1 =\n\nBreakfast:\n\n@./loop_a{1}\n";
    let plan = build_plan_from_source(menu, &fixtures_dir(), None).unwrap();
    assert_eq!(plan.missing_recipes.len(), 1);
    assert_eq!(plan.missing_recipes[0].name, "loop_a");
    assert!(plan.missing_recipes[0].error.contains("recursive"));
}

/// Mass of an expanded ingredient in grams (the converter may refit g → kg).
fn grams(recipe: &cooklang_reports_nutrition::plan::PlanRecipe, name: &str) -> f64 {
    let q = recipe
        .ingredients
        .iter()
        .find(|i| i.name == name)
        .and_then(|i| i.quantity.as_ref())
        .unwrap_or_else(|| panic!("{name} with quantity"));
    match q.unit.as_str() {
        "kg" => q.value * 1000.0,
        "g" => q.value,
        other => panic!("unexpected unit {other} for {name}"),
    }
}

#[test]
fn build_plan_servings_ref_scales_to_target_servings() {
    // `{3%servings}` asks for 3 servings of a 6-serving recipe: factor 0.5,
    // not a raw ×3 multiplier.
    let menu = "= Day 1 =\n\nDinner:\n\n@./stew{3%servings}\n";
    let plan = build_plan_from_source(menu, &fixtures_dir(), None).unwrap();
    let recipe = &plan.days[0].meals[0].recipes[0];
    assert_eq!(recipe.scale, 0.5);
    let beef = recipe
        .ingredients
        .iter()
        .find(|i| i.name == "beef")
        .expect("beef in expanded stew");
    let q = beef.quantity.as_ref().expect("beef quantity");
    assert_eq!(q.value, 600.0);
    assert_eq!(q.unit, "g");
}

#[test]
fn build_plan_names_recipes_asked_for_by_servings_that_declare_none() {
    // With no `servings:` in the recipe, `{2%servings}` is a raw ×2, the same
    // as in the shopping list. The plan names the recipe, so that a report can
    // say its per-person figures are unknown.
    let plan = |refs: &str| {
        let menu = format!("= Day 1 =\n\nDinner:\n\n{refs}\n");
        build_plan_from_source(&menu, &fixtures_dir(), None).unwrap()
    };

    let named = plan("@./no_servings{2%servings}, @./stew{3%servings}, @./no_servings{1%servings}");
    assert_eq!(named.recipes_without_servings, ["no_servings"]);
    assert_eq!(named.days[0].meals[0].recipes[0].scale, 2.0);

    // A nested recipe counts too; a bare multiplier needs no servings.
    assert_eq!(
        plan("@./no_servings_dinner{2%servings}").recipes_without_servings,
        ["no_servings"]
    );
    assert!(
        plan("@./no_servings{2}")
            .recipes_without_servings
            .is_empty()
    );
}

#[test]
fn build_plan_bare_number_ref_stays_a_multiplier() {
    // `{2}` (no unit) is a plain scaling factor even when the recipe declares
    // servings.
    let menu = "= Day 1 =\n\nDinner:\n\n@./stew{2}\n";
    let plan = build_plan_from_source(menu, &fixtures_dir(), None).unwrap();
    let recipe = &plan.days[0].meals[0].recipes[0];
    assert_eq!(recipe.scale, 2.0);
    assert_eq!(grams(recipe, "beef"), 2400.0);
}

#[test]
fn build_plan_nested_servings_ref_scales_to_target_servings() {
    // stew_dinner (2 servings) pulls in `@./stew{3%servings}`. Asking for 4
    // servings of stew_dinner doubles it → 6 servings of stew → factor 1.0.
    let menu = "= Day 1 =\n\nDinner:\n\n@./stew_dinner{4%servings}\n";
    let plan = build_plan_from_source(menu, &fixtures_dir(), None).unwrap();
    let recipe = &plan.days[0].meals[0].recipes[0];
    assert_eq!(recipe.scale, 2.0);
    assert_eq!(grams(recipe, "beef"), 1200.0);
    let bread = recipe
        .ingredients
        .iter()
        .find(|i| i.name == "bread")
        .unwrap();
    assert_eq!(bread.quantity.as_ref().unwrap().value, 4.0);
}

#[test]
fn build_plan_override_resolves_a_recipe_not_yet_on_disk() {
    // The editor stages a new recipe (not written yet) alongside the plan that
    // references it; the override must stand in for the missing file.
    let menu = "= Day 1 =\n\nDinner:\n\n@./Main Dish/Teriyaki Steak{2}\n";
    let mut overrides = HashMap::new();
    overrides.insert(
        fixtures_dir().join("Main Dish").join("Teriyaki Steak.cook"),
        "Sear @skirt steak{300%g} with @teriyaki sauce{60%ml}.\n".to_string(),
    );
    let plan =
        build_plan_from_source_with_overrides(menu, &fixtures_dir(), None, &overrides).unwrap();
    assert!(
        plan.missing_recipes.is_empty(),
        "{:?}",
        plan.missing_recipes
    );
    let steak = plan.days[0].meals[0].recipes[0]
        .ingredients
        .iter()
        .find(|i| i.name == "skirt steak")
        .expect("staged recipe expanded");
    assert_eq!(steak.quantity.as_ref().unwrap().value, 600.0);
}

#[test]
fn build_plan_override_shadows_the_file_on_disk() {
    // A staged edit of an existing recipe wins over the saved file.
    let menu = "= Day 1 =\n\nBreakfast:\n\n@./pancakes{1}\n";
    let mut overrides = HashMap::new();
    overrides.insert(
        fixtures_dir().join("pancakes.cook"),
        "Mix @oat flour{80%g}.\n".to_string(),
    );
    let plan =
        build_plan_from_source_with_overrides(menu, &fixtures_dir(), None, &overrides).unwrap();
    let names: Vec<&str> = plan
        .all_ingredients
        .iter()
        .map(|i| i.name.as_str())
        .collect();
    assert_eq!(names, vec!["oat flour"]);
}

#[test]
fn build_plan_override_applies_to_nested_refs() {
    // A staged recipe's own nested reference resolves relative to its folder,
    // and may itself be staged.
    let menu = "= Day 1 =\n\nDinner:\n\n@./Mains/Bowl{1}\n";
    let mut overrides = HashMap::new();
    overrides.insert(
        fixtures_dir().join("Mains").join("Bowl.cook"),
        "Top @./Sauce{1} over @rice{150%g}.\n".to_string(),
    );
    overrides.insert(
        fixtures_dir().join("Mains").join("Sauce.cook"),
        "Whisk @tahini{30%g}.\n".to_string(),
    );
    let plan =
        build_plan_from_source_with_overrides(menu, &fixtures_dir(), None, &overrides).unwrap();
    assert!(
        plan.missing_recipes.is_empty(),
        "{:?}",
        plan.missing_recipes
    );
    let names: Vec<&str> = plan
        .all_ingredients
        .iter()
        .map(|i| i.name.as_str())
        .collect();
    assert!(
        names.contains(&"tahini") && names.contains(&"rice"),
        "{names:?}"
    );
}

/// `(value, unit)` of `name` in a staged 4-serving recipe holding `line`,
/// planned for 3 servings (×0.75).
fn planned_quantity(line: &str, name: &str) -> Option<(f64, String)> {
    let base = PathBuf::from("/plan");
    let overrides = HashMap::from([(
        base.join("chilli.cook"),
        format!("---\nservings: 4\n---\n\nAdd {line}.\n"),
    )]);
    let menu = "= Day 1 =\n\nLunch:\n\n@./chilli{3%servings}\n";
    let plan = build_plan_from_source_with_overrides(menu, &base, None, &overrides).unwrap();
    let ing = plan.all_ingredients.iter().find(|i| i.name == name);
    ing.expect("ingredient in plan")
        .quantity
        .as_ref()
        .map(|q| (q.value, q.unit.clone()))
}

#[test]
fn plan_keeps_multipack_quantities_and_scales_them() {
    assert_eq!(
        planned_quantity("@tomatoes{2x400%g tins}", "tomatoes"),
        Some((1.5, "400 g tins".to_string())),
        "2 tins × 0.75, with the tin left in the unit"
    );
    assert_eq!(
        planned_quantity("@kidney beans{1x400%g tin}", "kidney beans"),
        Some((0.75, "400 g tin".to_string()))
    );
    assert_eq!(
        planned_quantity("@tofu{2 x 200%g}", "tofu"),
        Some((300.0, "g".to_string()))
    );
}

#[test]
fn plan_range_quantities_use_the_scaled_lower_bound() {
    assert_eq!(
        planned_quantity("@dark chocolate{2-4%squares}", "dark chocolate"),
        Some((1.5, "squares".to_string()))
    );
}

#[test]
fn plan_locked_quantities_are_not_scaled() {
    assert_eq!(
        planned_quantity("@tomatoes{=400%g}", "tomatoes"),
        Some((400.0, "g".to_string()))
    );
    assert_eq!(
        planned_quantity("@chocolate{=2-4%squares}", "chocolate"),
        Some((2.0, "squares".to_string()))
    );
}

#[test]
fn plan_worded_quantities_match_single_recipe_reports() {
    // No number to scale: `some cups` is 1 cup, as in a single-recipe report.
    assert_eq!(
        planned_quantity("@spinach{some%cups}", "spinach"),
        Some((1.0, "cups".to_string()))
    );
    assert_eq!(
        planned_quantity("@salt{to taste}", "salt"),
        Some((1.0, "pinch".to_string()))
    );
    assert_eq!(planned_quantity("@salt{}", "salt"), None);
}

#[test]
fn plan_keeps_text_quantities_on_loose_menu_items() {
    let menu = "= Day 1 =\n\nSnacks:\n\n@chickpeas{2x400%g tins}\n";
    let plan = build_plan_from_source(menu, &fixtures_dir(), None).unwrap();
    let q = plan.all_ingredients[0].quantity.as_ref().expect("quantity");
    assert_eq!((q.value, q.unit.as_str()), (2.0, "400 g tins"));
}
