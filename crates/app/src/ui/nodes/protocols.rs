use dioxus::prelude::*;
use domain::validate::{ident_chars, not_whitespace_only};
use domain::{
    EdgeProtocol, EdgeSyncStatus, HysteriaEndpoint, HysteriaOverride, NodeConfig, NodeOverride,
    NodeView, XrayEndpoint, XrayOverride,
};
use forms_ui::{
    FormDescription, FormField, FormHandle, FormInput, FormLabel, FormMessage, FormNormalize,
    FormNumberInput, FormSelect, FormSwitch, field,
};
use garde::Validate;
use ui_kit::{
    Alert, AlertVariant, Badge, BadgeVariant, SelectContent, SelectGroup, SelectOption,
    SelectTrigger, SelectValue, StatusDot, StatusTone, Timestamp, Tooltip,
};

use crate::ui::state::find_protocol_sync;

pub(super) const XRAY_FINGERPRINTS: &[&str] = &[
    "chrome",
    "firefox",
    "safari",
    "ios",
    "android",
    "edge",
    "random",
    "randomized",
];

#[derive(Debug, Clone, PartialEq)]
pub(super) enum NodeSavePayload {
    CreateManual(NodeConfig),
    UpdateManual {
        id: String,
        node: NodeConfig,
    },
    SaveOverride {
        node_id: String,
        node_override: NodeOverride,
    },
}

fn port_when_enabled(enabled: bool) -> impl FnOnce(&u16, &()) -> garde::Result {
    move |port, _| {
        if enabled && *port == 0 {
            return Err(garde::Error::new("Must be between 1 and 65535"));
        }

        Ok(())
    }
}

fn required_when_enabled(enabled: bool) -> impl FnOnce(&str, &()) -> garde::Result {
    move |value, _| {
        if enabled && value.trim().is_empty() {
            return Err(garde::Error::new("Required"));
        }

        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Store, Validate)]
pub(super) struct XrayFormValues {
    #[garde(skip)]
    pub enabled: bool,
    #[garde(custom(port_when_enabled(self.enabled)))]
    pub port: u16,
    #[garde(custom(required_when_enabled(self.enabled)))]
    pub sni: String,
    #[garde(skip)]
    pub fingerprint: String,
    #[garde(skip)]
    pub api_addr: String,
    #[garde(skip)]
    pub inbound_tag: String,
}

#[derive(Debug, Clone, PartialEq, Store, Validate)]
pub(super) struct HysteriaFormValues {
    #[garde(skip)]
    pub enabled: bool,
    #[garde(custom(port_when_enabled(self.enabled)))]
    pub port: u16,
    #[garde(custom(required_when_enabled(self.enabled)))]
    pub sni: String,
    #[garde(skip)]
    pub api_addr: String,
}

#[derive(Debug, Clone, PartialEq, Store, Validate)]
pub(super) struct NodeFormValues {
    #[garde(length(min = 1, max = 64), custom(ident_chars))]
    pub id: String,
    #[garde(length(chars, min = 1), custom(not_whitespace_only))]
    pub code: String,
    #[garde(skip)]
    pub label: String,
    #[garde(length(chars, min = 1), custom(not_whitespace_only))]
    pub address: String,
    #[garde(skip)]
    pub enabled: bool,
    #[garde(dive)]
    pub xray: XrayFormValues,
    #[garde(dive)]
    pub hysteria: HysteriaFormValues,
}

impl FormNormalize for NodeFormValues {
    fn normalize(&mut self) {
        self.id = self.id.trim().to_owned();
        self.code = self.code.trim().to_owned();
        self.label = self.label.trim().to_owned();
        self.address = self.address.trim().to_owned();
        self.xray.sni = self.xray.sni.trim().to_owned();
        self.xray.fingerprint = self.xray.fingerprint.trim().to_owned();
        self.xray.api_addr = self.xray.api_addr.trim().to_owned();
        self.xray.inbound_tag = self.xray.inbound_tag.trim().to_owned();
        self.hysteria.sni = self.hysteria.sni.trim().to_owned();
        self.hysteria.api_addr = self.hysteria.api_addr.trim().to_owned();
    }
}

