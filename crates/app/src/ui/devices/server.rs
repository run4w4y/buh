use dioxus::prelude::*;
use domain::{
    ClientFormatInfo, DevicePreview, DeviceShareInfo, DeviceSpec, DeviceSummary, DeviceView,
};

#[cfg(feature = "server")]
use api::DeviceInput;
#[cfg(feature = "server")]
use qrcode::{QrCode, render::svg};

#[cfg(feature = "server")]
use crate::session::{authenticated_context, csrf_context, map_api_err, map_err};

#[server]
pub async fn list_client_formats() -> Result<Vec<ClientFormatInfo>, ServerFnError> {
    let ctx = authenticated_context().await?;

    ctx.api.list_client_formats().await.map_err(map_err)
}

#[server]
pub async fn list_device_summaries() -> Result<Vec<DeviceSummary>, ServerFnError> {
    let ctx = authenticated_context().await?;

    ctx.api.list_device_summaries().await.map_err(map_err)
}

#[server]
pub async fn get_device(device_id: String) -> Result<DeviceView, ServerFnError> {
    let ctx = authenticated_context().await?;
    let dto = ctx.api.get_device(&device_id).await.map_err(map_err)?;

    DeviceView::try_from(dto).map_err(map_err)
}

#[server]
pub async fn create_device(
    csrf_token: String,
    spec: DeviceSpec,
) -> Result<DeviceView, ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;
    let dto = ctx
        .api
        .create_device(&DeviceInput::from(&spec))
        .await
        .map_err(map_api_err)?;

    DeviceView::try_from(dto).map_err(map_err)
}

#[server]
pub async fn update_device(
    csrf_token: String,
    device_id: String,
    spec: DeviceSpec,
) -> Result<DeviceView, ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;
    let dto = ctx
        .api
        .update_device(&device_id, &DeviceInput::from(&spec))
        .await
        .map_err(map_api_err)?;

    DeviceView::try_from(dto).map_err(map_err)
}

#[server]
pub async fn toggle_device(
    csrf_token: String,
    device_id: String,
    enabled: bool,
) -> Result<DeviceView, ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;
    let existing = ctx.api.get_device(&device_id).await.map_err(map_err)?;
    let mut spec = DeviceView::try_from(existing).map_err(map_err)?.spec;
    spec.enabled = enabled;

    let dto = ctx
        .api
        .update_device(&device_id, &DeviceInput::from(&spec))
        .await
        .map_err(map_err)?;

    DeviceView::try_from(dto).map_err(map_err)
}

#[server]
pub async fn rotate_device_subscription(
    csrf_token: String,
    device_id: String,
) -> Result<DeviceView, ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;
    let dto = ctx
        .api
        .rotate_device_subscription(&device_id)
        .await
        .map_err(map_err)?;

    DeviceView::try_from(dto).map_err(map_err)
}

#[server]
pub async fn rotate_device_credentials(
    csrf_token: String,
    device_id: String,
) -> Result<DeviceView, ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;
    let dto = ctx
        .api
        .rotate_device_credentials(&device_id)
        .await
        .map_err(map_err)?;

    DeviceView::try_from(dto).map_err(map_err)
}

#[server]
pub async fn delete_device(csrf_token: String, device_id: String) -> Result<(), ServerFnError> {
    let ctx = csrf_context(&csrf_token).await?;

    ctx.api.delete_device(&device_id).await.map_err(map_err)
}

#[server]
pub async fn get_device_share(device_id: String) -> Result<DeviceShareInfo, ServerFnError> {
    let ctx = authenticated_context().await?;
    let device = ctx.api.get_device(&device_id).await.map_err(map_err)?;
    let qr_svg = render_qr_svg(&device.subscription_url).map_err(map_err)?;

    Ok(DeviceShareInfo::builder()
        .device_id(device.id)
        .device_name(device.name)
        .subscription_url(device.subscription_url)
        .maybe_install_uri(device.install_uri)
        .maybe_install_action_label(device.install_action_label)
        .qr_svg(qr_svg)
        .build())
}

#[server]
pub async fn preview_device_config(
    device_id: String,
    format: Option<String>,
) -> Result<DevicePreview, ServerFnError> {
    let ctx = authenticated_context().await?;

    ctx.api
        .preview_device_config_for(&device_id, format.as_deref())
        .await
        .map_err(map_err)
}

#[cfg(feature = "server")]
fn render_qr_svg(payload: &str) -> Result<String, String> {
    let code =
        QrCode::new(payload.as_bytes()).map_err(|err| format!("QR generation failed: {err}"))?;

    Ok(code
        .render::<svg::Color>()
        .min_dimensions(220, 220)
        .dark_color(svg::Color("#111114"))
        .light_color(svg::Color("#ffffff"))
        .quiet_zone(true)
        .build())
}
