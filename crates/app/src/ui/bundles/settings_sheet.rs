use dioxus::prelude::*;
use domain::{Backlinks, PolicyNode};
use forms_ui::{FieldBinding, FormField, FormInput, FormLabel, FormMessage, FormTextarea};
use ui_kit::{
    Button, ButtonSize, ButtonVariant, Icon, IconName, IconSize, Sheet, SheetBody,
    SheetDescription, SheetFooter, SheetHeader, SheetSize, SheetTitle,
};

use crate::ui::Route;
use crate::ui::state::{ConsoleCache, ConsoleDataStoreExt};

#[component]
pub(super) fn BundleSettingsSheet(
    is_new: bool,
    slug: FieldBinding<String>,
    name: FieldBinding<String>,
    description: FieldBinding<String>,
    #[props(default)] backlinks: Backlinks,
    on_delete: Option<EventHandler<()>>,
    on_close: EventHandler<()>,
) -> Element {
    let cache = use_context::<ConsoleCache>();
    let bundles = cache.data.bundles().cloned();
    let devices = cache.data.devices().cloned();

    let node_label = |node: &PolicyNode| -> String {
        match node {
            PolicyNode::Bundle(s) => bundles
                .iter()
                .find(|b| b.slug == *s)
                .map_or_else(|| format!("@{s}"), |b| b.name.clone()),
            PolicyNode::Device(id) => devices
                .iter()
                .find(|d| d.id == *id)
                .map_or_else(|| id.clone(), |d| d.name.clone()),
            PolicyNode::RuleSet(s) => format!("@{s}"),
        }
    };

    rsx! {
        Sheet {
            size: SheetSize::Md,
            onclose: on_close,
            SheetHeader {
                SheetTitle { "Bundle settings" }
                SheetDescription {
                    "Configure bundle identity and description. Include this bundle in devices or other bundles via `@slug`."
                }
            }

            SheetBody { class: "space-y-4".to_owned(),
                FormField {
                    field: slug,
                    required: is_new,
                    disabled: !is_new,
                    FormLabel { "Slug" }
                    FormInput {
                        placeholder: "ai-dev",
                        class: "font-mono",
                    }
                    FormMessage {}
                }

                FormField { field: name, required: true,
                    FormLabel { "Display name" }
                    FormInput { placeholder: "AI & Dev Tools" }
                    FormMessage {}
                }

                FormField { field: description,
                    FormLabel { "Description" }
                    FormTextarea {
                        placeholder: "Short note describing what traffic this bundle routes.",
                        class: "min-h-20",
                    }
                    FormMessage {}
                }

                if !backlinks.is_empty() {
                    div { class: "space-y-2.5 rounded-xl border border-border bg-secondary/20 p-3.5 text-xs",
                        if !backlinks.direct.is_empty() {
                            div { class: "space-y-1.5",
                                div { class: "font-medium text-muted-foreground", "Referenced by" }
                                div { class: "flex flex-wrap items-center gap-1.5",
                                    for dep in &backlinks.direct {
                                        {
                                            let label = node_label(&dep.node);
                                            let first_idx = dep.sites.first().and_then(|s| s.item_index);

                                            match &dep.node {
                                                PolicyNode::Bundle(b_slug) => {
                                                    let to = match first_idx {
                                                        Some(idx) => format!("/console/bundles/{b_slug}?item={idx}"),
                                                        None => format!("/console/bundles/{b_slug}"),
                                                    };
                                                    rsx! {
                                                        Link {
                                                            key: "bs-bl-bundle-{b_slug}",
                                                            to,
                                                            onclick: move |_| on_close.call(()),
                                                            class: "ui-transition inline-flex items-center gap-1 rounded-md border border-border bg-secondary/50 px-2 py-0.5 text-xs font-medium text-foreground hover:border-primary/40 hover:text-primary",
                                                            Icon { name: IconName::Bundles, size: IconSize::Xs }
                                                            "{label}"
                                                        }
                                                    }
                                                }
                                                PolicyNode::Device(d_id) => rsx! {
                                                    Link {
                                                        key: "bs-bl-dev-{d_id}",
                                                        to: Route::ConsoleDeviceDetail { id: d_id.clone() },
                                                        onclick: move |_| on_close.call(()),
                                                        class: "ui-transition inline-flex items-center gap-1 rounded-md border border-border bg-secondary/50 px-2 py-0.5 text-xs font-medium text-foreground hover:border-primary/40 hover:text-primary",
                                                        Icon { name: IconName::Devices, size: IconSize::Xs }
                                                        "{label}"
                                                    }
                                                },
                                                PolicyNode::RuleSet(_) => rsx! {},
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if !backlinks.transitive.is_empty() {
                            div { class: "space-y-1.5",
                                div { class: "font-medium text-muted-foreground", "Transitively affects" }
                                div { class: "flex flex-wrap items-center gap-1.5",
                                    for dep in &backlinks.transitive {
                                        {
                                            let label = node_label(&dep.node);
                                            let via = dep
                                                .via
                                                .iter()
                                                .map(|n| format!("@{}", n.id()))
                                                .collect::<Vec<_>>()
                                                .join(" → ");

                                            match &dep.node {
                                                PolicyNode::Bundle(b_slug) => rsx! {
                                                    Link {
                                                        key: "bs-tr-bundle-{b_slug}",
                                                        to: Route::ConsoleBundleDetail { slug: b_slug.clone() },
                                                        onclick: move |_| on_close.call(()),
                                                        class: "ui-transition inline-flex items-center gap-1 rounded-md border border-border/70 bg-secondary/25 px-2 py-0.5 text-xs text-foreground hover:border-primary/40 hover:text-primary",
                                                        Icon { name: IconName::Bundles, size: IconSize::Xs }
                                                        span { "{label}" }
                                                        span { class: "font-mono text-[10.5px] text-muted-foreground", "via {via}" }
                                                    }
                                                },
                                                PolicyNode::Device(d_id) => rsx! {
                                                    Link {
                                                        key: "bs-tr-dev-{d_id}",
                                                        to: Route::ConsoleDeviceDetail { id: d_id.clone() },
                                                        onclick: move |_| on_close.call(()),
                                                        class: "ui-transition inline-flex items-center gap-1 rounded-md border border-border/70 bg-secondary/25 px-2 py-0.5 text-xs text-foreground hover:border-primary/40 hover:text-primary",
                                                        Icon { name: IconName::Devices, size: IconSize::Xs }
                                                        span { "{label}" }
                                                        span { class: "font-mono text-[10.5px] text-muted-foreground", "via {via}" }
                                                    }
                                                },
                                                PolicyNode::RuleSet(_) => rsx! {},
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                if let Some(delete_handler) = on_delete {
                    div { class: "rounded-xl border border-destructive/30 bg-destructive/6 p-4",
                        div { class: "flex items-center justify-between gap-3",
                            div {
                                div { class: "text-[13px] font-medium text-foreground",
                                    "Delete this bundle"
                                }
                                p { class: "mt-0.5 text-xs text-muted-foreground",
                                    "Removes this bundle. Any device or bundle referencing `@slug` will stop inheriting its rules."
                                }
                            }
                            Button {
                                variant: ButtonVariant::Destructive,
                                size: ButtonSize::Sm,
                                onclick: move |_| delete_handler.call(()),
                                Icon { name: IconName::Trash, size: IconSize::Sm }
                                "Delete"
                            }
                        }
                    }
                }
            }

            SheetFooter {
                Button {
                    variant: ButtonVariant::Secondary,
                    size: ButtonSize::Sm,
                    onclick: move |_| on_close.call(()),
                    "Done"
                }
            }
        }
    }
}
