use dioxus::prelude::*;

#[component]
pub fn Kbd(#[props(default)] class: String, children: Element) -> Element {
    rsx! {
        kbd {
            class: "inline-flex h-5 min-w-5 items-center justify-center rounded-md border border-border-strong bg-secondary/80 px-1.5 font-mono text-[10.5px] font-medium text-muted-foreground shadow-[inset_0_-1px_0_var(--border)] {class}",
            {children}
        }
    }
}