impl NodeFormValues {
    pub(super) fn for_new_manual() -> Self {
        Self {
            id: String::new(),
            code: String::new(),
            label: String::new(),
            address: String::new(),
            enabled: true,
            xray: XrayFormValues {
                enabled: true,
                port: 443,
                sni: String::new(),
                fingerprint: "chrome".to_owned(),
                api_addr: String::new(),
                inbound_tag: String::new(),
            },
            hysteria: HysteriaFormValues {
                enabled: true,
                port: 443,
                sni: String::new(),
                api_addr: String::new(),
            },
        }
    }

    pub(super) fn from_view(view: &NodeView) -> Self {
        let cfg = &view.config;
        let discovered = view.discovered.as_ref();

        let xray_ref = cfg
            .xray
            .as_ref()
            .or_else(|| discovered.and_then(|d| d.xray.as_ref()));
        let hy2_ref = cfg
            .hysteria
            .as_ref()
            .or_else(|| discovered.and_then(|d| d.hysteria.as_ref()));

        Self {
            id: cfg.id.clone(),
            code: cfg.code.clone(),
            label: cfg.label.clone(),
            address: cfg.address.clone(),
            enabled: cfg.enabled,
            xray: XrayFormValues {
                enabled: cfg.xray.is_some(),
                port: xray_ref.map_or(443, |x| x.port),
                sni: xray_ref.map_or_else(String::new, |x| x.sni.clone()),
                fingerprint: xray_ref
                    .map_or_else(|| "chrome".to_owned(), |x| x.fingerprint.clone()),
                api_addr: xray_ref
                    .and_then(|x| x.api_addr.clone())
                    .unwrap_or_default(),
                inbound_tag: xray_ref
                    .and_then(|x| x.inbound_tag.clone())
                    .unwrap_or_default(),
            },
            hysteria: HysteriaFormValues {
                enabled: cfg.hysteria.is_some(),
                port: hy2_ref.map_or(443, |h| h.port),
                sni: hy2_ref.map_or_else(String::new, |h| h.sni.clone()),
                api_addr: hy2_ref.and_then(|h| h.api_addr.clone()).unwrap_or_default(),
            },
        }
    }

    pub(super) fn build_manual(&self) -> NodeConfig {
        let xray = self.xray.enabled.then(|| {
            XrayEndpoint::builder()
                .port(self.xray.port)
                .sni(self.xray.sni.as_str())
                .fingerprint(self.xray.fingerprint.as_str())
                .maybe_api_addr(opt_non_empty(&self.xray.api_addr))
                .maybe_inbound_tag(opt_non_empty(&self.xray.inbound_tag))
                .build()
        });

        let hysteria = self.hysteria.enabled.then(|| {
            HysteriaEndpoint::builder()
                .port(self.hysteria.port)
                .sni(self.hysteria.sni.as_str())
                .maybe_api_addr(opt_non_empty(&self.hysteria.api_addr))
                .build()
        });

        let label = if self.label.is_empty() {
            self.code.as_str()
        } else {
            self.label.as_str()
        };

        NodeConfig::builder()
            .id(self.id.as_str())
            .code(self.code.as_str())
            .label(label)
            .address(self.address.as_str())
            .enabled(self.enabled)
            .maybe_xray(xray)
            .maybe_hysteria(hysteria)
            .build()
    }

