use std::collections::BTreeMap;

use domain::{
    ClientCapabilities, ClientFormatInfo, FeedFormat, RouteAction, Rule, RuleCapabilities,
    RuleSetKind,
};
use rules_opt::CompiledRuleSet;

use crate::{
    ClientBackend, ExportedRules, ImportedRules, RenderContext, RenderError, RenderedFeed,
    RenderedProfile, RuleImportError, parse_plain_list,
};

/// Registry of available [`ClientBackend`] targets supporting format lookup,
/// User-Agent resolution, profile/feed rendering, and two-way rule import/export.
#[derive(Clone, Copy, Default)]
pub struct ClientCatalog {
    backends: &'static [&'static dyn ClientBackend],
}

impl ClientCatalog {
    pub const fn new(backends: &'static [&'static dyn ClientBackend]) -> Self {
        Self { backends }
    }

    pub const fn empty() -> Self {
        Self { backends: &[] }
    }

    fn find(&self, format_id: &str) -> Option<&'static dyn ClientBackend> {
        self.backends
            .iter()
            .copied()
            .find(|backend| backend.id().eq_ignore_ascii_case(format_id))
    }

    pub fn formats(&self) -> Vec<ClientFormatInfo> {
        self.backends
            .iter()
            .map(|backend| ClientFormatInfo {
                id: backend.id().to_owned(),
                display_name: backend.display_name().to_owned(),
                capabilities: backend.capabilities(),
            })
            .collect()
    }

    pub fn has_format(&self, format_id: &str) -> bool {
        self.find(format_id).is_some()
    }

    pub fn capabilities(&self, format_id: &str) -> Option<ClientCapabilities> {
        self.find(format_id).map(ClientBackend::capabilities)
    }

    pub fn rule_capabilities(&self, format_id: &str) -> Option<RuleCapabilities> {
        self.capabilities(format_id).map(|caps| caps.rules)
    }

    pub fn resolve_format(
        &self,
        requested_format: Option<&str>,
        device_default: &str,
        user_agent: &str,
    ) -> Option<&'static str> {
        if let Some(req) = requested_format {
            let backend = self.find(req)?;
            return backend
                .user_agent_policy()
                .matches_any(user_agent)
                .then_some(backend.id());
        }

        if let Some(default_backend) = self.find(device_default)
            && default_backend.user_agent_policy().matches_any(user_agent)
        {
            return Some(default_backend.id());
        }

        self.backends
            .iter()
            .find(|backend| backend.user_agent_policy().matches_primary(user_agent))
            .map(|backend| backend.id())
    }

    pub fn install_uri(
        &self,
        format_id: &str,
        subscription_url: &str,
        device_name: &str,
    ) -> Option<String> {
        self.find(format_id)?
            .install_uri(subscription_url, device_name)
    }

    pub fn render_profile(
        &self,
        format_id: &str,
        ctx: &RenderContext<'_>,
    ) -> Result<RenderedProfile, RenderError> {
        self.find(format_id)
            .ok_or_else(|| RenderError::UnsupportedFormat(format_id.to_owned()))?
            .render_profile(ctx)
    }

    pub fn render_feed(
        &self,
        format_id: &str,
        feed: &CompiledRuleSet,
    ) -> Result<Option<RenderedFeed>, RenderError> {
        self.find(format_id)
            .ok_or_else(|| RenderError::UnsupportedFormat(format_id.to_owned()))?
            .render_feed(feed)
    }

    pub fn export_rules(
        &self,
        format_id: &str,
        rules: &[Rule],
        rule_sets: &BTreeMap<String, CompiledRuleSet>,
    ) -> Result<ExportedRules, RenderError> {
        let backend = self
            .find(format_id)
            .ok_or_else(|| RenderError::UnsupportedFormat(format_id.to_owned()))?;

        Ok(backend.export_rules(rules, rule_sets))
    }

    pub fn import_rules(
        &self,
        format_id: &str,
        input: &str,
        default_action: RouteAction,
    ) -> Result<ImportedRules, RuleImportError> {
        self.find(format_id)
            .ok_or_else(|| RuleImportError::UnsupportedFormat(format_id.to_owned()))?
            .import_rules(input, default_action)
    }

    /// Lifts an upstream feed or pasted snippet using an explicit [`FeedFormat`] or auto-detection.
    pub fn import_feed(
        &self,
        format: FeedFormat,
        content: &str,
        default_kind: RuleSetKind,
        default_action: RouteAction,
    ) -> Result<ImportedRules, RuleImportError> {
        match format {
            FeedFormat::PlainList => Ok(parse_plain_list(content, default_kind, default_action)),
            FeedFormat::Mihomo => self.import_rules("mihomo", content, default_action),
            FeedFormat::SingBox => self.import_rules("sing-box", content, default_action),
            FeedFormat::Happ => self.import_rules("happ", content, default_action),
            FeedFormat::Auto => {
                let trimmed = content.trim();

                if trimmed.starts_with('{')
                    || trimmed.starts_with('[')
                    || trimmed.starts_with("happ://routing/")
                {
                    if let Ok(imported) = self.import_rules("happ", trimmed, default_action)
                        && (!imported.rules.is_empty() || !imported.matchers.is_empty())
                    {
                        return Ok(imported);
                    }

                    if let Ok(imported) = self.import_rules("sing-box", trimmed, default_action)
                        && (!imported.rules.is_empty() || !imported.matchers.is_empty())
                    {
                        return Ok(imported);
                    }
                }

                if let Ok(imported) = self.import_rules("mihomo", content, default_action)
                    && (!imported.rules.is_empty() || !imported.matchers.is_empty())
                {
                    return Ok(imported);
                }

                Ok(parse_plain_list(content, default_kind, default_action))
            }
        }
    }
}
