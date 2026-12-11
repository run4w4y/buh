mod import_dialog;
mod index;
mod matcher_eval;
pub(crate) mod server;
mod settings_sheet;
mod studio;
mod table;

use domain::RuleBundle;

pub use index::BundlesIndex as BundlesPanel;
pub(crate) use matcher_eval::action_counts;
pub use studio::{BundleDetailPage, BundleNewPage};

pub(crate) fn sorted_bundles(bundles: &[RuleBundle]) -> Vec<RuleBundle> {
    let mut sorted = bundles.to_vec();
    sorted.sort_by(|a, b| a.slug.cmp(&b.slug));
    sorted
}

pub(super) fn duplicate_bundle_copy(source: &RuleBundle, existing: &[RuleBundle]) -> RuleBundle {
    let base_slug = format!("{}-copy", source.slug);
    let mut candidate_slug = base_slug.clone();
    let mut suffix = 2u32;

    while existing.iter().any(|b| b.slug == candidate_slug) {
        candidate_slug = format!("{base_slug}-{suffix}");
        suffix += 1;
    }

    let mut copy = source.clone();
    copy.slug = candidate_slug;
    copy.name = format!("{} (copy)", source.name);
    copy
}

#[cfg(test)]
mod test {
    use super::*;

    fn mk_bundle(slug: &str) -> RuleBundle {
        RuleBundle::builder()
            .slug(slug)
            .name(slug.to_uppercase())
            .build()
    }

    #[test]
    fn duplicate_bundle_copy_generates_unique_slug() {
        let src = mk_bundle("ai-dev");
        let existing = vec![src.clone(), mk_bundle("ai-dev-copy")];
        let copy = duplicate_bundle_copy(&src, &existing);

        assert_eq!(copy.slug, "ai-dev-copy-2");
        assert_eq!(copy.name, "AI-DEV (copy)");
    }
}
