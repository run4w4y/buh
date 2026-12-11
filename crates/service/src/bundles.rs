use domain::RuleBundle;
use domain::validate::validate_slug;
use garde::Validate;
use store_core::Store;
use tracing::instrument;

use crate::{BuhService, ServiceError};

impl<S, C, N, D> BuhService<S, C, N, D>
where
    S: Store,
{
    #[instrument(skip(self), err)]
    pub async fn check_ready(&self) -> Result<(), ServiceError> {
        self.store.ping().await?;

        Ok(())
    }

    #[instrument(skip(self), err)]
    pub async fn list_bundles(&self) -> Result<Vec<RuleBundle>, ServiceError> {
        Ok(self.store.list_bundles().await?)
    }

    #[instrument(skip(self), fields(slug = %slug), err)]
    pub async fn get_bundle(&self, slug: &str) -> Result<RuleBundle, ServiceError> {
        let slug = slug.trim();
        validate_slug(slug)?;

        self.store
            .get_bundle(slug)
            .await?
            .map(|entry| entry.value)
            .ok_or_else(|| ServiceError::NotFound(format!("bundle `{slug}`")))
    }

    #[instrument(skip(self, bundle), fields(slug = %bundle.slug), err)]
    pub async fn save_bundle(&self, mut bundle: RuleBundle) -> Result<RuleBundle, ServiceError> {
        bundle.slug = bundle.slug.trim().to_owned();
        bundle.name = bundle.name.trim().to_owned();
        bundle.description = bundle.description.trim().to_owned();

        bundle.validate()?;

        let expected = self
            .store
            .get_bundle(&bundle.slug)
            .await?
            .map_or(0, |existing| existing.revision);

        self.store.save_bundle(&bundle, Some(expected)).await?;

        Ok(bundle)
    }

    #[instrument(skip(self), fields(slug = %slug), err)]
    pub async fn delete_bundle(&self, slug: &str) -> Result<(), ServiceError> {
        validate_slug(slug)?;
        self.store.delete_bundle(slug).await?;

        Ok(())
    }
}