    pub(super) fn build_override(&self, discovered: &NodeConfig) -> NodeOverride {
        let code = diff_str(&self.code, &discovered.code);
        let label = diff_str(&self.label, &discovered.label);
        let address = diff_str(&self.address, &discovered.address);
        let enabled = (self.enabled != discovered.enabled).then_some(self.enabled);

        let xray = discovered.xray.as_ref().and_then(|base| {
            if !self.xray.enabled {
                Some(XrayOverride::builder().enabled(false).build())
            } else {
                let ov = XrayOverride::builder()
                    .maybe_port((self.xray.port != base.port).then_some(self.xray.port))
                    .maybe_sni(diff_str(&self.xray.sni, &base.sni))
                    .maybe_fingerprint(diff_str(&self.xray.fingerprint, &base.fingerprint))
                    .maybe_api_addr(diff_opt_str(
                        opt_non_empty(&self.xray.api_addr).as_deref(),
                        base.api_addr.as_deref(),
                    ))
                    .maybe_inbound_tag(diff_opt_str(
                        opt_non_empty(&self.xray.inbound_tag).as_deref(),
                        base.inbound_tag.as_deref(),
                    ))
                    .build();

                (!ov.is_empty()).then_some(ov)
            }
        });

        let hysteria = discovered.hysteria.as_ref().and_then(|base| {
            if !self.hysteria.enabled {
                Some(HysteriaOverride::builder().enabled(false).build())
            } else {
                let ov = HysteriaOverride::builder()
                    .maybe_port((self.hysteria.port != base.port).then_some(self.hysteria.port))
                    .maybe_sni(diff_str(&self.hysteria.sni, &base.sni))
                    .maybe_api_addr(diff_opt_str(
                        opt_non_empty(&self.hysteria.api_addr).as_deref(),
                        base.api_addr.as_deref(),
                    ))
                    .build();

                (!ov.is_empty()).then_some(ov)
            }
        });

        NodeOverride::builder()
            .node_id(discovered.id.clone())
            .maybe_enabled(enabled)
            .maybe_code(code)
            .maybe_label(label)
            .maybe_address(address)
            .maybe_xray(xray)
            .maybe_hysteria(hysteria)
            .build()
    }
}

