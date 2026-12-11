use dioxus::prelude::*;

#[component]
pub fn Skeleton(#[props(default)] class: String) -> Element {
    rsx! {
        div {
            aria_hidden: "true",
            class: "animate-skeleton rounded-lg bg-secondary/90 {class}",
        }
    }
}

#[component]
pub fn TableSkeleton(
    #[props(default = 5)] rows: usize,
    #[props(default = 4)] columns: usize,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        div {
            role: "status",
            aria_label: "Loading data",
            class: "glass-panel overflow-hidden rounded-2xl border border-border {class}",
            div { class: "flex items-center gap-4 border-b border-border bg-secondary/40 px-4 py-3",
                for col in 0..columns {
                    Skeleton {
                        key: "hdr-{col}",
                        class: if col == 0 {
                            "h-3 w-28".to_owned()
                        } else {
                            "h-3 w-20".to_owned()
                        },
                    }
                }
            }
            div { class: "divide-y divide-border/70",
                for row in 0..rows {
                    div {
                        key: "row-{row}",
                        class: "flex items-center justify-between gap-4 px-4 py-3.5",
                        div { class: "flex min-w-0 flex-1 items-center gap-3",
                            Skeleton { class: "h-8 w-8 shrink-0 rounded-lg".to_owned() }
                            div { class: "min-w-0 flex-1 space-y-2",
                                Skeleton { class: "h-3.5 w-36 max-w-full".to_owned() }
                                Skeleton { class: "h-2.5 w-52 max-w-full".to_owned() }
                            }
                        }
                        for col in 1..columns {
                            Skeleton {
                                key: "cell-{row}-{col}",
                                class: "hidden h-3 w-20 sm:block".to_owned(),
                            }
                        }
                    }
                }
            }
        }
    }
}
