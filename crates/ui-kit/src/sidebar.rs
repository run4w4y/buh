use dioxus::prelude::*;

use crate::hooks::use_scroll_lock;
use crate::icon::{Icon, IconName, IconSize};

#[component]
pub fn AppShell(
    brand: Element,
    #[props(default)] sidebar_top: Option<Element>,
    sidebar_nav: Element,
    sidebar_footer: Element,
    topbar_left: Element,
    topbar_right: Element,
    #[props(default)] topbar_tools: Option<Element>,
    #[props(default)] full_bleed: bool,
    #[props(default)] mobile_open: Option<Signal<bool>>,
    children: Element,
) -> Element {
    let internal_mobile_open = use_signal(|| false);
    let mut drawer_open = mobile_open.unwrap_or(internal_mobile_open);
    let is_mobile_open = *drawer_open.read();

    use_scroll_lock(is_mobile_open);

    let main_class = if full_bleed {
        "flex min-h-0 min-w-0 flex-1 flex-col"
    } else {
        "mx-auto w-full max-w-6xl flex-1 px-4 py-6 sm:px-6 lg:px-8"
    };

    let has_tools = topbar_tools.is_some();

    rsx! {
        div { class: "obsidian-canvas flex min-h-screen text-foreground",
            // Desktop frosted sidebar
            aside {
                aria_label: "Primary navigation",
                class: "glass-sidebar hidden border-r border-border lg:sticky lg:top-0 lg:flex lg:h-dvh lg:w-60 lg:shrink-0 lg:flex-col",
                div { class: "flex h-14 shrink-0 items-center border-b border-border px-4",
                    {brand.clone()}
                }
                if let Some(top) = sidebar_top.clone() {
                    div { class: "shrink-0 px-3 pt-3 pb-1",
                        {top}
                    }
                }
                nav { class: "ui-scrollbar min-h-0 flex-1 space-y-1 overflow-y-auto overscroll-contain px-3 py-2.5",
                    {sidebar_nav.clone()}
                }
                div { class: "shrink-0 space-y-3 border-t border-border p-3",
                    {sidebar_footer.clone()}
                }
            }

            // Mobile slide-over drawer
            if is_mobile_open {
                div {
                    class: "fixed inset-0 z-40 flex lg:hidden",
                    tabindex: "-1",
                    onkeydown: move |evt: KeyboardEvent| {
                        if evt.key() == Key::Escape {
                            drawer_open.set(false);
                        }
                    },
                    div {
                        class: "fixed inset-0 bg-black/60 backdrop-blur-xs",
                        onclick: move |_| drawer_open.set(false),
                    }
                    aside {
                        aria_label: "Mobile navigation",
                        class: "glass-sheet relative z-50 flex h-full min-h-0 w-64 max-w-[85vw] flex-col border-r border-border-strong",
                        div { class: "flex h-14 shrink-0 items-center justify-between border-b border-border px-4",
                            {brand}
                            button {
                                r#type: "button",
                                aria_label: "Close navigation",
                                class: "ui-transition inline-flex h-8 w-8 cursor-pointer items-center justify-center rounded-lg text-muted-foreground hover:bg-secondary hover:text-foreground",
                                onclick: move |_| drawer_open.set(false),
                                Icon { name: IconName::Close, size: IconSize::Md }
                            }
                        }
                        if let Some(top) = sidebar_top {
                            div { class: "shrink-0 px-3 pt-3 pb-1",
                                {top}
                            }
                        }
                        nav { class: "ui-scrollbar min-h-0 flex-1 space-y-1 overflow-y-auto overscroll-contain px-3 py-2.5",
                            {sidebar_nav}
                        }
                        div { class: "shrink-0 space-y-3 border-t border-border p-3",
                            {sidebar_footer}
                        }
                    }
                }
            }

            // Main column
            div { class: "flex min-h-screen min-w-0 flex-1 flex-col",
                header { class: if has_tools {
                    "glass-sidebar sticky top-0 z-30 flex shrink-0 flex-wrap items-center gap-x-3 gap-y-1 border-b border-border px-4 py-2 sm:h-14 sm:flex-nowrap sm:px-6 sm:py-0"
                } else {
                    "glass-sidebar sticky top-0 z-30 flex h-14 shrink-0 items-center justify-between gap-3 border-b border-border px-4 sm:px-6"
                },
                    div { class: "flex min-w-0 flex-1 items-center gap-2.5",
                        button {
                            r#type: "button",
                            aria_label: "Open navigation",
                            class: "ui-transition inline-flex h-8 w-8 shrink-0 cursor-pointer items-center justify-center rounded-lg border border-border bg-secondary/70 text-foreground hover:border-border-strong lg:hidden",
                            onclick: move |_| drawer_open.set(true),
                            Icon { name: IconName::Menu, size: IconSize::Md }
                        }
                        div {
                            aria_hidden: "true",
                            class: "h-4 w-px shrink-0 bg-border lg:hidden",
                        }
                        {topbar_left}
                    }
                    if let Some(tools) = topbar_tools {
                        div { class: "order-last flex w-full items-center justify-end gap-2 sm:order-none sm:w-auto", {tools} }
                    }
                    div { class: "flex shrink-0 items-center gap-2 empty:hidden",
                        {topbar_right}
                    }
                }

                main { class: "{main_class}",
                    {children}
                }
            }
        }
    }
}

pub fn sidebar_item_class(active: bool) -> &'static str {
    if active {
        "ui-transition flex items-center gap-2.5 rounded-lg bg-primary/14 px-2.5 py-2 text-[13.5px] font-medium text-foreground ring-1 ring-inset ring-primary/30 shadow-[inset_0_1px_0_rgba(255,255,255,0.08)]"
    } else {
        "ui-transition flex items-center gap-2.5 rounded-lg px-2.5 py-2 text-[13.5px] font-medium text-muted-foreground hover:bg-secondary hover:text-foreground"
    }
}

pub fn sidebar_group_row_class(active: bool) -> &'static str {
    if active {
        "ui-transition flex items-center gap-1 rounded-lg bg-primary/14 text-foreground ring-1 ring-inset ring-primary/30 shadow-[inset_0_1px_0_rgba(255,255,255,0.08)]"
    } else {
        "ui-transition flex items-center gap-1 rounded-lg text-muted-foreground hover:bg-secondary/70 hover:text-foreground"
    }
}

pub fn sidebar_child_item_class(active: bool) -> &'static str {
    if active {
        "ui-transition flex min-w-0 items-center gap-2 rounded-md bg-primary/12 px-2 py-1.5 text-[12.5px] font-medium text-foreground"
    } else {
        "ui-transition flex min-w-0 items-center gap-2 rounded-md px-2 py-1.5 text-[12.5px] text-muted-foreground hover:bg-secondary hover:text-foreground"
    }
}
