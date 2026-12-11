use dioxus::prelude::*;
use domain::SessionInfo;

#[cfg(feature = "server")]
use secrets_core::AdminAuth;

#[cfg(feature = "server")]
use crate::session::{
    clear_session, client_ip, csrf_context, current_session, extract_context, issue_session,
    map_err,
};

#[server]
pub async fn get_session() -> Result<SessionInfo, ServerFnError> {
    let ctx = extract_context().await?;

    match current_session(&ctx).await? {
        Some(claims) => Ok(SessionInfo {
            authenticated: true,
            username: Some(claims.username),
            csrf_token: Some(claims.csrf),
        }),
        None => Ok(SessionInfo {
            authenticated: false,
            username: None,
            csrf_token: None,
        }),
    }
}

#[server]
pub async fn login(username: String, password: String) -> Result<SessionInfo, ServerFnError> {
    let ctx = extract_context().await?;
    let ip = client_ip().await;

    if ctx.login_limiter.check_key(&ip).is_err() {
        return Err(ServerFnError::new(
            "Too many login attempts. Please wait a minute and try again.",
        ));
    }

    let ok = ctx
        .admin_auth
        .verify_admin(&username, &password)
        .await
        .map_err(map_err)?;

    if !ok {
        return Err(ServerFnError::new("Invalid username or password"));
    }

    let claims = issue_session(&ctx, username.trim())?;

    Ok(SessionInfo {
        authenticated: true,
        username: Some(claims.username),
        csrf_token: Some(claims.csrf),
    })
}

#[server]
pub async fn logout(csrf_token: String) -> Result<(), ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;

    clear_session(&ctx)
}