#[component]
pub(super) fn ProtocolsSection(
    form: FormHandle<NodeFormValues>,
    is_discovered: bool,
    discovered_base: Option<NodeConfig>,
    sync_statuses: Vec<EdgeSyncStatus>,
) -> Element {
    let xray_base = discovered_base.as_ref().and_then(|d| d.xray.as_ref());
    let hy2_base = discovered_base.as_ref().and_then(|d| d.hysteria.as_ref());
    let xray_available = !is_discovered || xray_base.is_some();
    let hy2_available = !is_discovered || hy2_base.is_some();

    let xray_enabled = xray_available && form.values().xray().enabled().cloned();
    let hy2_enabled = hy2_available && form.values().hysteria().enabled().cloned();

    let xray_port = form.values().xray().port().cloned();
    let xray_sni = form.values().xray().sni().cloned();
    let xray_fp = form.values().xray().fingerprint().cloned();
    let xray_api_addr = form.values().xray().api_addr().cloned();
    let xray_inbound_tag = form.values().xray().inbound_tag().cloned();

    let hy2_port = form.values().hysteria().port().cloned();
    let hy2_sni = form.values().hysteria().sni().cloned();
    let hy2_api_addr = form.values().hysteria().api_addr().cloned();

    let xray_sync = find_protocol_sync(&sync_statuses, EdgeProtocol::Xray).cloned();
    let hy2_sync = find_protocol_sync(&sync_statuses, EdgeProtocol::Hysteria2).cloned();

    let xray_dot_tone = protocol_dot_tone(xray_enabled, xray_sync.as_ref());
    let hy2_dot_tone = protocol_dot_tone(hy2_enabled, hy2_sync.as_ref());

    let xray_sni_default = discovered_diff(xray_base.map(|b| b.sni.as_str()), &xray_sni);
    let xray_port_default = xray_base
        .filter(|b| b.port != xray_port)
        .map(|b| b.port.to_string());
    let xray_fp_default = discovered_diff(xray_base.map(|b| b.fingerprint.as_str()), &xray_fp);
    let xray_api_default = discovered_opt_diff(
        xray_base.and_then(|b| b.api_addr.as_deref()),
        &xray_api_addr,
    );
    let xray_tag_default = discovered_opt_diff(
        xray_base.and_then(|b| b.inbound_tag.as_deref()),
        &xray_inbound_tag,
    );

    let hy2_sni_default = discovered_diff(hy2_base.map(|b| b.sni.as_str()), &hy2_sni);
    let hy2_port_default = hy2_base
        .filter(|b| b.port != hy2_port)
        .map(|b| b.port.to_string());
    let hy2_api_default =
        discovered_opt_diff(hy2_base.and_then(|b| b.api_addr.as_deref()), &hy2_api_addr);

    rsx! {
        div { class: "space-y-6",
            // Xray VLESS-REALITY card
            section {
                aria_label: "Xray VLESS-REALITY protocol",
                class: protocol_card_class(xray_enabled),
                div { class: "flex flex-wrap items-center justify-between gap-4 px-5 py-4 sm:px-6",
                    div { class: "flex min-w-0 flex-wrap items-center gap-2",
                        StatusDot { tone: xray_dot_tone }
                        h3 { class: "text-sm font-semibold tracking-tight text-foreground",
                            "Xray (VLESS-REALITY)"
                        }
                        Badge {
                            variant: BadgeVariant::Outline,
                            class: "font-mono text-[10.5px]".to_owned(),
                            "TCP · Vision"
                        }
                        if let Some(st) = &xray_sync {
                            ProtocolSyncBadge { status: st.clone() }
                        }
                    }

                    div { class: "flex shrink-0 items-center gap-2.5",
                        if xray_available {
                            span { class: "text-xs text-muted-foreground",
                                if xray_enabled { "Enabled" } else { "Disabled" }
                            }
                            FormSwitch {
                                field: field!(form, xray.enabled),
                                aria_label: "Enable Xray on this node",
                            }
                        } else {
                            Badge { variant: BadgeVariant::Outline, "Not advertised" }
                        }
                    }
                }

                if xray_enabled {
                    div { class: "space-y-5 border-t border-border p-5 sm:p-6",
                        if let Some(st) = xray_sync.as_ref().filter(|s| !s.healthy) {
                            Alert { variant: AlertVariant::Destructive,
                                "{st.last_error.as_deref().unwrap_or(\"Xray edge reconciliation is degraded.\")}"
                            }
                        }

                        div { class: "space-y-3.5",
                            div { class: "text-[11px] font-semibold uppercase tracking-wider text-muted-foreground",
                                "Client endpoint"
                            }

                            div { class: "grid grid-cols-1 gap-4 sm:grid-cols-12",
                                FormField {
                                    field: field!(form, xray.sni),
                                    required: true,
                                    class: "sm:col-span-6",
                                    FieldLabelWithDefault {
                                        label: "Reality SNI",
                                        discovered_default: xray_sni_default,
                                    }
                                    FormInput {
                                        placeholder: "www.example.com",
                                        class: "font-mono text-xs",
                                    }
                                    FormMessage {}
                                }

                                FormField {
                                    field: field!(form, xray.port),
                                    required: true,
                                    class: "sm:col-span-3",
                                    FieldLabelWithDefault {
                                        label: "TCP port",
                                        discovered_default: xray_port_default,
                                    }
                                    FormNumberInput::<u16> {
                                        min: "1",
                                        max: "65535",
                                        invalid_message: "Must be a port between 1 and 65535",
                                        class: "font-mono text-xs",
                                    }
                                    FormMessage {}
                                }

                                FormField {
                                    field: field!(form, xray.fingerprint),
                                    class: "sm:col-span-3",
                                    FieldLabelWithDefault {
                                        label: "TLS fingerprint",
                                        discovered_default: xray_fp_default,
                                    }
                                    FormSelect {
                                        SelectTrigger {
                                            SelectValue { label: xray_fp.clone() }
                                        }
                                        SelectContent {
                                            SelectGroup { aria_label: "Xray fingerprint",
                                                for fp in XRAY_FINGERPRINTS {
                                                    SelectOption {
                                                        key: "{fp}",
                                                        value: *fp,
                                                        "{fp}"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    FormMessage {}
                                }
                            }
                        }

                        div { class: "space-y-3.5 border-t border-border/80 pt-5",
                            div { class: "flex items-center gap-2",
                                span { class: "text-[11px] font-semibold uppercase tracking-wider text-muted-foreground",
                                    "Edge control"
                                }
                                span { class: "text-[11px] text-muted-foreground/80",
                                    "Optional"
                                }
                            }

                            div { class: "grid grid-cols-1 gap-4 sm:grid-cols-2",
                                FormField { field: field!(form, xray.api_addr),
                                    FieldLabelWithDefault {
                                        label: "Control API address",
                                        discovered_default: xray_api_default,
                                    }
                                    FormInput {
                                        placeholder: "http://10.0.0.10:24101",
                                        class: "font-mono text-xs",
                                    }
                                    FormDescription {
                                        "Internal gRPC HandlerService endpoint for live user reconciliation."
                                    }
                                    FormMessage {}
                                }

                                FormField { field: field!(form, xray.inbound_tag),
                                    FieldLabelWithDefault {
                                        label: "Inbound tag",
                                        discovered_default: xray_tag_default,
                                    }
                                    FormInput {
                                        placeholder: "vless-reality",
                                        class: "font-mono text-xs",
                                    }
                                    FormDescription {
                                        "Optional Xray inbound tag override (defaults to vless-reality)."
                                    }
                                    FormMessage {}
                                }
                            }
                        }
                    }
                } else {
                    div { class: "border-t border-border/60 bg-secondary/15 px-5 py-3 text-xs text-muted-foreground sm:px-6",
                        if xray_available {
                            "Disabled — Xray endpoints are omitted from newly rendered client subscriptions."
                        } else {
                            "Not advertised by discovery for this node."
                        }
                    }
                }
            }

            // Hysteria 2 card
            section {
                aria_label: "Hysteria 2 protocol",
                class: protocol_card_class(hy2_enabled),
                div { class: "flex flex-wrap items-center justify-between gap-4 px-5 py-4 sm:px-6",
                    div { class: "flex min-w-0 flex-wrap items-center gap-2",
                        StatusDot { tone: hy2_dot_tone }
                        h3 { class: "text-sm font-semibold tracking-tight text-foreground",
                            "Hysteria 2"
                        }
                        Badge {
                            variant: BadgeVariant::Outline,
                            class: "font-mono text-[10.5px]".to_owned(),
                            "UDP · QUIC"
                        }
                        if let Some(st) = &hy2_sync {
                            ProtocolSyncBadge { status: st.clone() }
                        }
                    }

                    div { class: "flex shrink-0 items-center gap-2.5",
                        if hy2_available {
                            span { class: "text-xs text-muted-foreground",
                                if hy2_enabled { "Enabled" } else { "Disabled" }
                            }
                            FormSwitch {
                                field: field!(form, hysteria.enabled),
                                aria_label: "Enable Hysteria 2 on this node",
                            }
                        } else {
                            Badge { variant: BadgeVariant::Outline, "Not advertised" }
                        }
                    }
                }

                if hy2_enabled {
                    div { class: "space-y-5 border-t border-border p-5 sm:p-6",
                        if let Some(st) = hy2_sync.as_ref().filter(|s| !s.healthy) {
                            Alert { variant: AlertVariant::Destructive,
                                "{st.last_error.as_deref().unwrap_or(\"Hysteria 2 runtime health check is degraded.\")}"
                            }
                        }

                        div { class: "space-y-3.5",
                            div { class: "text-[11px] font-semibold uppercase tracking-wider text-muted-foreground",
                                "Client endpoint"
                            }

                            div { class: "grid grid-cols-1 gap-4 sm:grid-cols-12",
                                FormField {
                                    field: field!(form, hysteria.sni),
                                    required: true,
                                    class: "sm:col-span-9",
                                    FieldLabelWithDefault {
                                        label: "TLS SNI",
                                        discovered_default: hy2_sni_default,
                                    }
                                    FormInput {
                                        placeholder: "sync.example.com",
                                        class: "font-mono text-xs",
                                    }
                                    FormMessage {}
                                }

                                FormField {
                                    field: field!(form, hysteria.port),
                                    required: true,
                                    class: "sm:col-span-3",
                                    FieldLabelWithDefault {
                                        label: "UDP port",
                                        discovered_default: hy2_port_default,
                                    }
                                    FormNumberInput::<u16> {
                                        min: "1",
                                        max: "65535",
                                        invalid_message: "Must be a port between 1 and 65535",
                                        class: "font-mono text-xs",
                                    }
                                    FormMessage {}
                                }
                            }
                        }

                        div { class: "space-y-3.5 border-t border-border/80 pt-5",
                            div { class: "flex items-center gap-2",
                                span { class: "text-[11px] font-semibold uppercase tracking-wider text-muted-foreground",
                                    "Edge control"
                                }
                                span { class: "text-[11px] text-muted-foreground/80",
                                    "Optional"
                                }
                            }

                            FormField { field: field!(form, hysteria.api_addr),
                                FieldLabelWithDefault {
                                    label: "Traffic Stats API address",
                                    discovered_default: hy2_api_default,
                                }
                                FormInput {
                                    placeholder: "http://10.0.0.10:25101",
                                    class: "font-mono text-xs",
                                }
                                FormDescription {
                                    "Internal HTTP API endpoint for online status and session kick."
                                }
                                FormMessage {}
                            }
                        }
                    }
                } else {
                    div { class: "border-t border-border/60 bg-secondary/15 px-5 py-3 text-xs text-muted-foreground sm:px-6",
                        if hy2_available {
                            "Disabled — Hysteria 2 endpoints are omitted from newly rendered client subscriptions."
                        } else {
                            "Not advertised by discovery for this node."
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(super) fn ReadOnlyProtocolsSection(node: NodeView) -> Element {
    let xray_sync = find_protocol_sync(&node.sync_statuses, EdgeProtocol::Xray).cloned();
    let hy2_sync = find_protocol_sync(&node.sync_statuses, EdgeProtocol::Hysteria2).cloned();

    rsx! {
        div { class: "space-y-6",
            section {
                aria_label: "Xray VLESS-REALITY protocol",
                class: protocol_card_class(node.config.xray.is_some()),
                div { class: "flex flex-wrap items-center justify-between gap-3 px-5 py-4 sm:px-6",
                    div { class: "flex flex-wrap items-center gap-2",
                        StatusDot { tone: protocol_dot_tone(node.config.xray.is_some(), xray_sync.as_ref()) }
                        h3 { class: "text-sm font-semibold tracking-tight text-foreground",
                            "Xray (VLESS-REALITY)"
                        }
                        Badge {
                            variant: BadgeVariant::Outline,
                            class: "font-mono text-[10.5px]".to_owned(),
                            "TCP · Vision"
                        }
                        if let Some(st) = &xray_sync {
                            ProtocolSyncBadge { status: st.clone() }
                        }
                    }
                    Badge {
                        variant: if node.config.xray.is_some() {
                            BadgeVariant::Secondary
                        } else {
                            BadgeVariant::Outline
                        },
                        if node.config.xray.is_some() { "Enabled" } else { "Disabled" }
                    }
                }

                if let Some(xray) = &node.config.xray {
                    dl { class: "grid grid-cols-1 gap-x-8 gap-y-3 border-t border-border p-5 text-xs sm:grid-cols-3 sm:px-6",
                        ReadOnlyField { label: "Reality SNI", value: xray.sni.clone() }
                        ReadOnlyField { label: "TCP port", value: xray.port.to_string() }
                        ReadOnlyField { label: "TLS fingerprint", value: xray.fingerprint.clone() }
                        if let Some(api_addr) = &xray.api_addr {
                            ReadOnlyField { label: "Control API address", value: api_addr.clone() }
                        }
                        if let Some(tag) = &xray.inbound_tag {
                            ReadOnlyField { label: "Inbound tag", value: tag.clone() }
                        }
                    }
                }
            }

            section {
                aria_label: "Hysteria 2 protocol",
                class: protocol_card_class(node.config.hysteria.is_some()),
                div { class: "flex flex-wrap items-center justify-between gap-3 px-5 py-4 sm:px-6",
                    div { class: "flex flex-wrap items-center gap-2",
                        StatusDot { tone: protocol_dot_tone(node.config.hysteria.is_some(), hy2_sync.as_ref()) }
                        h3 { class: "text-sm font-semibold tracking-tight text-foreground",
                            "Hysteria 2"
                        }
                        Badge {
                            variant: BadgeVariant::Outline,
                            class: "font-mono text-[10.5px]".to_owned(),
                            "UDP · QUIC"
                        }
                        if let Some(st) = &hy2_sync {
                            ProtocolSyncBadge { status: st.clone() }
                        }
                    }
                    Badge {
                        variant: if node.config.hysteria.is_some() {
                            BadgeVariant::Secondary
                        } else {
                            BadgeVariant::Outline
                        },
                        if node.config.hysteria.is_some() { "Enabled" } else { "Disabled" }
                    }
                }

                if let Some(hy2) = &node.config.hysteria {
                    dl { class: "grid grid-cols-1 gap-x-8 gap-y-3 border-t border-border p-5 text-xs sm:grid-cols-3 sm:px-6",
                        ReadOnlyField { label: "TLS SNI", value: hy2.sni.clone() }
                        ReadOnlyField { label: "UDP port", value: hy2.port.to_string() }
                        if let Some(api_addr) = &hy2.api_addr {
                            ReadOnlyField { label: "Traffic Stats API address", value: api_addr.clone() }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(super) fn FieldLabelWithDefault(
    label: &'static str,
    discovered_default: Option<String>,
) -> Element {
    rsx! {
        div { class: "flex flex-wrap items-baseline justify-between gap-2",
            FormLabel { "{label}" }
            if let Some(default_val) = discovered_default {
                span { class: "font-mono text-[11px] text-muted-foreground",
                    "Discovered: {default_val}"
                }
            }
        }
    }
}

#[component]
fn ProtocolSyncBadge(status: EdgeSyncStatus) -> Element {
    let tip = match (&status.healthy, &status.last_error, &status.detail) {
        (true, _, Some(detail)) => detail.clone(),
        (true, _, None) => format!("Synced ({} active users)", status.active_users),
        (false, Some(err), _) => err.clone(),
        (false, None, _) => "Edge reconciliation degraded".to_owned(),
    };

    let pill_cls = if status.healthy {
        "border-success/30 bg-success/10 text-success"
    } else {
        "border-destructive/30 bg-destructive/10 text-destructive"
    };

    rsx! {
        Tooltip { content: tip,
            span { class: "inline-flex items-center gap-1.5 rounded-md border px-2 py-0.5 text-[11px] font-medium tabular-nums {pill_cls}",
                if status.healthy {
                    "Synced ({status.active_users})"
                } else {
                    "Degraded"
                }
                if let Some(ts) = &status.last_sync_at {
                    span { class: "opacity-75", "·" }
                    Timestamp { value: ts.clone() }
                }
            }
        }
    }
}

#[component]
fn ReadOnlyField(label: &'static str, value: String) -> Element {
    rsx! {
        div { class: "space-y-1",
            dt { class: "text-muted-foreground", "{label}" }
            dd { class: "truncate font-mono text-foreground", title: "{value}", "{value}" }
        }
    }
}

fn protocol_card_class(enabled: bool) -> &'static str {
    if enabled {
        "glass-panel overflow-hidden rounded-2xl border border-border"
    } else {
        "glass-panel overflow-hidden rounded-2xl border border-border/75"
    }
}

fn protocol_dot_tone(enabled: bool, sync: Option<&EdgeSyncStatus>) -> StatusTone {
    if !enabled {
        return StatusTone::Neutral;
    }

    match sync {
        Some(st) if st.healthy => StatusTone::Success,
        Some(_) => StatusTone::Warning,
        None => StatusTone::Primary,
    }
}

pub(super) fn discovered_diff(base: Option<&str>, current: &str) -> Option<String> {
    let base = base?;

    (current.trim() != base).then(|| base.to_owned())
}

fn discovered_opt_diff(base: Option<&str>, current: &str) -> Option<String> {
    let current = opt_non_empty(current.trim());

    if current.as_deref() == base {
        return None;
    }

    Some(base.unwrap_or("none").to_owned())
}

fn opt_non_empty(raw: &str) -> Option<String> {
    (!raw.is_empty()).then(|| raw.to_owned())
}

fn diff_str(current: &str, base: &str) -> Option<String> {
    (current != base).then(|| current.to_owned())
}

fn diff_opt_str(current: Option<&str>, base: Option<&str>) -> Option<String> {
    (current != base)
        .then(|| current.unwrap_or("").to_owned())
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod test {
    use domain::{NodeHealth, NodeOrigin};
    use garde::Validate;

    use super::*;

    fn sample_discovered_config() -> NodeConfig {
        NodeConfig::builder()
            .id("eu-fra-1")
            .code("de")
            .label("Frankfurt")
            .address("198.51.100.10")
            .xray(
                XrayEndpoint::builder()
                    .port(443)
                    .sni("www.example.com")
                    .fingerprint("chrome")
                    .api_addr("http://10.0.0.10:24101")
                    .inbound_tag("vless-reality")
                    .build(),
            )
            .hysteria(
                HysteriaEndpoint::builder()
                    .port(8443)
                    .sni("hy2.example.com")
                    .api_addr("http://10.0.0.10:25101")
                    .build(),
            )
            .build()
    }

    #[test]
    fn manual_node_build_preserves_optional_control_fields_and_label_fallback() {
        let mut draft = NodeFormValues::for_new_manual();
        draft.id = "  edge-us-1  ".to_owned();
        draft.code = " us ".to_owned();
        draft.label = "   ".to_owned();
        draft.address = " 203.0.113.42 ".to_owned();
        draft.xray.sni = " www.example.com ".to_owned();
        draft.xray.api_addr = " http://10.0.0.10:24101 ".to_owned();
        draft.xray.inbound_tag = " custom-vless ".to_owned();
        draft.hysteria.enabled = false;

        draft.normalize();
        assert!(draft.validate().is_ok());

        let built = draft.build_manual();
        assert_eq!(built.id, "edge-us-1");
        assert_eq!(built.code, "us");
        assert_eq!(built.label, "us");
        assert_eq!(built.address, "203.0.113.42");
        assert!(built.hysteria.is_none());

        let xray = built.xray.expect("xray enabled");
        assert_eq!(xray.api_addr.as_deref(), Some("http://10.0.0.10:24101"));
        assert_eq!(xray.inbound_tag.as_deref(), Some("custom-vless"));
    }

    #[test]
    fn disabled_protocol_skips_endpoint_validation_while_enabled_enforces_port_and_sni() {
        let mut draft = NodeFormValues::for_new_manual();
        draft.id = "edge-jp-1".to_owned();
        draft.code = "jp".to_owned();
        draft.address = "198.51.100.40".to_owned();
        draft.xray.sni = "jp.example.com".to_owned();
        draft.hysteria.enabled = false;
        draft.hysteria.port = 0;
        draft.hysteria.sni = String::new();

        assert!(draft.validate().is_ok());

        draft.xray.port = 0;
        draft.xray.sni = String::new();
        let report = draft.validate().expect_err("expected xray field errors");
        let keys: Vec<String> = report.iter().map(|(p, _)| p.to_string()).collect();
        assert!(keys.contains(&"xray.port".to_owned()));
        assert!(keys.contains(&"xray.sni".to_owned()));
    }

    #[test]
    fn override_diff_tracks_inbound_tag_and_disabled_protocol_without_emitting_unchanged_fields() {
        let base = sample_discovered_config();
        let view = NodeView::builder()
            .config(base.clone())
            .origin(NodeOrigin::Discovered {
                source_id: "nomad".to_owned(),
                source_label: "Nomad".to_owned(),
                external_id: "alloc-1".to_owned(),
            })
            .health(NodeHealth::Online)
            .discovered(base.clone())
            .build();

        let mut draft = NodeFormValues::from_view(&view);
        assert!(draft.build_override(&base).is_empty());

        draft.xray.inbound_tag = "alt-inbound".to_owned();
        draft.hysteria.enabled = false;

        let ov = draft.build_override(&base);
        assert!(ov.code.is_none());
        assert!(ov.label.is_none());
        assert!(ov.address.is_none());

        let xray_ov = ov.xray.expect("xray override");
        assert_eq!(xray_ov.inbound_tag.as_deref(), Some("alt-inbound"));
        assert!(xray_ov.port.is_none());
        assert!(xray_ov.sni.is_none());

        let hy2_ov = ov.hysteria.expect("hysteria override");
        assert_eq!(hy2_ov.enabled, Some(false));
    }
}
