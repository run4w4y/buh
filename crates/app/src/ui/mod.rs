mod auth;
mod bundles;
mod dashboard;
mod devices;
mod nodes;
mod query;
mod rule_sets;
mod rules;
mod state;
mod table_state;
mod topbar;

use dioxus::prelude::*;
use ui_kit::{
    Icon, IconName, IconSize, NavigationGuardProvider, THEME_INIT_SCRIPT, use_theme_provider,
};

use self::auth::ConsoleLayout;
use self::bundles::{
    BundleDetailPage as ConsoleBundleDetail, BundleNewPage as ConsoleBundleNew,
    BundlesPanel as ConsoleBundles,
};
use self::dashboard::DashboardPanel as Console;
use self::devices::{
    DeviceDetailPage as ConsoleDeviceDetail, DeviceNewPage as ConsoleDeviceNew,
    DevicesPanel as ConsoleDevices,
};
use self::nodes::{
    NodeDetailPage as ConsoleNodeDetail, NodeNewPage as ConsoleNodeNew, NodesPanel as ConsoleNodes,
};
use self::rule_sets::{
    RuleSetContentsPage as ConsoleRuleSetContents, RuleSetDetailPage as ConsoleRuleSetDetail,
    RuleSetNewPage as ConsoleRuleSetNew, RuleSetsPanel as ConsoleRuleSets,
};

#[derive(Debug, Clone, PartialEq, Routable)]
pub enum Route {
    #[layout(ConsoleLayout)]
    #[route("/console")]
    Console {},

    #[route("/console/devices")]
    ConsoleDevices {},

    #[route("/console/devices/new")]
    ConsoleDeviceNew {},

    #[route("/console/devices/:id")]
    ConsoleDeviceDetail { id: String },

    #[route("/console/bundles")]
    ConsoleBundles {},

    #[route("/console/bundles/new")]
    ConsoleBundleNew {},

    #[route("/console/bundles/:slug")]
    ConsoleBundleDetail { slug: String },

    #[route("/console/rule-sets")]
    ConsoleRuleSets {},

    #[route("/console/rule-sets/new")]
    ConsoleRuleSetNew {},

    #[route("/console/rule-sets/:slug")]
    ConsoleRuleSetDetail { slug: String },

    #[route("/console/rule-sets/:slug/contents")]
    ConsoleRuleSetContents { slug: String },

    #[route("/console/nodes")]
    ConsoleNodes {},

    #[route("/console/nodes/new")]
    ConsoleNodeNew {},

    #[route("/console/nodes/:id")]
    ConsoleNodeDetail { id: String },
    #[end_layout]
    #[route("/:..segments")]
    NotFound { segments: Vec<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum ConsoleSection {
    Overview,
    Devices,
    Bundles,
    RuleSets,
    Nodes,
}

impl ConsoleSection {
    pub const fn title(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Devices => "Devices",
            Self::Bundles => "Rule bundles",
            Self::RuleSets => "Rule sets",
            Self::Nodes => "Edge nodes & sync",
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Overview => "overview",
            Self::Devices => "devices",
            Self::Bundles => "bundles",
            Self::RuleSets => "rule-sets",
            Self::Nodes => "nodes",
        }
    }

    pub fn index_route(self) -> Route {
        match self {
            Self::Overview => Route::Console {},
            Self::Devices => Route::ConsoleDevices {},
            Self::Bundles => Route::ConsoleBundles {},
            Self::RuleSets => Route::ConsoleRuleSets {},
            Self::Nodes => Route::ConsoleNodes {},
        }
    }
}

impl Route {
    pub const fn section(&self) -> Option<ConsoleSection> {
        match self {
            Self::Console {} => Some(ConsoleSection::Overview),
            Self::ConsoleDevices {}
            | Self::ConsoleDeviceNew {}
            | Self::ConsoleDeviceDetail { .. } => Some(ConsoleSection::Devices),
            Self::ConsoleBundles {}
            | Self::ConsoleBundleNew {}
            | Self::ConsoleBundleDetail { .. } => Some(ConsoleSection::Bundles),
            Self::ConsoleRuleSets {}
            | Self::ConsoleRuleSetNew {}
            | Self::ConsoleRuleSetDetail { .. }
            | Self::ConsoleRuleSetContents { .. } => Some(ConsoleSection::RuleSets),
            Self::ConsoleNodes {} | Self::ConsoleNodeNew {} | Self::ConsoleNodeDetail { .. } => {
                Some(ConsoleSection::Nodes)
            }
            Self::NotFound { .. } => None,
        }
    }
}

#[component]
pub fn App() -> Element {
    use_theme_provider();

    rsx! {
        document::Link { rel: "preconnect", href: "https://fonts.googleapis.com" }
        document::Link {
            rel: "preconnect",
            href: "https://fonts.gstatic.com",
            crossorigin: "anonymous",
        }
        document::Stylesheet {
            href: "https://fonts.googleapis.com/css2?family=Inter:wght@400;500;600;700&family=JetBrains+Mono:wght@400;500;600&display=swap"
        }
        document::Stylesheet {
            href: asset!("/assets/tailwind.css")
        }
        document::Script { {THEME_INIT_SCRIPT} }
        NavigationGuardProvider {
            Router::<Route> {}
        }
    }
}

#[component]
fn NotFound(segments: Vec<String>) -> Element {
    let _ = segments;

    #[cfg(feature = "server")]
    {
        use dioxus::fullstack::FullstackContext;
        use dioxus::server::axum::http::StatusCode;

        FullstackContext::commit_http_status(StatusCode::NOT_FOUND, None);
    }

    rsx! {
        div { class: "obsidian-canvas flex min-h-screen flex-col items-center justify-center px-4 text-center",
            div { class: "glass-panel flex flex-col items-center gap-3 rounded-2xl border border-border px-10 py-8 text-muted-foreground",
                div { class: "flex h-12 w-12 items-center justify-center rounded-xl border border-border bg-secondary/70",
                    Icon {
                        name: IconName::EmptyNotFound,
                        size: IconSize::Xl,
                        class: "text-muted-foreground".to_owned(),
                    }
                }
                span { class: "text-sm font-medium text-foreground", "404 Not Found" }
            }
        }
    }
}
