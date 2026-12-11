use dioxus::prelude::*;
use forms_ui::{
    Form, FormField, FormInput, FormLabel, FormMessage, FormNormalize, FormPasswordInput,
    FormRootError, field, use_form,
};
use garde::Validate;
use ui_kit::{
    Button, Card, CardContent, CardHeader, CardTitle, Icon, IconName, IconSize, Spinner,
    SpinnerSize, ThemeToggle,
};

use super::server::login;
use crate::ui::state::{SessionState, SessionStateStoreImplExt};

#[derive(Debug, Clone, PartialEq, Store, Validate)]
struct LoginFormValues {
    #[garde(length(min = 1))]
    username: String,
    #[garde(length(min = 1))]
    password: String,
}

impl FormNormalize for LoginFormValues {
    fn normalize(&mut self) {
        self.username = self.username.trim().to_owned();
    }
}

#[component]
pub fn LoginScreen() -> Element {
    let mut session = use_context::<Store<SessionState>>();
    let mut hydrated = use_signal(|| false);

    use_effect(move || hydrated.set(true));

    let form = use_form(|| LoginFormValues {
        username: "admin".to_owned(),
        password: String::new(),
    });

    let mut login_action = use_action(move |values: LoginFormValues| async move {
        match login(values.username, values.password).await {
            Ok(info) => {
                field!(form, password).set(String::new());
                session.set_session(info);
                Ok::<(), ServerFnError>(())
            }
            Err(err) => {
                form.apply_server_fn_error(&err);
                Err(err)
            }
        }
    });

    let form_disabled = !hydrated() || login_action.pending();

    rsx! {
        div { class: "obsidian-canvas relative flex min-h-screen items-center justify-center px-4",
            div { class: "absolute right-5 top-5",
                ThemeToggle {}
            }

            Card { class: "w-full max-w-sm border-border-strong shadow-2xl".to_owned(),
                CardHeader { class: "pb-4".to_owned(),
                    div { class: "flex items-center gap-3.5",
                        div { class: "flex h-11 w-11 shrink-0 items-center justify-center rounded-xl border border-primary/30 bg-primary/15 text-primary shadow-[inset_0_1px_0_rgba(255,255,255,0.16)]",
                            Icon {
                                name: IconName::Brand,
                                size: IconSize::Brand,
                            }
                        }
                        div { class: "space-y-0.5",
                            CardTitle { class: "text-base tracking-tight".to_owned(), "Edge console" }
                            p { class: "text-xs text-muted-foreground", "buh control plane" }
                        }
                    }
                }

                CardContent {
                    Form {
                        form,
                        disabled: !hydrated(),
                        submitting: login_action.pending(),
                        class: "space-y-4",
                        onsubmit: move |values: LoginFormValues| {
                            login_action.call(values);
                        },

                        FormField { field: field!(form, username), required: true,
                            FormLabel { "Username" }
                            FormInput { autocomplete: "username" }
                            FormMessage {}
                        }

                        FormField { field: field!(form, password), required: true,
                            FormLabel { "Password" }
                            FormPasswordInput { autocomplete: "current-password" }
                            FormMessage {}
                        }

                        FormRootError {}

                        Button {
                            r#type: "submit".to_owned(),
                            disabled: form_disabled,
                            class: "w-full".to_owned(),
                            if login_action.pending() {
                                Spinner { size: SpinnerSize::Sm }
                                "Signing in…"
                            } else {
                                Icon { name: IconName::SignIn, size: IconSize::Sm }
                                "Sign in"
                            }
                        }
                    }
                }
            }
        }
    }
}
