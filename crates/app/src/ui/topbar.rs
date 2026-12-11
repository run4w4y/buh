use std::cell::RefCell;
use std::rc::Rc;

use dioxus::prelude::*;
use ui_kit::{ButtonVariant, IconName, StatusTone};

use crate::ui::Route;

#[derive(Clone, PartialEq)]
pub struct TopbarCrumb {
    pub label: String,
    pub route: Option<Route>,
}

impl TopbarCrumb {
    pub fn label(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            route: None,
        }
    }

    pub fn link(label: impl Into<String>, route: Route) -> Self {
        Self {
            label: label.into(),
            route: Some(route),
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct TopbarAction {
    pub id: &'static str,
    pub label: String,
    pub icon: IconName,
    pub variant: ButtonVariant,
    pub disabled: bool,
    pub loading: bool,
    pub compact_on_mobile: bool,
    pub on_click: Callback<()>,
}

#[derive(Clone, PartialEq)]
pub struct TopbarStatus {
    pub label: String,
    pub tone: StatusTone,
}

#[derive(Clone, PartialEq)]
pub struct TopbarSearch {
    pub value: String,
    pub placeholder: String,
    pub aria_label: String,
    pub badge: Option<(String, StatusTone)>,
    pub on_change: Callback<String>,
}

#[derive(Clone, PartialEq)]
pub struct TopbarMenuItem {
    pub id: &'static str,
    pub label: String,
    pub icon: IconName,
    pub destructive: bool,
    pub disabled: bool,
    pub on_click: Callback<()>,
}

#[derive(Clone, PartialEq)]
pub struct TopbarOverride {
    pub route: Route,
    pub extra_crumbs: Vec<TopbarCrumb>,
    pub crumb_status: Option<TopbarStatus>,
    pub search: Option<TopbarSearch>,
    pub actions: Vec<TopbarAction>,
    pub overflow_actions: Vec<TopbarMenuItem>,
}

impl TopbarOverride {
    pub fn new(route: Route) -> Self {
        Self {
            route,
            extra_crumbs: Vec::new(),
            crumb_status: None,
            search: None,
            actions: Vec::new(),
            overflow_actions: Vec::new(),
        }
    }
}

pub fn use_topbar_provider() -> Signal<Option<TopbarOverride>> {
    use_context_provider(|| Signal::new(Option::<TopbarOverride>::None))
}

pub fn use_topbar(override_state: TopbarOverride) {
    let mut topbar = use_context::<Signal<Option<TopbarOverride>>>();
    let route = override_state.route.clone();
    let active_route = use_hook(|| Rc::new(RefCell::new(route.clone())));
    *active_route.borrow_mut() = route;

    let next = Some(override_state);

    use_effect(use_reactive!(|(next,)| {
        if *topbar.peek() != next {
            topbar.set(next);
        }
    }));

    let route_for_drop = Rc::clone(&active_route);

    use_drop(move || {
        let route = route_for_drop.borrow();
        let should_clear = topbar
            .peek()
            .as_ref()
            .is_some_and(|current| current.route == *route);

        if should_clear {
            topbar.set(None);
        }
    });
}
