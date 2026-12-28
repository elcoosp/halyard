//! The Blood release-tag grammar (M8 ADR-0064): one repository-level
//! `v{version}` tag releases the whole repository.
//!
//! Blood has no registry: the documented publish flow is *"push it to
//! Git and tag it (`git tag v0.1.0 && git push --tags`). Others add
//! `github:owner/mylib@v0.1.0`, with `--path` for a folder in a bigger
//! repository."* A workspace member in a subdirectory is consumed
//! through the same repository tag plus `--path` — there is no subdir
//! tag grammar (unlike Go modules), so every Blood package renders the
//! repository-root `v{version}` template.

use halyard_core::package::TagTemplate;

/// The repository-level Blood tag template: `v{version}` for every
/// workspace member (ADR-0064).
///
/// # Panics
///
/// Never: the built string always carries one `{version}` placeholder
/// and no other braces, so [`TagTemplate::parse`] cannot fail. The
/// impossible `Err` arm falls back to the workspace's independent
/// default instead of panicking (the restriction lints forbid a panic
/// outside tests).
#[must_use]
pub fn template() -> TagTemplate {
    TagTemplate::parse("v{version}").unwrap_or_else(|_| TagTemplate::independent_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_repository_tag_template_renders_v_version() {
        let template = template();
        assert_eq!(template.as_str(), "v{version}");
        assert_eq!(
            template.render("glotte", &"0.5.0".parse().unwrap(), "blood"),
            "v0.5.0"
        );
        assert_eq!(
            template.render("coag.campaign", &"0.1.0".parse().unwrap(), "blood"),
            "v0.1.0",
            "a subdirectory member still rides the repository-root tag"
        );
    }
}
