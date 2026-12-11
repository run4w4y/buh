use dioxus::prelude::*;
use domain::DeviceShareInfo;
use ui_kit::{
    Button, ButtonVariant, CopyInput, Field, FieldLabel, Icon, IconName, IconSize, Sheet,
    SheetBody, SheetDescription, SheetFooter, SheetHeader, SheetSize, SheetTitle, use_toaster,
};

#[component]
pub fn DeviceShareSheet(info: DeviceShareInfo, onclose: EventHandler<()>) -> Element {
    let mut toaster = use_toaster();
    let install_label = info
        .install_action_label
        .clone()
        .unwrap_or_else(|| "Open in VPN client".to_owned());

    rsx! {
        Sheet {
            size: SheetSize::Md,
            onclose: move |_| onclose.call(()),

            SheetHeader { onclose: move |_| onclose.call(()),
                SheetTitle { "Subscription: {info.device_name}" }
                SheetDescription { "Scan the QR code or copy the subscription URL into your proxy client." }
            }

            SheetBody { class: "space-y-5".to_owned(),
                div { class: "flex justify-center",
                    div {
                        class: "rounded-xl border border-border bg-white p-4 shadow-sm",
                        dangerous_inner_html: "{info.qr_svg}",
                    }
                }

                Field {
                    FieldLabel {
                        r#for: Some("share-subscription-url".to_owned()),
                        "Subscription URL"
                    }
                    CopyInput {
                        id: Some("share-subscription-url".to_owned()),
                        value: info.subscription_url.clone(),
                        copy_label: "Copy".to_owned(),
                        copied_label: "Copied".to_owned(),
                        oncopy: move |()| {
                            toaster.info("Copied subscription URL to clipboard.");
                        },
                    }
                }

                if let Some(install_uri) = &info.install_uri {
                    a {
                        class: "btn-primary-obsidian ui-transition inline-flex h-9 w-full items-center justify-center gap-2 rounded-lg px-4 text-sm font-medium text-primary-foreground",
                        href: "{install_uri}",
                        Icon { name: IconName::ExternalLink, size: IconSize::Sm }
                        "{install_label}"
                    }
                }

                p { class: "text-xs leading-relaxed text-muted-foreground",
                    "Import this URL in a supported VPN client. Direct browser requests are rejected with 404."
                }
            }

            SheetFooter {
                Button {
                    variant: ButtonVariant::Outline,
                    onclick: move |_| onclose.call(()),
                    "Close"
                }
            }
        }
    }
}
