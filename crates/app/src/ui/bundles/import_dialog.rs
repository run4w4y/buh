use dioxus::prelude::*;
use domain::validate::http_scheme;
use domain::{FeedFormat, RouteAction};
use forms_ui::{
    Form, FormDescription, FormEnumSelect, FormField, FormInput, FormLabel, FormMessage,
    FormNormalize, FormRootError, FormTextarea, field, use_form,
};
use garde::Validate;
use ui_kit::{
    Button, ButtonSize, ButtonVariant, Icon, IconName, IconSize, SegmentedTab, SegmentedTabs,
    SelectSize, Sheet, SheetBody, SheetDescription, SheetFooter, SheetHeader, SheetSize,
    SheetTitle, Spinner, SpinnerSize,
};

use crate::ui::state::{ImportedDslPayload, SessionState, SessionStateStoreExt};

use super::server::{import_rules_text, import_rules_url};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImportTabKind {
    Url,
    Paste,
}

fn valid_url_when_tab(tab: ImportTabKind) -> impl FnOnce(&str, &()) -> garde::Result {
    move |raw, _| {
        if tab != ImportTabKind::Url {
            return Ok(());
        }

        let trimmed = raw.trim();

        if trimmed.is_empty() {
            return Err(garde::Error::new("Enter a URL to import rules from."));
        }

        garde::rules::url::apply(&trimmed, ())
            .map_err(|_| garde::Error::new("Enter a valid HTTPS or HTTP URL."))?;
        http_scheme(trimmed, &())?;

        Ok(())
    }
}

fn required_content_when_tab(tab: ImportTabKind) -> impl FnOnce(&str, &()) -> garde::Result {
    move |raw, _| {
        if tab == ImportTabKind::Paste && raw.trim().is_empty() {
            return Err(garde::Error::new("Paste rule lines or JSON to import."));
        }

        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Store, Validate)]
struct ImportFormValues {
    #[garde(skip)]
    tab: ImportTabKind,
    #[garde(custom(valid_url_when_tab(self.tab)))]
    url: String,
    #[garde(custom(required_content_when_tab(self.tab)))]
    content: String,
    #[garde(skip)]
    format: FeedFormat,
    #[garde(skip)]
    action: RouteAction,
}

impl FormNormalize for ImportFormValues {
    fn normalize(&mut self) {
        self.url = self.url.trim().to_owned();
    }
}

impl Default for ImportFormValues {
    fn default() -> Self {
        Self {
            tab: ImportTabKind::Url,
            url: String::new(),
            content: String::new(),
            format: FeedFormat::Auto,
            action: RouteAction::Proxy,
        }
    }
}

#[component]
pub(super) fn ImportRulesSheet(
    onimport: EventHandler<ImportedDslPayload>,
    onclose: EventHandler<()>,
) -> Element {
    let session = use_context::<Store<SessionState>>();
    let form = use_form(ImportFormValues::default);

    let mut import_action = use_action(move |values: ImportFormValues| async move {
        let csrf = session.csrf_token().cloned();
        form.set_root_error(None);

        let result = match values.tab {
            ImportTabKind::Url => {
                import_rules_url(csrf, values.url, values.format, values.action).await
            }
            ImportTabKind::Paste => {
                import_rules_text(csrf, values.content, values.format, values.action).await
            }
        };

        match result {
            Ok(payload) => {
                onimport.call(payload);
                onclose.call(());
                Ok::<(), ServerFnError>(())
            }
            Err(err) => {
                form.apply_server_fn_error(&err);
                Err(err)
            }
        }
    });

    let current_tab = form.values().tab().cloned();
    let importing = import_action.pending();

    rsx! {
        Sheet {
            size: SheetSize::Lg,
            onclose: onclose,
            SheetHeader {
                SheetTitle { "Import routing rules" }
                SheetDescription {
                    "Convert Mihomo, sing-box, Happ, or plain domain/CIDR lists into `.buh` DSL rules. For synced upstream feeds, create a Rule Set instead."
                }
            }

            SheetBody {
                Form {
                    form,
                    id: "import-rules-form",
                    submitting: importing,
                    class: "space-y-5",
                    onsubmit: move |values: ImportFormValues| {
                        import_action.call(values);
                    },

                    div { class: "flex flex-wrap items-center justify-between gap-3",
                        SegmentedTabs { aria_label: "Import source".to_owned(),
                            SegmentedTab {
                                active: current_tab == ImportTabKind::Url,
                                onclick: move |_| {
                                    field!(form, tab).set(ImportTabKind::Url);
                                    form.clear_errors();
                                },
                                Icon { name: IconName::Link, size: IconSize::Sm }
                                "From URL"
                            }
                            SegmentedTab {
                                active: current_tab == ImportTabKind::Paste,
                                onclick: move |_| {
                                    field!(form, tab).set(ImportTabKind::Paste);
                                    form.clear_errors();
                                },
                                Icon { name: IconName::Clipboard, size: IconSize::Sm }
                                "Paste text"
                            }
                        }

                        div { class: "flex flex-wrap items-center gap-3",
                            FormField {
                                field: field!(form, format),
                                class: "flex items-center gap-2 space-y-0",
                                FormLabel { "Format" }
                                FormEnumSelect::<FeedFormat> {
                                    size: SelectSize::Sm,
                                    placeholder: "Auto-detect",
                                    trigger_class: "w-44",
                                }
                            }

                            FormField {
                                field: field!(form, action),
                                class: "flex items-center gap-2 space-y-0",
                                FormLabel { "Default action" }
                                FormEnumSelect::<RouteAction> {
                                    size: SelectSize::Sm,
                                    placeholder: "proxy",
                                    trigger_class: "w-28 font-mono",
                                }
                            }
                        }
                    }

                    FormRootError {}

                    match current_tab {
                        ImportTabKind::Url => rsx! {
                            FormField { field: field!(form, url), required: true,
                                FormLabel { "Rule list URL" }
                                FormInput {
                                    placeholder: "https://raw.githubusercontent.com/.../rules.yaml",
                                    class: "font-mono text-xs",
                                }
                                FormDescription {
                                    "Fetches the remote list once, parses and compacts its matchers, and appends the resulting rules to this bundle."
                                }
                                FormMessage {}
                            }
                        },
                        ImportTabKind::Paste => rsx! {
                            FormField { field: field!(form, content), required: true,
                                FormLabel { "Rules content" }
                                FormTextarea {
                                    placeholder: "DOMAIN-SUFFIX,openai.com,PROXY\nIP-CIDR,10.0.0.0/8,DIRECT,no-resolve\n# or sing-box JSON / Happ JSON / plain domain list",
                                    class: "min-h-48 font-mono text-xs",
                                }
                                FormDescription {
                                    "Unsupported entries are reported as diagnostics without blocking valid rules."
                                }
                                FormMessage {}
                            }
                        },
                    }
                }
            }

            SheetFooter {
                Button {
                    variant: ButtonVariant::Outline,
                    size: ButtonSize::Sm,
                    disabled: importing,
                    onclick: move |_| onclose.call(()),
                    "Cancel"
                }
                Button {
                    variant: ButtonVariant::Default,
                    size: ButtonSize::Sm,
                    r#type: "submit".to_owned(),
                    form: "import-rules-form",
                    disabled: importing,
                    if importing {
                        Spinner { size: SpinnerSize::Sm }
                        "Importing…"
                    } else {
                        Icon {
                            name: if current_tab == ImportTabKind::Url {
                                IconName::Download
                            } else {
                                IconName::Import
                            },
                            size: IconSize::Sm,
                        }
                        "Import rules"
                    }
                }
            }
        }
    }
}
